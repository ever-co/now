// SPDX-License-Identifier: Apache-2.0
//! The staff session and second-factor state machine (D97, D99).
//!
//! The cryptography is in [`crate::totp`]; this module owns the *rules*, which is where the
//! security actually lives:
//!
//! - **Enrol before effect.** A granted scope is inert until `account_totp.enrolled_at` is set,
//!   and only [`confirm_enrolment`] sets it — after a live code proves the seed reached an
//!   authenticator, and after the recovery codes have been acknowledged (D99 §1).
//! - **A second enrolment is a re-enrolment, and must be authenticated.** Overwriting a live seed
//!   from an unverified session would make the second factor the *first* factor: whoever holds the
//!   mailbox could enrol their own authenticator and hold every scope. [`begin_enrolment`] refuses
//!   unless there is no live factor or the caller has already presented one.
//! - **A live factor stays in force until its replacement is confirmed.** The new seed and recovery
//!   codes wait beside it, and [`confirm_enrolment`] swaps them in, in one transaction.
//! - **Rewriting the seed de-authenticates every session of that account**, including the caller's.
//!   Otherwise a session that recovered would still count as "has presented the factor" against a
//!   seed it has never seen.
//! - **One acceptance per time step.** `last_used_step` advances by compare-and-set, so a code
//!   observed over someone's shoulder cannot be replayed inside the skew window — not even by two
//!   requests racing.
//! - **A shared, expiring lockout** bounds guessing on both the code and the recovery lanes
//!   without latching the only human out of `/admin` permanently (D97 §1.3).

use ever_now_core::{EverNowError, Result};
use sqlx::{PgConnection, Row as _};
use time::{Duration, OffsetDateTime};
use ulid::Ulid;

use crate::totp::{self, SeedKey};
use crate::{Account, IssuedToken, mint_token, read_account, token_hash, upstream};

/// How long a session that can carry scope authority lives (D97 §1: "a shorter session TTL").
///
/// Twelve hours against [`crate::SESSION_TTL`]'s thirty days. The number is chosen, not ruled:
/// long enough to cover a working day with overrun, short enough that a forgotten browser is not
/// still carrying ledger-read authority the next morning.
///
/// It is **absolute, not sliding** — there is no renewal on activity, so the ceiling is a ceiling.
/// And it is enforced **twice**: once when the session is minted, and again at every use
/// (`crates/api/src/staff.rs`). The second check is the load-bearing one, because a scope granted
/// *after* a long-lived session was minted must not inherit that session's life.
pub const STAFF_SESSION_TTL: Duration = Duration::hours(12);

/// Sessions minted on the public origin.
pub const AUDIENCE_PUBLIC: &str = "public";

/// Sessions minted on the admin origin (D26 §4).
///
/// **This is not authority.** Spec 019 US7 AC2 forbids an `is_staff` bit, and this is not one: it
/// records which origin minted the session, so a session created on `now.ever.co` can never be used
/// on `/v1/staff` whatever grants its account later receives. Authority comes only from
/// `account_scope`.
pub const AUDIENCE_ADMIN: &str = "admin";

/// Wrong codes tolerated before the factor locks, shared by code and recovery verification.
///
/// Five, matching [`crate::LOGIN_ISSUE_LIMIT`] — the repo already owns this idiom and a second
/// number would be a second thing to reason about. Six digits over a three-step window is 3 in
/// 10^6 per guess; five guesses per [`FAILURE_LOCKOUT`] is roughly 480 a day, against an expected
/// ~333,000 needed. Without a bound the same attack is minutes of scripting.
pub const FAILURE_LIMIT: i32 = 5;

/// How long the factor stays locked after [`FAILURE_LIMIT`] failures.
///
/// It **expires** rather than latching. D97 §1.3 is explicit that with one person holding every
/// scope, losing access to `/admin` is itself the outage — so a permanent lock would hand an
/// attacker a denial of service for the price of five wrong codes.
pub const FAILURE_LOCKOUT: Duration = Duration::minutes(15);

/// A live session, with everything the staff gate has to judge.
#[derive(Debug, Clone)]
pub struct SessionContext {
    /// Who it belongs to.
    pub account: Account,
    /// Which origin minted it: [`AUDIENCE_PUBLIC`] or [`AUDIENCE_ADMIN`].
    pub audience: String,
    /// When this session last presented the second factor, if ever.
    pub totp_verified_at: Option<OffsetDateTime>,
    /// When it was minted — what [`STAFF_SESSION_TTL`] is measured from at use.
    pub created_at: OffsetDateTime,
    /// Its own expiry.
    pub expires_at: OffsetDateTime,
}

impl SessionContext {
    /// Whether this session was minted on the admin origin.
    #[must_use]
    pub fn is_admin_audience(&self) -> bool {
        self.audience == AUDIENCE_ADMIN
    }

    /// Whether the session is still inside the staff TTL, measured from its own creation.
    #[must_use]
    pub fn within_staff_ttl(&self, now: OffsetDateTime) -> bool {
        self.created_at + STAFF_SESSION_TTL > now
    }
}

/// The second-factor state of one account, without ever loading the seed.
#[derive(Debug, Clone)]
pub struct FactorState {
    /// `Some` once enrolment completed. **This is the flag that makes a grant effective.**
    pub enrolled_at: Option<OffsetDateTime>,
    /// Which key encrypted the stored seed; present so rotation is a data question.
    pub key_id: String,
    /// The current recovery-code set. Codes from any other set are refused.
    pub recovery_set_id: Option<String>,
    /// Consecutive failures since the last success.
    pub failed_attempts: i32,
    /// When the lockout lifts, if one is in force.
    pub locked_until: Option<OffsetDateTime>,
    /// How many unused codes remain in the current set — the number worth showing someone before
    /// they need it.
    pub recovery_codes_remaining: i64,
    /// Whether a recovery retired the stored seed ([`RETIRED_STEP`]): the factor is off and no
    /// enrolment is waiting to be confirmed.
    pub retired: bool,
    /// Whether a replacement was begun over this factor and waits for its first code. The factor
    /// stays in force until then.
    pub replacement_pending: bool,
}

impl FactorState {
    /// Whether the factor is enrolled and therefore capable of making a grant effective.
    #[must_use]
    pub fn is_enrolled(&self) -> bool {
        self.enrolled_at.is_some()
    }

    /// Whether an enrolment was begun and never confirmed: a seed is waiting for its first code.
    /// Beginning another one replaces that seed with a new one and changes nothing else.
    #[must_use]
    pub fn is_pending(&self) -> bool {
        self.enrolled_at.is_none() && !self.retired
    }

    /// Whether guessing is currently locked out.
    #[must_use]
    pub fn is_locked(&self, now: OffsetDateTime) -> bool {
        self.locked_until.is_some_and(|until| until > now)
    }
}

/// What an enrolment hands back — **once**.
///
/// The raw recovery codes exist in exactly one HTTP response and nowhere else, ever (D99 §1: *"a
/// code the server can display twice is not a recovery code"*). They go to the owner's password
/// manager and to paper; Ever Now keeps hashes.
#[derive(Debug)]
pub struct Enrolment {
    /// The `otpauth://` URI to scan.
    pub provisioning_uri: String,
    /// The ten raw recovery codes.
    pub recovery_codes: Vec<String>,
}

/// Creates a session on the **admin** audience with the short staff TTL.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn create_admin_session(
    tx: &mut PgConnection,
    account_id: &str,
    now: OffsetDateTime,
) -> Result<IssuedToken> {
    crate::refuse_workspace_owned(&mut *tx, account_id, "hold a staff session").await?;
    let raw = mint_token();
    let expires_at = now + STAFF_SESSION_TTL;
    sqlx::query(
        "INSERT INTO session (token_hash, account_id, expires_at, created_at, audience)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(token_hash(&raw))
    .bind(account_id)
    .bind(expires_at)
    .bind(now)
    .bind(AUDIENCE_ADMIN)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    Ok(IssuedToken { raw, expires_at })
}

/// The full context of a live session, or `None` for anything else.
///
/// Unknown, expired and revoked answer alike, for the same reason [`crate::session_account`] makes
/// them indistinguishable: a caller must not be able to tell them apart.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn session_context(
    conn: &mut PgConnection,
    raw_token: &str,
    now: OffsetDateTime,
) -> Result<Option<SessionContext>> {
    let row = sqlx::query(
        "SELECT a.id, a.email, a.handle, a.suspended_at, a.workspace_id, a.deactivated_at,
                s.audience, s.totp_verified_at,
                s.created_at, s.expires_at
           FROM session s JOIN account a ON a.id = s.account_id
          WHERE s.token_hash = $1 AND s.revoked_at IS NULL AND s.expires_at > $2",
    )
    .bind(token_hash(raw_token))
    .bind(now)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    let Some(row) = row else { return Ok(None) };
    Ok(Some(SessionContext {
        account: read_account(&row)?,
        audience: row.try_get("audience").map_err(upstream)?,
        totp_verified_at: row.try_get("totp_verified_at").map_err(upstream)?,
        created_at: row.try_get("created_at").map_err(upstream)?,
        expires_at: row.try_get("expires_at").map_err(upstream)?,
    }))
}

/// The account's factor state, or `None` when it has never begun enrolling.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn factor_state(
    conn: &mut PgConnection,
    account_id: &str,
) -> Result<Option<FactorState>> {
    let row = sqlx::query(
        "SELECT t.enrolled_at, t.key_id, t.recovery_set_id, t.failed_attempts, t.locked_until,
                (SELECT count(*) FROM account_recovery_code r
                  WHERE r.account_id = t.account_id AND r.set_id = t.recovery_set_id
                    AND r.used_at IS NULL AND r.superseded_at IS NULL)::bigint AS remaining,
                COALESCE(t.last_used_step = $2, FALSE) AS retired,
                t.pending_cipher IS NOT NULL AS replacement_pending
           FROM account_totp t WHERE t.account_id = $1",
    )
    .bind(account_id)
    .bind(RETIRED_STEP)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    let Some(row) = row else { return Ok(None) };
    Ok(Some(FactorState {
        enrolled_at: row.try_get("enrolled_at").map_err(upstream)?,
        key_id: row.try_get("key_id").map_err(upstream)?,
        recovery_set_id: row.try_get("recovery_set_id").map_err(upstream)?,
        failed_attempts: row.try_get("failed_attempts").map_err(upstream)?,
        locked_until: row.try_get("locked_until").map_err(upstream)?,
        recovery_codes_remaining: row.try_get("remaining").map_err(upstream)?,
        retired: row.try_get("retired").map_err(upstream)?,
        replacement_pending: row.try_get("replacement_pending").map_err(upstream)?,
    }))
}

/// How many enrolments one account may BEGIN in a minute on the public site.
///
/// Beginning one asks for no code while no factor is enrolled, so without a limit of its own a
/// signed-in session could mint seeds and recovery-code sets in a loop. A person setting up an
/// authenticator begins once, or twice when the first QR code was lost.
pub const ENROLMENTS_PER_MINUTE: i64 = 5;

/// How many enrolments `account_id` began in the minute before `now`.
///
/// Counted from the recovery-code sets themselves: every enrolment mints exactly one set, in its
/// own transaction, so the count is exact across API replicas with no new store. It is the way
/// the workspace write budget is counted from the audit log. Asked AFTER [`begin_enrolment`] in
/// the same transaction, it counts the caller's own set too, and two requests racing cannot both
/// slip under the limit: the second waits on the factor row the first wrote.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn enrolments_in_last_minute(
    conn: &mut PgConnection,
    account_id: &str,
    now: OffsetDateTime,
) -> Result<i64> {
    sqlx::query_scalar(
        "SELECT count(DISTINCT set_id)::BIGINT FROM account_recovery_code
          WHERE account_id = $1 AND created_at > $2 AND created_at <= $3",
    )
    .bind(account_id)
    .bind(now - Duration::minutes(1))
    .bind(now)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)
}

/// Step one of enrolment: mint a seed and ten recovery codes, and return them **once**.
///
/// `enrolled_at` stays NULL — nothing is effective yet, and [`confirm_enrolment`] is the only
/// thing that changes that (D99 §1: enrolment must not complete until the codes have been shown
/// and acknowledged).
///
/// # Re-enrolment is gated, because otherwise the second factor is the first factor
///
/// `account_totp.account_id` is a primary key, so a second enrolment is an upsert. Left ungated,
/// the whole flow would be: take the mailbox, sign in with a magic link, enrol your own
/// authenticator over the live one, confirm, hold every scope. So a live factor may only be
/// replaced by a caller who has already presented one — `caller_verified` — which
/// `POST /v1/staff/2fa/recover` also satisfies, since recovery *is* the authenticated path for
/// someone who has genuinely lost their device.
///
/// # A replacement waits beside the factor it replaces
///
/// Over a live factor the new seed and its codes are stored as pending, and the factor, its
/// recovery codes and every session that presented it stay as they are until [`confirm_enrolment`]
/// puts the new one in its place. A replacement nobody finishes costs nothing; beginning another
/// drops the one before it.
///
/// With no live factor the seed is written as the factor itself, which **clears `totp_verified_at`
/// on every session of the account**, the caller's included: authority over a factor is only ever
/// earned by presenting that factor.
///
/// # Errors
/// [`EverNowError::Conflict`] when a live factor exists and the caller has not presented it, or when
/// the factor was turned on or off while this ran;
/// [`EverNowError::Internal`] on a crypto or RNG failure; [`EverNowError::Upstream`] on storage failure.
pub async fn begin_enrolment(
    tx: &mut PgConnection,
    key: &SeedKey,
    account: &Account,
    issuer: &str,
    caller_verified: bool,
    now: OffsetDateTime,
) -> Result<Enrolment> {
    // Locked before it is read: a replacement confirmed meanwhile makes its own recovery codes the live
    // ones, and which codes end below is told by that.
    sqlx::query("SELECT 1 FROM account_totp WHERE account_id = $1 FOR UPDATE")
        .bind(&account.id)
        .execute(&mut *tx)
        .await
        .map_err(upstream)?;
    let live = factor_state(&mut *tx, &account.id)
        .await?
        .filter(FactorState::is_enrolled);
    if live.is_some() && !caller_verified {
        return Err(EverNowError::Conflict(
            "a second factor is already enrolled for this account. Present it (or a recovery \
             code) before enrolling a new one"
                .to_owned(),
        ));
    }

    let seed = totp::mint_seed()?;
    let (cipher, nonce) = key.seal(&account.id, &seed)?;
    let set_id = Ulid::new().to_string();

    // Each statement writes only over the state read above: a factor turned on meanwhile is not
    // overwritten, and a recovery meanwhile is not followed by a replacement of what it turned off.
    let store = if live.is_some() {
        "UPDATE account_totp
            SET pending_cipher = $2, pending_nonce = $3, pending_key_id = $4, pending_set_id = $5,
                updated_at = $6
          WHERE account_id = $1 AND enrolled_at IS NOT NULL"
    } else {
        "INSERT INTO account_totp (account_id, secret_cipher, secret_nonce, key_id, enrolled_at,
                                   last_used_step, recovery_set_id, failed_attempts, locked_until,
                                   created_at, updated_at)
         VALUES ($1, $2, $3, $4, NULL, NULL, $5, 0, NULL, $6, $6)
         ON CONFLICT (account_id) DO UPDATE
            SET secret_cipher = EXCLUDED.secret_cipher,
                secret_nonce = EXCLUDED.secret_nonce,
                key_id = EXCLUDED.key_id,
                enrolled_at = NULL,
                last_used_step = NULL,
                recovery_set_id = EXCLUDED.recovery_set_id,
                failed_attempts = 0,
                locked_until = NULL,
                updated_at = EXCLUDED.updated_at
          WHERE account_totp.enrolled_at IS NULL"
    };
    let stored = sqlx::query(store)
        .bind(&account.id)
        .bind(&cipher)
        .bind(&nonce)
        .bind(key.id())
        .bind(&set_id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(upstream)?;
    if stored.rows_affected() != 1 {
        return Err(EverNowError::Conflict(
            "the second factor of this account changed a moment ago. Load the page again"
                .to_owned(),
        ));
    }

    let live_set = live
        .as_ref()
        .and_then(|factor| factor.recovery_set_id.as_deref());
    supersede_recovery_codes(&mut *tx, &account.id, &set_id, live_set, now).await?;

    let mut raw_codes = Vec::with_capacity(totp::RECOVERY_CODE_COUNT);
    for _ in 0..totp::RECOVERY_CODE_COUNT {
        let code = totp::mint_recovery_code()?;
        sqlx::query(
            "INSERT INTO account_recovery_code (account_id, code_hash, set_id, created_at)
             VALUES ($1, $2, $3, $4) ON CONFLICT (account_id, code_hash) DO NOTHING",
        )
        .bind(&account.id)
        .bind(totp::recovery_code_hash(&code))
        .bind(&set_id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(upstream)?;
        raw_codes.push(code);
    }

    if live.is_none() {
        clear_factor_verification(&mut *tx, &account.id).await?;
    }

    Ok(Enrolment {
        provisioning_uri: totp::provisioning_uri(
            issuer,
            account.email.as_deref().unwrap_or(&account.id),
            &seed,
        ),
        recovery_codes: raw_codes,
    })
}

/// Ends every set of recovery codes of the account except `set_id` and, when given, `live_set`.
///
/// They stop working without being deleted. D99 §1 requires re-enrolment to invalidate them; the
/// no-removal rule forbids the DELETE that would be the obvious way to do it, so they are stamped
/// superseded and simply never match again.
async fn supersede_recovery_codes(
    tx: &mut PgConnection,
    account_id: &str,
    set_id: &str,
    live_set: Option<&str>,
    now: OffsetDateTime,
) -> Result<()> {
    sqlx::query(
        "UPDATE account_recovery_code SET superseded_at = $2
          WHERE account_id = $1 AND superseded_at IS NULL AND set_id <> $3
            AND set_id IS DISTINCT FROM $4",
    )
    .bind(account_id)
    .bind(now)
    .bind(set_id)
    .bind(live_set)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// Step two: a live code proves the seed arrived, and the codes have been acknowledged.
///
/// Only this sets `enrolled_at`, which is the flag `require_scope` reads — so until someone can
/// produce a code from the authenticator they just configured, every grant they hold is inert.
///
/// When a replacement waits beside a live factor, the code is the replacement's: a right one puts it
/// in the factor's place, and a wrong one leaves the factor as it was.
///
/// Returns the accepted time step so the caller can stamp *its own* session verified from the code
/// it just saw, rather than inheriting a stale verification from before the seed changed.
///
/// # Errors
/// [`EverNowError::NotFound`] when no enrolment is pending; [`EverNowError::Invalid`] when the codes were
/// not acknowledged or the code does not match; [`EverNowError::TooMany`] under lockout;
/// [`EverNowError::Upstream`] on storage failure.
pub async fn confirm_enrolment(
    tx: &mut PgConnection,
    key: &SeedKey,
    account_id: &str,
    code: &str,
    codes_acknowledged: bool,
    now: OffsetDateTime,
) -> Result<u64> {
    if !codes_acknowledged {
        return Err(EverNowError::invalid(
            "confirm you have saved the recovery codes. They are shown once and cannot be shown \
             again",
        ));
    }
    if let Some(step) = confirm_replacement(&mut *tx, key, account_id, code, now).await? {
        return Ok(step);
    }
    let step = accept_code(tx, key, account_id, code, now).await?;
    sqlx::query(
        "UPDATE account_totp SET enrolled_at = COALESCE(enrolled_at, $2), updated_at = $2
          WHERE account_id = $1",
    )
    .bind(account_id)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    Ok(step)
}

/// Puts a waiting replacement in the live factor's place, or answers `None` when none is waiting.
///
/// The seed, the recovery codes and the verification of every session change together: the old
/// authenticator and its codes work until this commits and never after. The code's own step is
/// recorded, so it cannot be presented again, and a second confirmation that waited for this one
/// finds no replacement and is refused as a replay.
async fn confirm_replacement(
    tx: &mut PgConnection,
    key: &SeedKey,
    account_id: &str,
    code: &str,
    now: OffsetDateTime,
) -> Result<Option<u64>> {
    let row = sqlx::query(
        "SELECT pending_cipher, pending_nonce, pending_set_id, locked_until FROM account_totp
          WHERE account_id = $1 AND pending_cipher IS NOT NULL FOR UPDATE",
    )
    .bind(account_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(upstream)?;
    let Some(row) = row else { return Ok(None) };
    refuse_while_locked(&row, now)?;

    let cipher: Vec<u8> = row.try_get("pending_cipher").map_err(upstream)?;
    let nonce: Vec<u8> = row.try_get("pending_nonce").map_err(upstream)?;
    let set_id: String = row.try_get("pending_set_id").map_err(upstream)?;
    let seed = key.open(account_id, &cipher, &nonce)?;
    let unix = u64::try_from(now.unix_timestamp()).unwrap_or(0);
    let Some(step) = totp::matching_step(&seed, code, unix) else {
        record_failure(tx, account_id, now).await?;
        return Err(EverNowError::invalid("that code is not right"));
    };

    sqlx::query(
        "UPDATE account_totp
            SET secret_cipher = pending_cipher, secret_nonce = pending_nonce,
                key_id = pending_key_id, recovery_set_id = pending_set_id,
                pending_cipher = NULL, pending_nonce = NULL,
                pending_key_id = NULL, pending_set_id = NULL,
                enrolled_at = $3, last_used_step = $2, failed_attempts = 0, locked_until = NULL,
                updated_at = $3
          WHERE account_id = $1",
    )
    .bind(account_id)
    .bind(i64::try_from(step).unwrap_or(i64::MAX))
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    supersede_recovery_codes(&mut *tx, account_id, &set_id, None, now).await?;
    clear_factor_verification(&mut *tx, account_id).await?;
    Ok(Some(step))
}

/// Refuses while too many wrong codes have the factor locked. `row` carries `locked_until`.
fn refuse_while_locked(row: &sqlx::postgres::PgRow, now: OffsetDateTime) -> Result<()> {
    let locked_until: Option<OffsetDateTime> = row.try_get("locked_until").map_err(upstream)?;
    if locked_until.is_some_and(|until| until > now) {
        return Err(EverNowError::too_many(
            "too many wrong codes. The second factor is locked for a few minutes",
        ));
    }
    Ok(())
}

/// Verifies a code against an **enrolled** factor.
///
/// # Errors
/// [`EverNowError::NotFound`] when no factor is enrolled; [`EverNowError::Invalid`] for a wrong or
/// already-used code; [`EverNowError::TooMany`] under lockout; [`EverNowError::Upstream`] on storage
/// failure.
pub async fn verify_code(
    tx: &mut PgConnection,
    key: &SeedKey,
    account_id: &str,
    code: &str,
    now: OffsetDateTime,
) -> Result<u64> {
    let state = factor_state(&mut *tx, account_id).await?;
    if !state.is_some_and(|state| state.is_enrolled()) {
        return Err(EverNowError::not_found(
            "no second factor is enrolled for this account",
        ));
    }
    accept_code(tx, key, account_id, code, now).await
}

/// The shared code path: lock the row, decrypt, match, and advance the step by compare-and-set.
///
/// # The replay defence has to be atomic, and this is where that is decided
///
/// A read-then-write (`SELECT last_used_step` … `UPDATE`) is passed by **two concurrent requests
/// carrying the same intercepted code**: both read `last_used_step < N`, both write `N`, both are
/// told yes. The `FOR UPDATE` below serialises them and the `WHERE … < $step` predicate is what
/// actually decides — acceptance is `rows_affected == 1`, never the comparison that preceded it.
async fn accept_code(
    tx: &mut PgConnection,
    key: &SeedKey,
    account_id: &str,
    code: &str,
    now: OffsetDateTime,
) -> Result<u64> {
    let row = sqlx::query(
        "SELECT secret_cipher, secret_nonce, last_used_step, failed_attempts, locked_until
           FROM account_totp WHERE account_id = $1 FOR UPDATE",
    )
    .bind(account_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(upstream)?;
    let Some(row) = row else {
        return Err(EverNowError::not_found("no second factor for this account"));
    };
    refuse_while_locked(&row, now)?;

    let cipher: Vec<u8> = row.try_get("secret_cipher").map_err(upstream)?;
    let nonce: Vec<u8> = row.try_get("secret_nonce").map_err(upstream)?;
    let last_used_step: Option<i64> = row.try_get("last_used_step").map_err(upstream)?;
    // A recovery retired this seed ([`RETIRED_STEP`]): it matches nothing until `begin_enrolment`
    // writes a new one. Said in words, counted like any other wrong code, and decided before the
    // seed is even opened. The compare-and-set below would refuse it too; this is the message.
    if last_used_step == Some(RETIRED_STEP) {
        record_failure(tx, account_id, now).await?;
        return Err(EverNowError::invalid(
            "this second factor was turned off with a recovery code, and its codes no longer \
             work. Set up a new one",
        ));
    }
    let seed = key.open(account_id, &cipher, &nonce)?;

    let unix = u64::try_from(now.unix_timestamp()).unwrap_or(0);
    let Some(step) = totp::matching_step(&seed, code, unix) else {
        record_failure(tx, account_id, now).await?;
        return Err(EverNowError::invalid("that code is not right"));
    };

    // The comparison below is advisory; the UPDATE's own predicate is the gate. Keeping both means
    // a replay gets the honest message rather than a bare "not right".
    let replayed =
        last_used_step.is_some_and(|used| i64::try_from(step).unwrap_or(i64::MAX) <= used);

    let advanced = sqlx::query(
        "UPDATE account_totp
            SET last_used_step = $2, failed_attempts = 0, locked_until = NULL, updated_at = $3
          WHERE account_id = $1 AND (last_used_step IS NULL OR last_used_step < $2)",
    )
    .bind(account_id)
    .bind(i64::try_from(step).unwrap_or(i64::MAX))
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;

    if advanced.rows_affected() == 1 {
        return Ok(step);
    }
    record_failure(tx, account_id, now).await?;
    Err(EverNowError::invalid(if replayed {
        "that code has already been used. Wait for the next one"
    } else {
        "that code is not right"
    }))
}

/// Counts one failure and locks the factor at [`FAILURE_LIMIT`].
async fn record_failure(
    tx: &mut PgConnection,
    account_id: &str,
    now: OffsetDateTime,
) -> Result<()> {
    sqlx::query(
        "UPDATE account_totp
            SET failed_attempts = failed_attempts + 1,
                locked_until = CASE WHEN failed_attempts + 1 >= $2 THEN $3 ELSE locked_until END,
                updated_at = $4
          WHERE account_id = $1",
    )
    .bind(account_id)
    .bind(FAILURE_LIMIT)
    .bind(now + FAILURE_LOCKOUT)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// The replay step a recovery leaves on the row: a step no authenticator will ever reach.
///
/// # Why a recovery has to retire the seed, and why this way
///
/// A recovery code is spent because the authenticator is presumed LOST — which includes "in
/// somebody else's hands". Clearing `enrolled_at` alone left the old seed on the row, and
/// [`confirm_enrolment`] accepts any live code for the stored seed and sets `enrolled_at` again:
/// whoever held the lost phone and a signed-in browser could turn the lost factor back on, and
/// the owner's own "set up" would then need the thief's code.
///
/// The seed cannot be cleared (the column is `NOT NULL`) and cannot be replaced here (this
/// function is handed no key to seal a new one with, and gains none: two callers, one of them
/// the staff route). So the row's own replay defence is used instead. Acceptance of a code is one
/// compare-and-set, `last_used_step < step`; with the step at `i64::MAX` no code of that seed can
/// ever pass it again. [`begin_enrolment`] writes a fresh seed and resets the step to `NULL`, and
/// that is the only way out. No migration, and no second meaning for any column: "the last step
/// used" is simply set past every step there is.
pub const RETIRED_STEP: i64 = i64::MAX;

/// Consumes one recovery code from the **current** set.
///
/// The factor is presumed lost, so this deliberately does **not** restore it: `enrolled_at` is
/// cleared, which makes every grant inert again until a fresh seed is enrolled, and the seed is
/// retired ([`RETIRED_STEP`]) so that it cannot be confirmed back into service. A replacement begun
/// over it is dropped for the same reason: whoever holds the lost device may have begun it.
///
/// Refused, with the code left unspent, when no factor is enrolled: there is nothing to recover
/// from, and answering "your second factor is off" would report a reset that did not happen.
///
/// Shares the lockout counter with [`verify_code`], so an attacker gets one budget across both
/// lanes rather than two. The lockout is checked before the code is looked at.
///
/// # Errors
/// [`EverNowError::NotFound`] when no factor exists; [`EverNowError::Conflict`] when one exists and
/// is not enrolled; [`EverNowError::Invalid`] for an unknown, used or superseded code;
/// [`EverNowError::TooMany`] under lockout; [`EverNowError::Upstream`] on storage failure.
pub async fn consume_recovery_code(
    tx: &mut PgConnection,
    account_id: &str,
    code: &str,
    now: OffsetDateTime,
) -> Result<()> {
    let row = sqlx::query(
        "SELECT recovery_set_id, locked_until, enrolled_at
           FROM account_totp WHERE account_id = $1 FOR UPDATE",
    )
    .bind(account_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(upstream)?;
    let Some(row) = row else {
        return Err(EverNowError::not_found("no second factor for this account"));
    };
    refuse_while_locked(&row, now)?;
    let enrolled_at: Option<OffsetDateTime> = row.try_get("enrolled_at").map_err(upstream)?;
    if enrolled_at.is_none() {
        return Err(EverNowError::Conflict(
            "no second factor is enrolled on this account, so there is nothing to recover. Set \
             one up"
                .to_owned(),
        ));
    }
    let set_id: Option<String> = row.try_get("recovery_set_id").map_err(upstream)?;
    let Some(set_id) = set_id else {
        return Err(EverNowError::invalid("that recovery code is not usable"));
    };

    // The consuming UPDATE is the gate — the same discipline `verify_login` uses for magic links.
    // A read-then-write would let two racing redemptions both spend one code.
    let consumed = sqlx::query(
        "UPDATE account_recovery_code SET used_at = $3
          WHERE account_id = $1 AND code_hash = $2 AND set_id = $4
            AND used_at IS NULL AND superseded_at IS NULL",
    )
    .bind(account_id)
    .bind(totp::recovery_code_hash(code))
    .bind(now)
    .bind(&set_id)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;

    if consumed.rows_affected() != 1 {
        record_failure(tx, account_id, now).await?;
        return Err(EverNowError::invalid("that recovery code is not usable"));
    }

    sqlx::query(
        "UPDATE account_totp
            SET enrolled_at = NULL, last_used_step = $3, failed_attempts = 0, locked_until = NULL,
                pending_cipher = NULL, pending_nonce = NULL, pending_key_id = NULL,
                pending_set_id = NULL, updated_at = $2
          WHERE account_id = $1",
    )
    .bind(account_id)
    .bind(now)
    .bind(RETIRED_STEP)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// What a spent recovery code did, beyond turning the factor off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recovered {
    /// How many OTHER sessions of the account were signed out.
    pub sessions_revoked: u64,
}

/// Spends one recovery code for `account` and does, in the caller's transaction, everything that
/// has to happen with it or not at all:
///
/// 1. the code is consumed and the factor turned off, its seed retired
///    ([`consume_recovery_code`]);
/// 2. every other session of the account is signed out. Until a new factor is confirmed a
///    session is all there is, and any live session could otherwise enrol a factor of its own —
///    which nothing would ask a code for, because none is enrolled;
/// 3. the account's address is told, in one plain mail written to the mail outbox in this same
///    transaction: it is sent only if the recovery commits, and a recovery never commits
///    without it. A workspace-owned account has no address and cannot sign in, so it never
///    reaches this.
///
/// Both callers use it: the public site's route and the staff route. The staff path is therefore
/// exactly as strict as the owner's.
///
/// # Errors
/// As [`consume_recovery_code`]; nothing of the three is written when it refuses, except the
/// failure count it leaves for the caller to commit.
pub async fn recover_factor(
    tx: &mut PgConnection,
    account: &Account,
    code: &str,
    keep_session: &str,
    now: OffsetDateTime,
) -> Result<Recovered> {
    consume_recovery_code(tx, &account.id, code, now).await?;
    let sessions_revoked = crate::revoke_other_sessions(tx, &account.id, keep_session).await?;
    if let Some(email) = account.email.as_deref() {
        let at = now
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default();
        sqlx::query("INSERT INTO mail_outbox (to_email, subject, body) VALUES ($1, $2, $3)")
            .bind(email)
            .bind("The second factor on your Ever Now account was turned off")
            .bind(format!(
                "The second factor on your Ever Now account was turned off with a recovery code \
                 at {at}. Every other session of the account was signed out.\n\nSet up a new \
                 authenticator to protect your workspace actions again. Staff access requires a \
                 second factor.\n\nIf this was not you, sign in, set up a new second factor at \
                 once, and contact support.",
            ))
            .execute(&mut *tx)
            .await
            .map_err(upstream)?;
    }
    Ok(Recovered { sessions_revoked })
}

/// Stamps one session as having presented the second factor.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn mark_session_verified(
    conn: &mut PgConnection,
    raw_token: &str,
    now: OffsetDateTime,
) -> Result<()> {
    sqlx::query("UPDATE session SET totp_verified_at = $2 WHERE token_hash = $1")
        .bind(token_hash(raw_token))
        .bind(now)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    Ok(())
}

/// De-authenticates **every** session of one account with respect to the second factor.
///
/// Called whenever the seed is rewritten. Returns how many sessions were affected, which is worth
/// having in a log: it is the number of browsers that were carrying authority over a factor that
/// no longer exists.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn clear_factor_verification(conn: &mut PgConnection, account_id: &str) -> Result<u64> {
    let cleared = sqlx::query(
        "UPDATE session SET totp_verified_at = NULL
          WHERE account_id = $1 AND totp_verified_at IS NOT NULL",
    )
    .bind(account_id)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(cleared.rows_affected())
}

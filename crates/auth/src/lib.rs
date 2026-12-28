// SPDX-License-Identifier: Apache-2.0
//! Sessions, magic-link login and accounts (D12: Rust-native, in-house).
//!
//! The pattern is Ever's own earlier auth crate, kept where it fits and replaced where it does not
//! (D63 permits copying; D12 names the pattern): bearer tokens are 256-bit values from the OS
//! RNG, stored **only as SHA-256 hashes**, TTL'd, and single-purpose — a login token proves an
//! e-mail once, a session proves an account until it expires or is revoked. The earlier crate's
//! filesystem session store is deliberately NOT copied: this stack's truth lives in Postgres,
//! in the same transaction as the domain change that needed the identity.
//!
//! # The magic-link flow (the MVP's only login)
//!
//! 1. `issue_login` writes a hashed one-shot token AND the e-mail carrying it into
//!    `mail_outbox`, in one transaction — a link that was issued but never recorded for
//!    sending cannot exist.
//! 2. `verify_login` consumes the token (single-use, race-safe: the consuming UPDATE is the
//!    gate), creates the account on first login, and returns it.
//! 3. `create_session` / `session_account` / `revoke_session` are the cookie's lifecycle. The
//!    raw session token exists in exactly two places: the Set-Cookie header and the visitor's
//!    browser.
//!
//! No passwords anywhere, by design: nothing to leak, nothing to reset (D12).
//!
//! # The second door: an OIDC issuer (spec 044)
//!
//! [`oidc`] signs a person in through Ever ID beside the magic link. It ends in the same
//! [`create_session`], and an account it creates is created exactly the way a first magic-link
//! sign-in creates one — through a proven address, here proven by the issuer. It never takes over
//! an account that already exists (the module doc says why). Which doors a deployment offers is the
//! API's configuration, not this crate's.
//!
//! # Capability scopes and the staff second factor
//!
//! Three modules extend this crate to what D82, D97 and D99 require, and they are separate files
//! because they answer separate questions:
//!
//! - [`scopes`] — the closed capability vocabulary and the grant table. **There is no `is_staff`
//!   bit** (spec 019 US7 AC2); being staff is holding at least one live grant, and nothing else.
//! - [`totp`] — RFC 6238 codes, the seed's encryption at rest, and recovery codes.
//! - [`staff`] — the state machine: enrol-before-effect, one acceptance per time step, the shorter
//!   staff session, and what a seed rewrite does to existing sessions.
//!
//! 🛑 **The TOTP seed is the one secret here that is NOT a hash.** D12's discipline — a SHA-256 of
//! a 256-bit random value, and nothing reversible in the database — cannot cover a value that
//! verification needs in plaintext. D97 §1 amends D12 in scope rather than overturning it and
//! names the compensations; [`totp`] implements them, and the reasoning is written there rather
//! than here so nobody meets the exception without the argument for it.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

pub mod keys;
pub mod oidc;
pub mod scopes;
pub mod staff;
pub mod totp;
pub mod workspace;

pub use keys::{ApiKeySummary, CapRefusal, IssuedKey, KeyCaps, KeyIdentity};
pub use oidc::{
    ExternalIdentity, IdentityRefusal, OIDC_LOGIN_TTL, OidcAttempt, begin_oidc_login,
    consume_oidc_login, sign_in_with_identity,
};
pub use scopes::{Scope, ScopeGrant};
pub use staff::{
    AUDIENCE_ADMIN, AUDIENCE_PUBLIC, Enrolment, FactorState, STAFF_SESSION_TTL, SessionContext,
};
pub use totp::SeedKey;

use ever_now_core::{
    EverNowError, RequestFingerprint, Result, handle_skeleton, is_claimable_handle,
    reserved_confusable,
};
use rand::TryRngCore as _;
use sha2::{Digest as _, Sha256};
use sqlx::{PgConnection, Row as _};
use time::{Duration, OffsetDateTime};
use ulid::Ulid;

/// How long a magic link works. Short, because the link is a credential in an inbox — long
/// enough to survive greylisting and a slow phone, nothing more.
pub const LOGIN_TOKEN_TTL: Duration = Duration::minutes(15);

/// How many magic links one address may be sent inside [`LOGIN_ISSUE_WINDOW`].
///
/// The address in a login request is not the caller’s to prove: anyone may post any e-mail to the
/// endpoint, so without a limit anyone may make Ever Now mail a stranger as fast as it answers. The
/// cost lands on that person,s inbox and on our sending reputation, and neither of them agreed to
/// it.
///
/// Five is chosen to sit above real human retrying — a link lost to a spam filter, a second device,
/// an impatient second click — and well below anything that reads as a mailing. It is per ADDRESS
/// rather than per account on purpose: an address with no account is precisely the one worth
/// protecting, because it belongs to someone with no relationship to us at all.
pub const LOGIN_ISSUE_LIMIT: i32 = 5;

/// The window [`LOGIN_ISSUE_LIMIT`] is counted over.
///
/// Matches [`LOGIN_TOKEN_TTL`] deliberately: the question a limit should answer is "how many live
/// links may one inbox be holding", and a window shorter than the token’s life would let an address
/// accumulate more usable links than the limit names.
pub const LOGIN_ISSUE_WINDOW: Duration = LOGIN_TOKEN_TTL;

/// How long a session lives. Renewal is a fresh login — magic links are cheap.
pub const SESSION_TTL: Duration = Duration::days(30);

/// An account, as every caller sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    /// ULID, the stable identity money and sessions key on.
    pub id: String,
    /// The proven mailbox — the account's login and its only recovery path.
    ///
    /// `None` only for a **workspace-owned seller account** (spec 034, D120 §2): a seller with one
    /// handle, a profile and sales, but no mailbox and no login, because the workspace's people sign
    /// in as themselves and act for it. Every reader must handle `None` — seller mail for such an
    /// account goes to the workspace's owner and admins ([`crate::workspace::seller_recipients`]),
    /// never to a missing address.
    pub email: Option<String>,
    /// The root-namespace handle, once claimed (selling requires one; buying does not).
    pub handle: Option<String>,
    /// When staff suspended this account (D78 §2, scope `account.suspend`), or `None`.
    ///
    /// It rides on [`Account`] rather than being read separately because the alternative is a
    /// second round trip on every money action, and a check with a cost is a check somebody
    /// eventually skips "just on this one lane". Present here, every caller that has already
    /// resolved an account refuses in one branch — see `ever_now_api::auth::refuse_suspended`.
    pub suspended_at: Option<OffsetDateTime>,
    /// The workspace that owns this account, when it is a workspace-owned seller account (D120).
    ///
    /// Carried on the account for the same reason `suspended_at` is: the paths that must refuse a
    /// workspace-owned account — sign-in, sessions, keys, every buy lane (FR-006) — have already
    /// resolved it, and a refusal that costs a second read is one somebody eventually skips.
    pub workspace_id: Option<String>,
    /// When the account was deactivated (spec 034 US9): it sells nothing and leaves every public
    /// surface until it is reactivated. Reversible, unlike a handle retirement (D88).
    pub deactivated_at: Option<OffsetDateTime>,
}

impl Account {
    /// Whether this is a workspace-owned seller account (no mailbox, no login, no buy side).
    #[must_use]
    pub const fn is_workspace_owned(&self) -> bool {
        self.workspace_id.is_some() && self.email.is_none()
    }
}

/// A freshly minted bearer token: the raw value leaves the process exactly once.
#[derive(Debug)]
pub struct IssuedToken {
    /// The raw token — hand it to the one channel that carries it, then drop it.
    pub raw: String,
    /// When it stops working.
    pub expires_at: OffsetDateTime,
}

/// 256 bits from the OS RNG, hex-encoded (the same token discipline as before, minus base64 — hex
/// needs no alphabet decisions and survives every URL and header unescaped).
pub(crate) fn mint_token() -> String {
    let mut bytes = [0_u8; 32];
    // The OS RNG is allowed to fail in theory; a credential minted from a failed fill would be
    // zeros, so this is one of the few places a panic is more correct than any fallback.
    #[expect(
        clippy::expect_used,
        reason = "a token from a failed RNG must never exist"
    )]
    rand::rngs::OsRng
        .try_fill_bytes(&mut bytes)
        .expect("the OS random source is unavailable");
    hex(&bytes)
}

/// SHA-256 of a raw token — the only form that touches the database. Unsalted deliberately:
/// the preimage is a uniform 256-bit value, so a rainbow table would have to enumerate 2^256
/// inputs; salting adds nothing but a second column.
pub(crate) fn token_hash(raw: &str) -> String {
    hex(&Sha256::digest(raw.as_bytes()))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use core::fmt::Write as _;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut out, b| {
            let _ = write!(out, "{b:02x}");
            out
        })
}

pub(crate) fn upstream(error: impl core::fmt::Display) -> EverNowError {
    EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}

/// A conservative e-mail shape check: one `@`, something on both sides, no whitespace.
///
/// Deliberately NOT a full RFC parse — the mailbox is verified by delivering to it, which is
/// the only check that means anything. This exists to refuse obvious garbage before a row and
/// an outbox mail are written for it.
fn plausible_email(email: &str) -> bool {
    let Some((local, domain)) = email.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && email.len() <= 254
        && !email.chars().any(char::is_whitespace)
}

/// The field-set version of the login-issue lock key. Bumping it would put concurrent old and new
/// binaries on DIFFERENT locks for the same address during a rolling deploy — which is a decision
/// to make deliberately, not a constant to touch in passing.
const LOGIN_ISSUE_LOCK_VERSION: u16 = 1;

/// The advisory-lock key for one address's link issuance.
///
/// Length-framed through [`RequestFingerprint`] for the same reason every other key here is: the
/// value is user text, and with a plain separator two different inputs can hash alike. Two
/// addresses colliding into one lock would be invisible — it would look like a slow login, never
/// like a bug — which is precisely the kind of defect worth spending a hash on.
fn login_issue_lock_key(email: &str) -> String {
    RequestFingerprint::new("auth.login-issue", LOGIN_ISSUE_LOCK_VERSION)
        .field(email)
        .finish()
}

/// Issues a magic-link login token and queues the e-mail that carries it, in ONE transaction.
///
/// **`tx` must be inside a transaction.** The per-address rate limit is enforced with a
/// transaction-scoped advisory lock, and outside a transaction that lock is released the instant
/// it is taken — the limit would still refuse an honest sequential caller and silently stop
/// bounding a concurrent one.
///
/// `login_url` is the verification URL prefix the link is built on (the WEB origin's
/// `/login/verify` — the cookie must be set on the web origin, so the link must land there).
///
/// Returns the issued token so a DEV environment can surface it without SMTP; production
/// callers drop it and let the outbox drain to a real sender.
///
/// # Errors
/// [`EverNowError::Invalid`] for an implausible e-mail; [`EverNowError::Upstream`] on storage
/// failure.
pub async fn issue_login(
    tx: &mut PgConnection,
    email: &str,
    login_url: &str,
    now: OffsetDateTime,
) -> Result<IssuedToken> {
    let email = email.trim().to_lowercase();
    if !plausible_email(&email) {
        return Err(EverNowError::invalid(
            "that does not look like an e-mail address",
        ));
    }
    // Serialise per address BEFORE the count, because counting then inserting is not atomic and
    // the gap is not small. It is tempting to reason that skipping the lock "lets an attacker send
    // one extra mail"; measured, sixty-four concurrent requests for one address, at a limit of
    // five, deliver TEN sign-in mails. The overshoot is not a constant — it is however many
    // requests fit inside the window
    // between the read and the commit, which is exactly the quantity an attacker controls. A limit
    // whose real value is set by the attacker's concurrency is not a limit.
    //
    // A transaction-scoped advisory lock closes it: it is taken on the ADDRESS, so unrelated
    // logins never contend and the cost to an honest caller is one round trip on a path that runs
    // once per sign-in; it is held until the caller commits or rolls back, so it cannot leak; and
    // it exists whether or not a `login_token` row does, which is the property no row lock can
    // offer here — the first request for an address has nothing to lock. That last point is the
    // same one the rank board-day lock turns on.
    //
    // The lock is `_xact_` and therefore requires the caller to be IN a transaction — which this
    // function already documents and every caller already does, since the token and its mail are
    // promised to land together or not at all. Outside one, Postgres would take and drop the lock
    // inside its own implicit transaction and the limit would quietly go back to best-effort.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
        .bind(login_issue_lock_key(&email))
        .execute(&mut *tx)
        .await
        .map_err(upstream)?;

    // What the count must not do is drift: it is over a fixed window ending at `now`, not over
    // "recent" rows.
    let issued_recently: i64 = sqlx::query(
        "SELECT count(*)::bigint AS n FROM login_token
         WHERE email = $1 AND created_at > $2",
    )
    .bind(&email)
    .bind(now - LOGIN_ISSUE_WINDOW)
    .fetch_one(&mut *tx)
    .await
    .map_err(upstream)?
    .try_get("n")
    .map_err(upstream)?;
    if issued_recently >= i64::from(LOGIN_ISSUE_LIMIT) {
        // Says nothing about whether the address has an account. The refusal is about the rate, and
        // a message that distinguished "you are asking too often" from "that address is unknown"
        // would turn this endpoint into an account oracle for anyone willing to hit the limit.
        return Err(EverNowError::too_many(
            "too many sign-in links requested for that address. Try again shortly",
        ));
    }

    let raw = mint_token();
    let expires_at = now + LOGIN_TOKEN_TTL;
    sqlx::query("INSERT INTO login_token (token_hash, email, expires_at) VALUES ($1, $2, $3)")
        .bind(token_hash(&raw))
        .bind(&email)
        .bind(expires_at)
        .execute(&mut *tx)
        .await
        .map_err(upstream)?;

    // The mail rides the same transaction: an issued-but-unsendable link cannot exist.
    let link = format!("{login_url}?token={raw}");
    sqlx::query("INSERT INTO mail_outbox (to_email, subject, body) VALUES ($1, $2, $3)")
        .bind(&email)
        .bind("Your Ever Now sign-in link")
        .bind(format!(
            "Sign in to Ever Now:\n\n{link}\n\nThe link works once and expires in 15 minutes. \
             If you did not ask for it, ignore this mail. Nothing happens without the link.",
        ))
        .execute(&mut *tx)
        .await
        .map_err(upstream)?;

    Ok(IssuedToken { raw, expires_at })
}

/// Consumes a magic-link token: single-use, race-safe, account created on first login.
///
/// The consuming UPDATE is the gate — two racing verifications both reach it, exactly one
/// matches `consumed_at IS NULL`, and the loser gets the same "expired or used" answer as a
/// stale link. No read-then-write window exists.
///
/// # Errors
/// [`EverNowError::Invalid`] for an unknown, expired or already-used token;
/// [`EverNowError::Upstream`] on storage failure.
pub async fn verify_login(
    tx: &mut PgConnection,
    raw_token: &str,
    now: OffsetDateTime,
) -> Result<Account> {
    let row = sqlx::query(
        "UPDATE login_token SET consumed_at = $2
         WHERE token_hash = $1 AND consumed_at IS NULL AND expires_at > $2
         RETURNING email",
    )
    .bind(token_hash(raw_token))
    .bind(now)
    .fetch_optional(&mut *tx)
    .await
    .map_err(upstream)?;
    let Some(row) = row else {
        return Err(EverNowError::invalid(
            "this sign-in link is expired or already used",
        ));
    };
    let email: String = row.try_get("email").map_err(upstream)?;

    // First login creates the account; every later one finds it. ON CONFLICT keyed on the
    // e-mail so two racing first logins converge on one account.
    sqlx::query("INSERT INTO account (id, email) VALUES ($1, $2) ON CONFLICT (email) DO NOTHING")
        .bind(Ulid::new().to_string())
        .bind(&email)
        .execute(&mut *tx)
        .await
        .map_err(upstream)?;
    account_by_email(tx, &email)
        .await?
        .ok_or_else(|| EverNowError::internal("account vanished between insert and read"))
}

/// Creates a session for an account. The raw token goes into the cookie and nowhere else.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn create_session(
    tx: &mut PgConnection,
    account_id: &str,
    now: OffsetDateTime,
) -> Result<IssuedToken> {
    refuse_workspace_owned(&mut *tx, account_id, "be signed in to").await?;
    let raw = mint_token();
    let expires_at = now + SESSION_TTL;
    sqlx::query("INSERT INTO session (token_hash, account_id, expires_at) VALUES ($1, $2, $3)")
        .bind(token_hash(&raw))
        .bind(account_id)
        .bind(expires_at)
        .execute(&mut *tx)
        .await
        .map_err(upstream)?;
    Ok(IssuedToken { raw, expires_at })
}

/// Refuses a workspace-owned seller account on a path that only a person may take (spec 034
/// FR-006): a session, a key, a staff session. Explicit rather than "it has no e-mail, so it can
/// never get here": the login path would refuse it by accident today, and an accident is not a
/// guarantee the next caller of `create_session` inherits.
///
/// # Errors
/// [`EverNowError::Invalid`] for a workspace-owned account; [`EverNowError::Upstream`] on storage failure.
pub(crate) async fn refuse_workspace_owned(
    conn: &mut PgConnection,
    account_id: &str,
    action: &str,
) -> Result<()> {
    let owned: Option<bool> = sqlx::query_scalar(
        "SELECT workspace_id IS NOT NULL AND email IS NULL FROM account WHERE id = $1",
    )
    .bind(account_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    if owned == Some(true) {
        return Err(EverNowError::invalid(format!(
            "a seller account a workspace owns cannot {action}: the workspace's people sign in as \
             themselves and act for it"
        )));
    }
    Ok(())
}

/// The account a live session belongs to, or `None` for anything else — unknown, expired and
/// revoked all answer alike, because a caller must not be able to distinguish them.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn session_account(
    conn: &mut PgConnection,
    raw_token: &str,
    now: OffsetDateTime,
) -> Result<Option<Account>> {
    let row = sqlx::query(
        "SELECT a.id, a.email, a.handle, a.suspended_at, a.workspace_id, a.deactivated_at
           FROM session s JOIN account a ON a.id = s.account_id
          WHERE s.token_hash = $1 AND s.revoked_at IS NULL AND s.expires_at > $2",
    )
    .bind(token_hash(raw_token))
    .bind(now)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.map(|row| read_account(&row)).transpose()
}

/// Revokes every live session of `account_id` EXCEPT the one `keep_raw_token` names, and says how
/// many that was. Public-site and admin sessions alike: they are rows of one table.
///
/// For the moment an account's second factor is reset: whoever else is signed in as this person
/// must not be, because until a new factor is confirmed a session is all there is.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn revoke_other_sessions(
    conn: &mut PgConnection,
    account_id: &str,
    keep_raw_token: &str,
) -> Result<u64> {
    let revoked = sqlx::query(
        "UPDATE session SET revoked_at = now()
          WHERE account_id = $1 AND revoked_at IS NULL AND token_hash <> $2",
    )
    .bind(account_id)
    .bind(token_hash(keep_raw_token))
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(revoked.rows_affected())
}

/// Revokes one session (logout). Idempotent: revoking a dead session is a no-op, not an error.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn revoke_session(conn: &mut PgConnection, raw_token: &str) -> Result<()> {
    sqlx::query(
        "UPDATE session SET revoked_at = now() WHERE token_hash = $1 AND revoked_at IS NULL",
    )
    .bind(token_hash(raw_token))
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// Claims a root-namespace handle for an account — the moment an account becomes a SELLER.
///
/// One handle per account, forever-unique across accounts (the column's constraints), and only
/// names the namespace regime admits ([`is_claimable_handle`]). Claiming is idempotent for the
/// handle the account already holds and refused for a different one: a handle is an identity,
/// not a display name to rotate.
///
/// # Errors
/// [`EverNowError::Invalid`] for an inadmissible name, a taken name, or an account that already
/// holds a different handle; [`EverNowError::Upstream`] on storage failure.
pub async fn claim_handle(tx: &mut PgConnection, account_id: &str, handle: &str) -> Result<()> {
    if !is_claimable_handle(handle) {
        return Err(EverNowError::invalid(
            "handles are 3–30 characters, lowercase letter first, letters/digits/hyphens; reserved names are pages, never sellers",
        ));
    }
    // The confusable wall, at the booking's write point too (D97 §4). The checkout intent already
    // refuses a look-alike, but that check and this write are apart in time — a confusable handle
    // can be claimed by someone else between them — so the name is folded once more here, against
    // both the reserved list and existing handles, inside the transaction that writes it. A
    // look-alike is refused the same way a taken name is: `Invalid`, which the booking turns into a
    // refund rather than a stranded charge.
    if reserved_confusable(handle).is_some() {
        return Err(EverNowError::invalid(
            "that handle is too close to a reserved name. Pick another",
        ));
    }
    if let Some(existing) = handle_confusable_with_existing(&mut *tx, handle).await? {
        return Err(EverNowError::invalid(format!(
            "that handle is too close to `{existing}`, which is taken. Pick another"
        )));
    }
    // D88: a retired name is gone, not free. Refused in the same transaction that would write it,
    // so a name retired between the caller's check and this write is still refused — and refused
    // REASON-FREE, because the public answer may not disclose why a name ended or who held it.
    // `POST /v1/handles/claim` turns this into a 410 before ever reaching here; this is the layer
    // that a second caller, a CLI, or a future booking path cannot forget.
    if handle_retirement(&mut *tx, handle).await?.is_some() {
        return Err(EverNowError::invalid("handle_gone"));
    }
    let updated = sqlx::query(
        "UPDATE account SET handle = $2 WHERE id = $1 AND (handle IS NULL OR handle = $2)",
    )
    .bind(account_id)
    .bind(handle)
    .execute(&mut *tx)
    .await
    .map_err(|error| {
        // The unique violation is the availability check — a race cannot slip past it.
        if error.to_string().contains("account_handle_key") {
            EverNowError::invalid("that handle is taken")
        } else {
            upstream(error)
        }
    })?;
    if updated.rows_affected() == 0 {
        return Err(EverNowError::invalid(
            "this account already sells under a different handle",
        ));
    }
    Ok(())
}

/// Looks an account up by id.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn account_by_id(conn: &mut PgConnection, id: &str) -> Result<Option<Account>> {
    let row = sqlx::query("SELECT id, email, handle, suspended_at, workspace_id, deactivated_at FROM account WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(upstream)?;
    row.map(|row| read_account(&row)).transpose()
}

/// Looks an account up by its claimed handle — how an event naming a SELLER (a handle, never an
/// account id) becomes someone a notification can reach.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn account_by_handle(conn: &mut PgConnection, handle: &str) -> Result<Option<Account>> {
    let row = sqlx::query("SELECT id, email, handle, suspended_at, workspace_id, deactivated_at FROM account WHERE handle = $1")
        .bind(handle)
        .fetch_optional(&mut *conn)
        .await
        .map_err(upstream)?;
    row.map(|row| read_account(&row)).transpose()
}

/// A retired handle, as the PUBLIC is allowed to know it (D88).
///
/// Deliberately three fields. `handle_retirement` also stores a reason and the prior owner, and
/// spec 007's data model says both stay private — *"retirement reason, prior owner and release
/// eligibility remain private"*. They are not on this struct at all rather than being filtered by
/// each caller, because a field that exists is a field somebody serialises: the way a private
/// column leaks is never a decision, it is a `..row` in a handler written a month later.
#[derive(Debug, Clone)]
pub struct HandleRetirement {
    /// The folded handle this retirement is about.
    pub handle: String,
    /// Which life of the name ended. 1 for the first; a reissue would start 2 and inherit nothing.
    pub generation: i32,
    /// When it ended. Public because "this name is gone" is only useful with a date beside it.
    pub retired_at: OffsetDateTime,
}

/// Whether `handle` is retired — the ONE place that question is answered.
///
/// Both callers matter and they answer differently: `GET /v1/handles/{h}/state` turns `Some` into
/// the third state and the web root turns it into a `410`, while [`claim_handle`] turns it into a
/// refusal inside the claiming transaction. One function so those two can never disagree about
/// what retired means — and the database has the same rule as a trigger underneath both, because
/// D88 says no direct SQL grant may reassign a retired handle either.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn handle_retirement(
    conn: &mut PgConnection,
    handle: &str,
) -> Result<Option<HandleRetirement>> {
    let row = sqlx::query(
        "SELECT handle, generation, retired_at FROM handle_retirement WHERE handle = $1",
    )
    .bind(handle.trim().to_lowercase())
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(row.map(|row| HandleRetirement {
        handle: row.get("handle"),
        generation: row.get("generation"),
        retired_at: row.get("retired_at"),
    }))
}

/// The existing handle `wanted` is a confusable of, if any (D97 §4). Two handles collide when
/// they reduce to the same skeleton — hyphens stripped and digit-for-letter / look-alike classes
/// folded — so `wren-hal1iday-4c` is refused against a live `wren-halliday-4c`.
///
/// The skeleton is computed in Rust ([`handle_skeleton`]) for the queried name and in SQL for the
/// stored column; **the two expressions MUST fold identically** — `translate(…,'01l53','oiise')`
/// mirrors the Rust match arm-for-arm. The comparison is deliberately NOT the exact-match one
/// (`account_by_handle` / the unique constraint own that, with a distinct "taken" message); a
/// caller runs the exact check first, so any row this finds is a genuine look-alike, not the same
/// name.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn handle_confusable_with_existing(
    conn: &mut PgConnection,
    wanted: &str,
) -> Result<Option<String>> {
    handle_confusable_with_other(conn, wanted, wanted).await
}

/// [`handle_confusable_with_existing`], also leaving `moving_from` out: for a rename, where the
/// handle the seller holds now is about to be retired and is no look-alike to object to.
///
/// Excluded in the query rather than filtered from its answer: the query returns ONE row, and a
/// row that was the old handle would hide a second, real look-alike behind it.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn handle_confusable_with_other(
    conn: &mut PgConnection,
    wanted: &str,
    moving_from: &str,
) -> Result<Option<String>> {
    let skeleton = handle_skeleton(wanted);
    let existing: Option<String> = sqlx::query_scalar(
        "SELECT handle FROM account
          WHERE handle IS NOT NULL
            AND handle <> $2
            AND handle <> $3
            AND translate(replace(lower(handle), '-', ''), '01l53', 'oiise') = $1
          LIMIT 1",
    )
    .bind(&skeleton)
    .bind(wanted)
    .bind(moving_from)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(existing)
}

/// Normalises an address the way every path here does: trimmed, lower-cased.
///
/// One function, because the checkout compares an address it recorded against the account table
/// and against a contact a rail reports, and two normalisations would let one person become two
/// accounts.
#[must_use]
pub fn normalise_email(email: &str) -> String {
    email.trim().to_lowercase()
}

/// Looks an account up by its (normalised) address.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn account_by_email(conn: &mut PgConnection, email: &str) -> Result<Option<Account>> {
    // `suspended_at` is named here because `read_account` reads it: a suspension check that
    // defaulted to "not suspended" because a SELECT forgot the column is the one direction this
    // read must never fail in (D82).
    let row = sqlx::query("SELECT id, email, handle, suspended_at, workspace_id, deactivated_at FROM account WHERE email = $1")
        .bind(normalise_email(email))
        .fetch_optional(&mut *conn)
        .await
        .map_err(upstream)?;
    row.map(|row| read_account(&row)).transpose()
}

/// Creates the account a payment is minting, or finds the one already there (`created` says
/// which). Two concurrent notifications for one address converge on one row — the same
/// `ON CONFLICT` the magic-link path uses, so the two ways an account is born agree.
///
/// Deliberately in this crate: the account table is core identity (D12) and the checkout must
/// not write it by hand.
///
/// # Errors
/// [`EverNowError::Invalid`] for an implausible address; [`EverNowError::Upstream`] on storage failure.
pub async fn find_or_create_account(tx: &mut PgConnection, email: &str) -> Result<(Account, bool)> {
    let email = normalise_email(email);
    if !plausible_email(&email) {
        return Err(EverNowError::invalid(
            "that does not look like an e-mail address",
        ));
    }
    let inserted = sqlx::query(
        "INSERT INTO account (id, email) VALUES ($1, $2)
         ON CONFLICT (email) DO NOTHING RETURNING id",
    )
    .bind(Ulid::new().to_string())
    .bind(&email)
    .fetch_optional(&mut *tx)
    .await
    .map_err(upstream)?;
    let account = account_by_email(tx, &email)
        .await?
        .ok_or_else(|| EverNowError::internal("account vanished between insert and read"))?;
    Ok((account, inserted.is_some()))
}

/// When an account was activated by its first successful purchase (D93), if ever.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn activated_at(
    conn: &mut PgConnection,
    account_id: &str,
) -> Result<Option<OffsetDateTime>> {
    let row = sqlx::query("SELECT activated_at FROM account WHERE id = $1")
        .bind(account_id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(upstream)?;
    Ok(row
        .map(|row| row.try_get::<Option<OffsetDateTime>, _>("activated_at"))
        .transpose()
        .map_err(upstream)?
        .flatten())
}

/// Stamps an account as activated by a successful purchase and records the terms accepted at
/// that checkout. Idempotent: the first stamp stands — when someone became an account is a fact,
/// not a field a later purchase refreshes.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn mark_activated(
    tx: &mut PgConnection,
    account_id: &str,
    tos_version: &str,
    now: OffsetDateTime,
) -> Result<()> {
    sqlx::query(
        "UPDATE account SET
             activated_at = COALESCE(activated_at, $2),
             tos_version = COALESCE(tos_version, $3),
             tos_accepted_at = COALESCE(tos_accepted_at, $2)
         WHERE id = $1",
    )
    .bind(account_id)
    .bind(now)
    .bind(tos_version)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    Ok(())
}

// `pub(crate)` because `staff.rs` builds an `Account` from its own joined row (D82's scope read).
pub(crate) fn read_account(row: &sqlx::postgres::PgRow) -> Result<Account> {
    Ok(Account {
        id: row.try_get("id").map_err(upstream)?,
        email: row.try_get("email").map_err(upstream)?,
        handle: row.try_get("handle").map_err(upstream)?,
        // Every SELECT that feeds this function names the column, so a query that forgot it
        // fails here rather than defaulting to "not suspended" — the direction a mistake in
        // an enforcement read must never take.
        suspended_at: row.try_get("suspended_at").map_err(upstream)?,
        workspace_id: row.try_get("workspace_id").map_err(upstream)?,
        deactivated_at: row.try_get("deactivated_at").map_err(upstream)?,
    })
}

#[cfg(test)]
mod tests {
    use super::{mint_token, plausible_email, token_hash};

    #[test]
    fn tokens_are_long_random_and_hashed_differently() {
        let a = mint_token();
        let b = mint_token();
        assert_eq!(a.len(), 64, "256 bits, hex-encoded");
        assert_ne!(a, b, "two mints must never collide");
        assert_ne!(token_hash(&a), a, "the stored form is never the raw form");
        assert_eq!(token_hash(&a), token_hash(&a), "hashing is stable");
    }

    #[test]
    fn email_plausibility_refuses_garbage_without_playing_rfc_parser() {
        assert!(plausible_email("owner@ever.co"));
        assert!(plausible_email("a.b+tag@sub.example.co"));
        assert!(!plausible_email("no-at-sign"));
        assert!(!plausible_email("@nothing-local.com"));
        assert!(!plausible_email("spaces in@example.com"));
        assert!(!plausible_email("dot@.leading"));
        assert!(!plausible_email("trail@dot."));
    }
}

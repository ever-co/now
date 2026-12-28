// SPDX-License-Identifier: Apache-2.0
//! Rank claims and the paid boards (spec 006, ruling D34's engine).
//!
//! A seller pays to appear on a tag's daily board; the board sorts by what was paid and says so.
//! The honest line: **rank is what you pay — nothing else.** A claim is a
//! purchase, final at once — Capture + Settle in one application — and additive within a day:
//! climbing is paying more.
//!
//! Like the auction plugin, this one decides and records; only the host moves money.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

use ever_now_core::{
    EverNowError, Money, MoneyCommand, PendingEvent, ReplayConflict, RequestFingerprint, Result,
    check_replay, key_label,
};
use ever_now_plugin_api::{
    Capability, Effects, Migration, MigrationSet, Plugin, PluginContext, PluginManifest,
    PluginResult, Registrar, Registration,
};
use serde_json::json;
use sqlx::{PgConnection, Row};
use time::{Date, OffsetDateTime};

/// This plugin's compile-time identity.
pub static MANIFEST: PluginManifest = PluginManifest {
    id: ever_now_plugin_api::PluginId::new("ranks"),
    name: "Ranks",
    version: "0.1.0",
    description: "Rank claims and the daily paid boards (spec 006).",
    capabilities: &[
        Capability::DbOwnSchema,
        Capability::MoneyPropose,
        Capability::PublicPage,
    ],
};

/// The migration set this plugin owns (D70).
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 20_260_830_190_000,
        name: "ranks_schema",
        sql: include_str!("../migrations/20260830190000_ranks_schema.sql"),
    },
    Migration {
        version: 20_260_830_210_000,
        name: "ranks_read_paths",
        sql: include_str!("../migrations/20260830210000_ranks_read_paths.sql"),
    },
    Migration {
        version: 20_260_831_070_000,
        name: "claim_key_fingerprint",
        sql: include_str!("../migrations/20260831070000_claim_key_fingerprint.sql"),
    },
    Migration {
        version: 20_260_831_080_000,
        name: "claim_key_fingerprint_comment",
        sql: include_str!("../migrations/20260831080000_claim_key_fingerprint_comment.sql"),
    },
    Migration {
        version: 20_260_831_120_000,
        name: "claim_recent",
        sql: include_str!("../migrations/20260831120000_claim_recent.sql"),
    },
    Migration {
        version: 20_260_904_150_000,
        name: "tenure_schema",
        sql: include_str!("../migrations/20260904150000_tenure_schema.sql"),
    },
    Migration {
        version: 20_260_904_150_100,
        name: "tenure_backfill",
        sql: include_str!("../migrations/20260904150100_tenure_backfill.sql"),
    },
    // The tag-name registry `GET /v1/search` matches tags against, kept by a claim trigger.
    Migration {
        version: 20_261_021_120_000,
        name: "tag_name",
        sql: include_str!("../migrations/20261021120000_tag_name.sql"),
    },
    // The third board (spec 032, D118): both `market` CHECKs widened to `team`, under names.
    Migration {
        version: 20_261_030_120_000,
        name: "team_board",
        sql: include_str!("../migrations/20261030120000_team_board.sql"),
    },
];

/// The board segments a claim may name, in the order every surface lists them (D54, amended by
/// D118 from two to three): people, software, and teams of both selling as one.
///
/// The one spelling of the vocabulary the `market` CHECKs on `p_ranks.claim` and `p_ranks.tenure`
/// admit. [`place_claim`] and `ever_now_checkout::quote_claim` refuse anything else in the same
/// words, the API's claim lane refuses it before the screen, and the earned pool splits by it.
/// Which of the three a given seller may buy is the API's rule (the seller's kind), never this
/// plugin's: the plugin knows boards, not species.
pub const MARKETS: [&str; 3] = ["human", "agent", "team"];

/// Whether `market` is one of the [`MARKETS`].
#[must_use]
pub fn is_market(market: &str) -> bool {
    MARKETS.contains(&market)
}

/// The backfill that fills [`p_ranks.tenure`](MIGRATIONS) from claim rows written before it
/// existed — the exact bytes the migration ran, exposed so a test can prove them against rows it
/// writes in an old pod's shape, and so an operator can close a rolling-deploy gap by hand.
///
/// Idempotent: a tenure row that already exists is never overwritten (`ON CONFLICT DO NOTHING`).
pub const TENURE_BACKFILL_SQL: &str =
    include_str!("../migrations/20260904150100_tenure_backfill.sql");

/// The revenue purpose rank claims settle under: `revenue:ever_now:ranks`. Rank money is Ever Now's, and
/// D115 books it as a platform charge with no fee, beside activation's `revenue:ever_now:activation`.
/// Before D115 it settled as a sale to the account `seller:platform:ranks`, which still holds
/// those entries.
pub const RANKS_REVENUE_PURPOSE: &str = "ranks";

/// The rank lane's parameters. Configuration in shape (spec 006): the entry price is D11
/// revalued by D55 — deliberately the same $5 as the minimum sale, so the product has one
/// number. There is no fee: D115 (amending D103) rules that a $5 rank costs $5.
#[derive(Debug, Clone)]
pub struct RankPolicy {
    /// The minimum a seller's FIRST claim of the day must reach.
    pub entry_minor: i64,
    /// The minimum a CLIMB on a claim the seller already holds must reach (D90, as
    /// amended).
    ///
    /// 🔑 **This stays a separate field from [`RankPolicy::entry_minor`] even though both default
    /// to 500** — either may later move without the other (the top-up could drop from 5 to 1), so
    /// they keep separate names. Collapsing the two branches into one "every claim ≥ $5" rule would delete a
    /// live policy distinction that is only temporarily set to the same value.
    ///
    /// The two-branch check in [`place_claim`] — and its mirror in `ever_now_checkout::quote_claim`,
    /// which must refuse the same amounts in the same words — reads each minimum from its own
    /// field, and the test that sets the two APART is what keeps that true while they are equal.
    pub top_up_minor: i64,
}

impl RankPolicy {
    /// Launch defaults: $5 entry (D55), $5 top-up/climb (D90 as amended), no fee (D115).
    ///
    /// The two minima are equal today and are still two numbers: D90 §3 — *"it is $5,
    /// everywhere"* — is a statement about this moment's values, not about the shape.
    #[must_use]
    pub fn defaults() -> Self {
        Self {
            entry_minor: 500,
            top_up_minor: 500,
        }
    }
}

/// A rank claim, as submitted.
#[derive(Debug, Clone)]
pub struct ClaimRequest {
    /// Who is buying rank — the HANDLE the board row is bought for.
    pub seller: String,
    /// **Whose money moves**: the ledger identity of the account paying for this claim, which is
    /// NOT [`ClaimRequest::seller`].
    ///
    /// # Why these are two fields
    ///
    /// `seller` is a handle. It names the board row this claim buys, it is rendered publicly on
    /// the tag board, and it rides the claim event. `payer` is an `AccountId` ULID. It names the
    /// `payable:{payer}` account that the capture and the settle post against, and the worker's
    /// rail dispatcher PARKS any rail-bound movement whose payer does not parse as one —
    /// permanently and deliberately, because inventing an account to carry real money is worse
    /// than refusing.
    ///
    /// Were both the handle, every authenticated rank claim would compose a
    /// capture payable to a *name*. The claim row was written, the board displayed the position
    /// as paid, the public counters counted it — and the worker parked the movement while the
    /// compensation reversed every posting, netting that claim's ledger to zero. The revenue lane
    /// reported success and moved no money, on every deployment. The auction lane never had this
    /// defect: its bidder is pinned to the session's account id, which is why bids settle.
    ///
    /// On the guest lane (no credential required, the known-bad demo posture) there is no account
    /// at all, so callers put the body-supplied name here and the rail refuses it exactly as it
    /// refuses a guest bid. That refusal is the honest one and it is deliberately unchanged.
    pub payer: String,
    /// The atomic tag (D7).
    pub tag: String,
    /// The locale scope, or empty for the unscoped board (D19 Phase 3.1).
    pub locale: String,
    /// `human`, `agent` or `team` — which board segment (D54, D118; [`MARKETS`]).
    pub market: String,
    /// The claim amount (fees on top, D32).
    pub amount: Money,
    /// The caller's idempotency key.
    pub idempotency_key: String,
    /// The rail's identifier of a payment the seller's OWN checkout already captured. The capture
    /// effect carries it so the worker adopts that payment instead of charging a saved
    /// instrument. `None` is the direct lane.
    pub rail_ref: Option<String>,
}

/// A money reference derived from a key the CALLER chose, kept in its own namespace.
///
/// The same rule the auction holds, for the same reason: the host qualifies references by plugin,
/// which separates plugins from each other, but nothing separates a caller's free-text key from a
/// key this plugin mints itself. Everything caller-supplied lives under `claim:`. This plugin
/// mints no system money keys today — the prefix is here so that the first one cannot collide
/// with a string somebody typed, which is precisely how the auction's hole opened.
fn caller_key(idempotency_key: &str, purpose: &str) -> String {
    format!("claim:{idempotency_key}:{purpose}")
}

/// The version of the field set a claim's fingerprint covers.
///
/// Bump it ONLY together with a migration that decides what happens to keys fingerprinted under
/// the old set — every one of them stops replaying the moment this number moves. Versioning is
/// what makes that a deliberate, diagnosable change instead of a silent wave of "you sent
/// something different" (`ever_now_core::idempotency`).
const CLAIM_FINGERPRINT_VERSION: u16 = 1;

/// The canonical fingerprint of a rank claim: the board position, the day, and what it cost.
///
/// **The day IS covered**, and the argument for leaving it out is the trap. Excluding it buys one
/// thing — a retry that crosses UTC midnight still replays — at the price of something far worse:
/// `day` is part of `p_ranks.claim`'s primary key, so tomorrow's claim on the same board at the
/// same price is a DIFFERENT PURCHASE. A client keying off `(seller, tag)`, which is the natural
/// scheme for a standing daily buy, would spend that key once and then be told `claimed` every
/// following day while buying nothing, forever. That is the exact defect this comparison exists
/// to close, reintroduced one field deeper.
///
/// The trade is deliberate and it is not symmetric: a refused midnight retry is a seconds-wide
/// window the caller can resolve with a fresh key and an honest error, while a silent daily no-op
/// is permanent and looks like success.
fn claim_fingerprint(request: &ClaimRequest, day: Date) -> String {
    RequestFingerprint::new("ranks.claim", CLAIM_FINGERPRINT_VERSION)
        .field(&request.seller)
        .field(&request.tag)
        .field(&request.locale)
        .field(&request.market)
        .field(&day.to_string())
        .amount(request.amount)
        .finish()
}

/// The advisory-lock key for one board-day: everything that identifies the row the claim lands on,
/// and nothing about the claim itself.
///
/// Deliberately NOT the request fingerprint — that covers the amount, so two claims of different
/// sizes on the same board would take different locks and race exactly as before.
fn board_day_lock_key(request: &ClaimRequest, day: Date) -> String {
    RequestFingerprint::new("ranks.board-day", CLAIM_FINGERPRINT_VERSION)
        .field(&request.seller)
        .field(&request.tag)
        .field(&request.locale)
        .field(&request.market)
        .field(&day.to_string())
        .finish()
}

/// The event type published when a board position changes.
pub const RANK_CLAIMED: &str = "rank.claimed";
/// The `schema_version` [`RANK_CLAIMED`] carries (spec 033 FR-002). Off the public allowlist: the
/// board pages read what they read, and the version is for an endpoint that stores the payload.
pub const CLAIMED_SCHEMA_VERSION: u32 = 1;

/// What placing a claim produced.
#[derive(Debug, Clone)]
pub struct Claimed {
    /// Effects for the host, empty on a rejection or a replay.
    pub effects: Effects,
    /// The response, verbatim-stable under replay.
    pub response: serde_json::Value,
}

/// The UTC day a moment classifies into (D74 §2.16).
#[must_use]
pub fn day_of(now: OffsetDateTime) -> Date {
    now.date()
}

/// Places (or tops up) a rank claim for today's board.
///
/// Serialised per idempotency key by the key claim itself ([`take_key`]); the money is a purchase,
/// final at once. A first claim below the entry price is rejected and nothing moves.
///
/// **The per-board serialisation is weaker than it looks, and only for the day's FIRST claim.**
/// The `SELECT … FOR UPDATE` below locks the standing row — and a row that does not exist yet
/// cannot be locked. So two claims on a fresh board under DIFFERENT keys both read `standing = 0`.
/// The database still sums them correctly (the upsert adds), but each caller stores and publishes
/// `total_today_minor` as its own amount, so the public ranking number in the stored response and
/// on the `rank.claimed` event can under-report what the board actually holds. Later claims of the
/// day are genuinely serialised, because by then there is a row to lock. **Closed** by taking an
/// advisory lock on the board-day before the read — a lock that exists whether or not the row
/// does, which is the property `FOR UPDATE` cannot offer.
///
/// # Errors
/// [`EverNowError::Invalid`] for a malformed market or a key already spent on a different claim;
/// [`EverNowError::Money`] on arithmetic overflow; [`EverNowError::Upstream`] on storage failure.
pub async fn place_claim(
    conn: &mut PgConnection,
    request: &ClaimRequest,
    now: OffsetDateTime,
    policy: &RankPolicy,
) -> Result<Claimed> {
    if !is_market(&request.market) {
        return Err(EverNowError::invalid(
            "market must be `human`, `agent` or `team`",
        ));
    }
    // A claim with no payer composes a capture with no payer, and a capture with no payer is a
    // movement the rail parks for ever while the board displays the position as bought. Refused
    // here, loudly, rather than written: this is the one field on the request whose absence is
    // invisible everywhere the claim is later read.
    if request.payer.is_empty() {
        return Err(EverNowError::invalid(
            "a claim must name the account that pays for it. Rank is bought for a handle and \
             paid for by an account, and a capture cannot be composed from a name",
        ));
    }

    let day = day_of(now);
    let fingerprint = claim_fingerprint(request, day);
    if let Some(response) = replay_of(conn, request, &fingerprint).await? {
        return Ok(Claimed {
            effects: Effects::none(),
            response,
        });
    }

    // Serialise this board-day BEFORE reading it, with a lock that does not need the row to exist.
    //
    // The row lock below cannot do it alone: `FOR UPDATE` locks rows, and the day's FIRST claim
    // has no row to lock. Two callers on a fresh board therefore both read `standing = 0`, and
    // although the upsert sums correctly, each one stores and publishes `total_today_minor` as its
    // own amount — so the public ranking number under-reports what the board holds, in the stored
    // response and on every `rank.claimed` event. That is a wrong number on a paid, public board.
    //
    // An advisory lock keyed on the board-day covers the gap: it is held for the transaction, it
    // exists whether or not the row does, and it is the same mechanism the ledger uses to serialise
    // its tail. The key is length-framed so `("a:b", "c")` and `("a", "b:c")` cannot collide into
    // one lock — the same reason the request fingerprint frames its fields.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
        .bind(board_day_lock_key(request, day))
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;

    // Lock today's row (if any) so concurrent top-ups serialise per board position. It changes no
    // data, which is what lets a caller that goes on to LOSE the key race below be turned away
    // having written nothing at all.
    let standing: i64 = sqlx::query(
        "SELECT amount_minor FROM p_ranks.claim
         WHERE seller = $1 AND tag = $2 AND locale = $3 AND market = $4 AND day = $5
         FOR UPDATE",
    )
    .bind(&request.seller)
    .bind(&request.tag)
    .bind(&request.locale)
    .bind(&request.market)
    .bind(day)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?
    .map(|row| row.try_get("amount_minor"))
    .transpose()
    .map_err(upstream)?
    .unwrap_or(0);

    if request.amount.minor() <= 0 {
        return Ok(rejected("a claim must be positive"));
    }
    // Two minima, two guards, and each reads its OWN field (D90 §2).
    //
    // The entry price binds the FIRST claim of the day (spec 006): the board's low entry is a real
    // number. Every later claim is a CLIMB on a standing position, and D90 (as amended) gives the
    // climb its own floor — because a 1¢ nudge invites the low-value churn on cheap boards that
    // D90 rules out, and because D72 §2.6's rounded-up 5% buyer fee on 1¢ is another 1¢, a 100%
    // surcharge. Both numbers are 500 today; they are still two numbers, and the day one of them
    // moves is the day this shape earns its keep.
    //
    // Each refusal states its number — a refusal that makes the caller guess the minimum is not a
    // rule, it is an error message (D90.4) — and it states it in the SAME words as
    // `ever_now_checkout::quote_claim`, which gates the card lane on this identical pair. Two
    // sentences for one rule is how a buyer learns the quote and the charge disagree.
    if standing == 0 && request.amount.minor() < policy.entry_minor {
        return Ok(rejected(format!(
            "the entry price for a daily board is {} minor units",
            policy.entry_minor
        )));
    }
    if standing > 0 && request.amount.minor() < policy.top_up_minor {
        return Ok(rejected(format!(
            "the minimum top-up on a standing claim is {} minor units",
            policy.top_up_minor
        )));
    }

    // D115 (amending D103): a rank claim carries no fee. The money goes to Ever Now either way, so a
    // fee on top would only be Ever Now charging itself a percentage of its own revenue. The charge
    // is the amount entered.
    let charged = request.amount;
    let capture_key = caller_key(&request.idempotency_key, "capture");
    let total = standing + request.amount.minor();

    let response = json!({
        "outcome": "claimed",
        "tag": request.tag,
        "locale": request.locale,
        "market": request.market,
        "day": day.to_string(),
        "amount_minor": request.amount.minor(),
        "total_today_minor": total,
        // amount, buyer_fee, total_charge — all three, so no surface has to subtract two of them
        // to learn the third. The fee is zero under D115 and stays on the wire as a zero, so a
        // client written against D103's shape reads a true figure rather than a missing one.
        "buyer_fee_minor": 0,
        "charged_minor": charged.minor(),
        "currency": request.amount.currency().code(),
    });

    // THE KEY IS TAKEN BEFORE THE BOARD MOVES, and that ordering is the guard. Everything above is
    // a read; everything below is a write. A caller that loses the key therefore has nothing to
    // undo, and cannot be handed a stored response while its own board row is still pending in
    // the same transaction — which is what would double the day's total.
    match take_key(conn, request, &fingerprint, &response).await? {
        KeyTaken::Replay(stored) => {
            return Ok(Claimed {
                effects: Effects::none(),
                response: stored,
            });
        }
        KeyTaken::Ours => {}
    }

    // The two writes, in the order their meanings depend on: the day row, then the history of the
    // board it is on. Both take the same `now` (see `record_claim`).
    record_claim(conn, request, day, now).await?;
    record_tenure(conn, request, now).await?;

    let effects = claim_effects(
        request,
        charged,
        &capture_key,
        total,
        day,
        now,
        standing == 0,
    );

    Ok(Claimed { effects, response })
}

/// Writes the day row: one row per (seller, board, day), topped up in place.
///
/// # One moment for the whole claim
///
/// `now` is the instant that decided `day`, and it goes into `updated_at` here and into both
/// tenure columns next door, so "the day this bought", "when the standing last moved" and "when
/// this seller last claimed" can never be three clocks that disagree by the width of a
/// transaction: `updated_at` is not the database's own `now()`, so a claim's timestamp and its
/// day come from the same reading.
///
/// Separate from [`place_claim`] rather than inlined: with the tenure write beside it the function
/// would pass the length the lint allows, and "the two writes, in order" is the seam the prose
/// already names.
async fn record_claim(
    conn: &mut PgConnection,
    request: &ClaimRequest,
    day: time::Date,
    now: OffsetDateTime,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO p_ranks.claim
             (seller, tag, locale, market, day, amount_minor, currency, updated_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         ON CONFLICT (seller, tag, locale, market, day)
         DO UPDATE SET amount_minor = p_ranks.claim.amount_minor + EXCLUDED.amount_minor,
                       updated_at = EXCLUDED.updated_at",
    )
    .bind(&request.seller)
    .bind(&request.tag)
    .bind(&request.locale)
    .bind(&request.market)
    .bind(day)
    .bind(request.amount.minor())
    .bind(request.amount.currency().code())
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// Records WHEN this seller was ranked on this board in the claim's own
/// transaction, after the claim row it describes.
///
/// # What is written, and why the first appearance is a query rather than `now`
///
/// `last_claimed_at` is simply `now`. `ranked_since` on a FRESH tenure row is the earliest
/// `updated_at` among this seller's claim rows on this board — a query, not `now`, because the
/// rows and the tenure table can disagree about which came first: a claim row written by a pod
/// that predates the table (a rolling deploy runs old and new code side by side, and the
/// `claim_key_fingerprint` migration explains why that is the deployment shape here) has no
/// tenure row, and stamping `now` on the next claim would date that seller's history from today.
/// The read is the primary key's own prefix `(seller, tag, locale, market)` — this seller's days
/// on this board and nothing else — so it is bounded by their own history, and it includes the
/// row this transaction just wrote, which is why it can never come back `NULL`.
///
/// # Why LEAST and GREATEST, not assignment
///
/// The API runs on several pods with several clocks. Assigning `EXCLUDED.last_claimed_at` from a
/// pod running 300 ms behind the one that wrote the row would move the latest claim BACKWARDS
/// and, worse, could put it before `ranked_since` and trip the table's CHECK — a rank claim
/// refused by clock skew, on the money path. Taking the extremes makes both columns monotone in
/// the direction each one means: a first appearance only ever gets earlier, a latest claim only
/// ever gets later, and the constraint holds by construction.
async fn record_tenure(
    conn: &mut PgConnection,
    request: &ClaimRequest,
    now: OffsetDateTime,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO p_ranks.tenure (seller, tag, locale, market, ranked_since, last_claimed_at)
         VALUES ($1, $2, $3, $4,
                 (SELECT LEAST(MIN(updated_at), $5) FROM p_ranks.claim
                   WHERE seller = $1 AND tag = $2 AND locale = $3 AND market = $4),
                 $5)
         ON CONFLICT (seller, tag, locale, market)
         DO UPDATE SET ranked_since    = LEAST(p_ranks.tenure.ranked_since, EXCLUDED.ranked_since),
                       last_claimed_at = GREATEST(p_ranks.tenure.last_claimed_at,
                                                  EXCLUDED.last_claimed_at)",
    )
    .bind(&request.seller)
    .bind(&request.tag)
    .bind(&request.locale)
    .bind(&request.market)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// Whether this caller holds the claim's idempotency key, or lost the race for it.
#[derive(Debug)]
enum KeyTaken {
    /// The key is this caller's; the board row it decided on may now be written.
    Ours,
    /// Another transaction committed the identical claim under this key first, and its stored
    /// answer is the answer this caller is owed.
    Replay(serde_json::Value),
}

/// Takes the key for `response`, or resolves the race that already took it.
///
/// **This is the write-path half of the replay guard, and it is the half that is correct rather
/// than lucky.** [`replay_of`] runs first because it is cheap and answers the ordinary retry, but
/// nothing serialises between its `SELECT` and this `INSERT`: two callers on separate connections
/// both saw a free key. The insert is where they finally meet, so the decision belongs here.
///
/// `ON CONFLICT DO NOTHING` is what makes that meeting survivable. Postgres waits on the
/// conflicting transaction rather than failing, so by the time this returns "not inserted" the
/// winner has COMMITTED and its row is visible to the next statement — which is why the re-read
/// below cannot come back empty, and why nothing here can surface a duplicate-key error to a
/// caller. Otherwise the loser would be answered by `claim_key_pkey`, and
/// `crates/api/src/claims.rs` would put that constraint name in a `409` body.
///
/// **This rests on READ COMMITTED, which is Postgres's default and is not pinned anywhere.**
/// `ON CONFLICT DO NOTHING` waits on the conflicting transaction, so "not inserted" means the
/// winner has committed; the follow-up `SELECT` is a separate statement and therefore takes a
/// fresh snapshot that can see it. Under REPEATABLE READ or SERIALIZABLE the insert may skip a row
/// its snapshot cannot see and the re-read reuses that same snapshot, so the row would come back
/// missing and this returns the internal error below — a worse answer than the constraint leak it
/// replaced. Nothing in `crates/db` or `crates/api` sets an isolation level today; if one is ever
/// set, this function is what has to change with it.
///
/// # Errors
/// [`EverNowError::Invalid`] when the key is spent on a different claim; [`EverNowError::Internal`] if
/// the winning row vanished (nothing deletes from this table, so under READ COMMITTED it cannot);
/// [`EverNowError::Upstream`] on storage failure.
async fn take_key(
    conn: &mut PgConnection,
    request: &ClaimRequest,
    fingerprint: &str,
    response: &serde_json::Value,
) -> Result<KeyTaken> {
    // The conflict target is named rather than left bare: a violation of any OTHER constraint on
    // this table must still be an error, not silently swallowed as "somebody else got here first".
    let taken = sqlx::query(
        "INSERT INTO p_ranks.claim_key (idempotency_key, seller, request_fingerprint, response)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (idempotency_key) DO NOTHING
         RETURNING idempotency_key",
    )
    .bind(&request.idempotency_key)
    .bind(&request.seller)
    .bind(fingerprint)
    .bind(response)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    if taken.is_some() {
        return Ok(KeyTaken::Ours);
    }

    let Some(spent) = spent_key(conn, &request.idempotency_key).await? else {
        return Err(EverNowError::internal(
            "the claim key was taken by another transaction and is already gone — nothing deletes \
             from p_ranks.claim_key, so this means the table's contract has changed",
        ));
    };
    check_replay(&spent.request_fingerprint, fingerprint)
        .map_err(|conflict| conflicting_key(&request.idempotency_key, &conflict))?;
    Ok(KeyTaken::Replay(spent.response))
}

/// Answers a key that has already been spent, or refuses it — the READ path.
///
/// `Ok(Some(response))` is a genuine replay — the same claim, so the original answer goes back
/// verbatim and nothing moves (the bids' FR-4 discipline). `Ok(None)` means the key **looked**
/// free, which is all a read can ever say: a caller that gets `None` here may still lose the key
/// to a concurrent transaction, and [`take_key`] is where that is settled. This check stays
/// because it is the cheap common case and it refuses a conflicting retry before any work is done.
///
/// The comparison is against a fingerprint read out of the same row as the response ([`SpentKey`]):
/// obtaining the stored answer without the means to check that it is this caller's is exactly the
/// defect this closes. A seller who reused a key to pay more and climb was told "claimed", handed
/// the earlier amount back, and did not move — on a board whose one promise is that rank is what
/// you pay.
///
/// The ledger's money fingerprint stays as the complementary movement check it is,
/// and cannot stand in for this: the refusal here happens before any effect exists, so the host
/// applies nothing and the ledger is never reached.
///
/// # Errors
/// [`EverNowError::Invalid`] when the key is spent on a different claim; [`EverNowError::Upstream`] on
/// storage failure.
async fn replay_of(
    conn: &mut PgConnection,
    request: &ClaimRequest,
    fingerprint: &str,
) -> Result<Option<serde_json::Value>> {
    let Some(spent) = spent_key(conn, &request.idempotency_key).await? else {
        return Ok(None);
    };
    // Refused inside the caller's transaction, so a conflicting claim leaves the board row, the
    // key and the ledger exactly as it found them.
    check_replay(&spent.request_fingerprint, fingerprint)
        .map_err(|conflict| conflicting_key(&request.idempotency_key, &conflict))?;
    Ok(Some(spent.response))
}

/// A spent claim key: the answer it holds, and the fingerprint of the claim that earned it.
#[derive(Debug, Clone)]
struct SpentKey {
    /// The response the original claim returned, handed back verbatim on a genuine replay.
    response: serde_json::Value,
    /// The canonical fingerprint of that claim. Never `NULL`: the column is `NOT NULL`, and keys
    /// claimed before it existed carry `ever_now_core::idempotency::UNFINGERPRINTED`.
    request_fingerprint: String,
}

/// Reads a spent key. The two columns are selected **together**, never separately: obtaining the
/// stored answer without the means to check that it is this caller's is exactly the defect the
/// fingerprint closes.
async fn spent_key(conn: &mut PgConnection, key: &str) -> Result<Option<SpentKey>> {
    let existing = sqlx::query(
        "SELECT response, request_fingerprint FROM p_ranks.claim_key WHERE idempotency_key = $1",
    )
    .bind(key)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    let Some(row) = existing else {
        return Ok(None);
    };
    Ok(Some(SpentKey {
        response: row.try_get("response").map_err(upstream)?,
        request_fingerprint: row.try_get("request_fingerprint").map_err(upstream)?,
    }))
}

/// The refusal for a key already spent on a different claim — raised from both the read path and
/// the write path, so a caller cannot tell which one caught them and does not need to.
///
/// **The key is identified by a hash, never echoed.** It is caller-chosen opaque data, and this
/// string is returned to clients by `crates/api/src/claims.rs` and written to every log sink
/// behind it; the caller already knows what they sent, so reflecting it buys nothing and costs a
/// disclosure (`ever_now_core::key_label`).
fn conflicting_key(idempotency_key: &str, conflict: &ReplayConflict) -> EverNowError {
    EverNowError::invalid(format!(
        "idempotency key `{}` was already spent on a different claim: {conflict}. Refusing to \
         answer this claim with that one's response: no board position was bought and no money \
         moved for this request. A different claim needs a different key.",
        key_label(idempotency_key)
    ))
}

/// A claim's effects: a purchase, final at once — capture and settle in one application. The
/// whole amount is Ever Now's revenue (spec 006's flagged engineering default), booked to
/// `revenue:ever_now:ranks` as a platform charge with no fee (D115), the way activation is (D93).
fn claim_effects(
    request: &ClaimRequest,
    charged: Money,
    capture_key: &str,
    total: i64,
    day: time::Date,
    at: OffsetDateTime,
    first_claim: bool,
) -> Effects {
    // The payload carries the DELTA (`amount_minor`) beside the standing (`total_today_minor`),
    // and says whether this claim opened a new board row. Both exist for the home page's counter
    // strip, and both are facts this transaction already holds:
    //
    //  - a live "paid for rank today" total can only be maintained by ADDING what was just paid;
    //    the standing is the seller's running sum and adding it would count their whole day again
    //    on every top-up;
    //  - a live "rank claims today" count must move only when a claim opens a row, because a
    //    top-up updates one (the schema's primary key) and does not add to that count.
    //
    // Deriving either from the standing alone is impossible, and a counter that cannot be right
    // must not be shown moving — so the publisher sends what the reader needs rather than the
    // reader guessing (D64's "no route ships a frozen counter", without inventing a number).
    //
    // `at` is the same instant the claim row and the tenure row were stamped with, so a board row
    // patched live can say "claimed just now" with the SERVER's reading of when — the only party
    // that stamped anything — rather than the browser's clock, which is the one clock in this
    // exchange nobody verified.
    let payload = json!({
        "schema_version": CLAIMED_SCHEMA_VERSION,
        "seller": request.seller,
        "tag": request.tag,
        "locale": request.locale,
        "market": request.market,
        "day": day.to_string(),
        "amount_minor": request.amount.minor(),
        "total_today_minor": total,
        "first_claim": first_claim,
        "at": rfc3339(at),
    });
    // 🛑 `payer`, never `seller`. The money side of a claim is an ACCOUNT and the board side is a
    // HANDLE; composing the capture from the handle is what parked every authenticated claim's
    // movement and reversed its postings while the board went on displaying the position as
    // bought. The payload above keeps the handle, because that is the fact the board publishes.
    Effects::none()
        .money(MoneyCommand::Capture {
            hold_id: None,
            payer: request.payer.clone(),
            amount: charged,
            idempotency_key: capture_key.to_owned(),
            rail_ref: request.rail_ref.clone(),
        })
        .money(MoneyCommand::SettlePlatform {
            capture_id: capture_key.to_owned(),
            payer: request.payer.clone(),
            amount: charged,
            purpose: RANKS_REVENUE_PURPOSE.to_owned(),
            idempotency_key: caller_key(&request.idempotency_key, "settle"),
        })
        .event(PendingEvent::new(
            format!(
                "board/{}/{}/{}",
                request.tag, request.locale, request.market
            ),
            RANK_CLAIMED,
            payload.clone(),
        ))
        // The same fact, on the GLOBAL board's topic: the home page ranks sellers across all
        // tags (D48's default view), and a page can only be live for topics somebody publishes.
        // One event per audience rather than one topic the world over-subscribes: a tag page
        // must not wake for every claim on every other tag.
        .event(PendingEvent::new(
            format!("boards/{}/{}", request.locale, request.market),
            RANK_CLAIMED,
            payload.clone(),
        ))
        // And a third audience, which the two above cannot reach: THE SELLER WHO JUST PAID.
        //
        // Both board topics belong to nobody — they are places, not people — and the outbound
        // webhook fan-out only addresses an endpoint events on topics its own account owns
        // (`ever_now_plugin_webhooks::store::owned_topics`). So before this line the one party who
        // spent money on a claim was the only one who could not be told about it by machine: the
        // boards lit up for every watcher, and the seller's own integration heard nothing.
        //
        // Same payload, same rule as the comment above — one event per audience. A seller's topic
        // must not wake for other people's claims, and it does not: this fires only on theirs.
        .event(PendingEvent::new(
            format!("seller/{}", request.seller),
            RANK_CLAIMED,
            payload,
        ))
}

/// The money keys a refused prepaid claim was booked under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrepaidRefusal {
    /// The capture's idempotency key.
    pub capture_key: String,
    /// The refund's idempotency key.
    pub refund_key: String,
}

/// The books for a payment the rail already CAPTURED that could not become a claim — the handle
/// was taken between quote and confirm, the checkout had already closed, a second payment landed
/// on one checkout. Adopt the capture, then return all of it. The same shape as the auction's,
/// under this plugin's own namespace.
#[must_use]
pub fn refuse_prepaid(
    payer: &str,
    charged: Money,
    idempotency_key: &str,
    discriminator: &str,
    rail_ref: &str,
) -> (Effects, PrepaidRefusal) {
    let stem = format!("{idempotency_key}:{discriminator}");
    let capture_key = caller_key(&stem, "prepaid-capture");
    let refund_key = caller_key(&stem, "refuse-refund");
    let effects = Effects::none()
        .money(MoneyCommand::Capture {
            hold_id: None,
            payer: payer.to_owned(),
            amount: charged,
            idempotency_key: capture_key.clone(),
            rail_ref: Some(rail_ref.to_owned()),
        })
        .money(MoneyCommand::Refund {
            capture_id: capture_key.clone(),
            payer: payer.to_owned(),
            amount: charged,
            idempotency_key: refund_key.clone(),
        });
    (
        effects,
        PrepaidRefusal {
            capture_key,
            refund_key,
        },
    )
}

/// The standing amount a seller holds on a board today, in minor units — `0` for no claim.
/// What a quote reads to know which minimum binds (entry, or top-up).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn standing_today(
    conn: &mut PgConnection,
    request: &ClaimRequest,
    day: Date,
) -> Result<i64> {
    let standing: Option<i64> = sqlx::query_scalar(
        "SELECT amount_minor FROM p_ranks.claim
         WHERE seller = $1 AND tag = $2 AND locale = $3 AND market = $4 AND day = $5",
    )
    .bind(&request.seller)
    .bind(&request.tag)
    .bind(&request.locale)
    .bind(&request.market)
    .bind(day)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(standing.unwrap_or(0))
}

/// One row of a daily board.
#[derive(Debug, Clone, serde::Serialize)]
pub struct BoardRow {
    /// Position, 1-based.
    pub rank: i64,
    /// The seller.
    pub seller: String,
    /// What they paid today, minor units — the ordering, and disclosed as such (D48).
    pub paid_minor: i64,
    /// ISO-4217.
    pub currency: String,
    /// RFC3339: when this seller FIRST appeared on the board this row is on — first appearance,
    /// not an unbroken run (see the `tenure_schema` migration). On a cross-tag board it is the
    /// earliest of the seller's boards in that segment.
    ///
    /// `None` only for a claim row with no tenure row behind it — one written by a pod that
    /// predates the table and never re-claimed. A reader renders nothing for it rather than a
    /// stand-in date; `TENURE_BACKFILL_SQL` closes the gap.
    pub ranked_since: Option<String>,
    /// RFC3339: when the standing this row shows last moved — the seller's latest claim onto this
    /// board within the row's day scope. On a frozen day it is the last claim OF THAT DAY; on the
    /// all-time board, their latest claim ever.
    pub last_claimed_at: String,
}

/// Today's board for one (tag, locale, market): claims, highest paid first.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn board(
    conn: &mut PgConnection,
    tag: &str,
    locale: &str,
    market: &str,
    day: Date,
    limit: i64,
) -> Result<Vec<BoardRow>> {
    // LEFT JOIN, so a claim row written before the tenure table existed still ranks — the board
    // is the money fact, and a missing history must not delist a seller who paid.
    let rows = sqlx::query(
        "SELECT c.seller, c.amount_minor, c.currency,
                c.updated_at AS last_claimed_at, t.ranked_since
         FROM p_ranks.claim c
         LEFT JOIN p_ranks.tenure t
           ON t.seller = c.seller AND t.tag = c.tag AND t.locale = c.locale
          AND t.market = c.market
         WHERE c.tag = $1 AND c.locale = $2 AND c.market = $3 AND c.day = $4
         ORDER BY c.amount_minor DESC, c.updated_at ASC
         LIMIT $5",
    )
    .bind(tag)
    .bind(locale)
    .bind(market)
    .bind(day)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    number_rows(&rows)
}

/// The global daily board: sellers ranked by everything they paid across ALL tags that day.
///
/// This is the home page (`/` and `/today`; daily is the default view, D48). Additive
/// like the per-tag board — a seller claiming on three tags ranks by the sum, which is exactly
/// the "paid to appear" number the disclosure names.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn global_board(
    conn: &mut PgConnection,
    locale: &str,
    market: &str,
    day: Date,
    limit: i64,
) -> Result<Vec<BoardRow>> {
    // The two moments aggregate the way their meanings do: a seller's first appearance in this
    // segment is the EARLIEST of their boards' first appearances, and the standing's last move is
    // the LATEST claim among the rows being summed — this day's rows, so a frozen day reports the
    // last claim of that day and not one placed since.
    //
    // Ranked first, dated second: the day's claims are summed and cut to `limit` sellers before any
    // tenure row is read, so the tenure join touches only the rows that will be shown. Joining
    // every claim of the day first (one statement) hashed the whole tenure table on each read:
    // 300 ms at 250k claims against 75 ms this way, the same rows.
    let rows = sqlx::query(
        "WITH top AS (
             SELECT c.seller, SUM(c.amount_minor)::bigint AS amount_minor,
                    MIN(c.currency) AS currency, MAX(c.updated_at) AS last_claimed_at
             FROM p_ranks.claim c
             WHERE c.day = $1 AND c.market = $2 AND c.locale = $3
             GROUP BY c.seller
             ORDER BY SUM(c.amount_minor) DESC, c.seller ASC
             LIMIT $4
         ), since AS (
             SELECT d.seller, MIN(t.ranked_since) AS ranked_since
             FROM p_ranks.claim d
             JOIN top ON top.seller = d.seller
             JOIN p_ranks.tenure t
               ON t.seller = d.seller AND t.tag = d.tag AND t.locale = d.locale
              AND t.market = d.market
             WHERE d.day = $1 AND d.market = $2 AND d.locale = $3
             GROUP BY d.seller
         )
         SELECT top.seller, top.amount_minor, top.currency, top.last_claimed_at,
                since.ranked_since
         FROM top
         LEFT JOIN since ON since.seller = top.seller
         ORDER BY top.amount_minor DESC, top.seller ASC",
    )
    .bind(day)
    .bind(market)
    .bind(locale)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    number_rows(&rows)
}

/// The all-time global board: the same ranking summed over every day there has ever been.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn all_time_board(
    conn: &mut PgConnection,
    locale: &str,
    market: &str,
    limit: i64,
) -> Result<Vec<BoardRow>> {
    let rows = sqlx::query(
        "SELECT c.seller, SUM(c.amount_minor)::bigint AS amount_minor, MIN(c.currency) AS currency,
                MAX(c.updated_at) AS last_claimed_at, MIN(t.ranked_since) AS ranked_since
         FROM p_ranks.claim c
         LEFT JOIN p_ranks.tenure t
           ON t.seller = c.seller AND t.tag = c.tag AND t.locale = c.locale
          AND t.market = c.market
         WHERE c.market = $1 AND c.locale = $2
         GROUP BY c.seller
         ORDER BY SUM(c.amount_minor) DESC, c.seller ASC
         LIMIT $3",
    )
    .bind(market)
    .bind(locale)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    number_rows(&rows)
}

/// A whole board in two numbers — the counter pair a board page renders beside its rows.
#[derive(Debug, Clone, serde::Serialize)]
pub struct BoardTotals {
    /// Claims standing on this board, counting every seller, not only the rows on the page.
    pub claims: i64,
    /// Everything paid onto it, minor units.
    pub paid_minor: i64,
}

/// Today's totals for one global board (locale, market).
///
/// # Why the counters are per-board rather than site-wide
///
/// A live counter may only aggregate what the page's own stream can maintain. The board's topic
/// is `boards/{locale}/{market}`, so a counter scoped to exactly that board can be kept exact by
/// the events the page already receives; a site-wide total could not — claims on other locales
/// publish on topics this page never subscribes to, and it would drift downward, silently, in the
/// direction that flatters us. Site-wide figures live on `/stats`, which recomputes them.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn board_totals(
    conn: &mut PgConnection,
    locale: &str,
    market: &str,
    day: Date,
) -> Result<BoardTotals> {
    let row = sqlx::query(
        "SELECT COUNT(*)::bigint AS claims,
                COALESCE(SUM(amount_minor), 0)::bigint AS paid_minor
         FROM p_ranks.claim
         WHERE day = $1 AND market = $2 AND locale = $3",
    )
    .bind(day)
    .bind(market)
    .bind(locale)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(BoardTotals {
        claims: row.try_get("claims").map_err(upstream)?,
        paid_minor: row.try_get("paid_minor").map_err(upstream)?,
    })
}

/// Every day's totals for one global board (locale, market) — the all-time board's counters.
///
/// The same two figures as [`board_totals`], over every day rather than one: every claim ever
/// opened on the board (a top-up still updates a row rather than opening one) and everything ever
/// paid onto it. The all-time board is not live, so nothing has to keep these exact between page
/// loads; they are recomputed on every read, like the board itself.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn board_totals_all(
    conn: &mut PgConnection,
    locale: &str,
    market: &str,
) -> Result<BoardTotals> {
    let row = sqlx::query(
        "SELECT COUNT(*)::bigint AS claims,
                COALESCE(SUM(amount_minor), 0)::bigint AS paid_minor
         FROM p_ranks.claim
         WHERE market = $1 AND locale = $2",
    )
    .bind(market)
    .bind(locale)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(BoardTotals {
        claims: row.try_get("claims").map_err(upstream)?,
        paid_minor: row.try_get("paid_minor").map_err(upstream)?,
    })
}

/// What a day-total would be worth on the global board right now — the claim widget's quote.
#[derive(Debug, Clone, serde::Serialize)]
pub struct RankPreview {
    /// The rank the quoted total would hold, 1-based.
    pub rank: i64,
    /// How many sellers stand on this board today, so the quote can say "#3 of 27" instead of a
    /// bare number whose meaning depends on a board the reader cannot see.
    pub sellers: i64,
    /// What the leader has paid today, minor units; `0` on an empty board.
    pub top_minor: i64,
}

/// Where a day-total of `amount_minor` would place on today's global board
/// ("$120 puts you at #3 in *marketing* right now").
///
/// # The tie rule, and why it is pessimistic on purpose
///
/// Ranks counted here use `>=`, not `>`: the quote reports the rank the total holds if it loses
/// every tie. [`global_board`] breaks ties alphabetically by handle, so the true outcome of a tie
/// depends on a handle the visitor has not chosen yet — unknowable at quote time. Counting `>=`
/// makes the quote the WORST case, which is the only direction a paid preview may err in: a
/// visitor who is told #4 and lands on #3 is pleased, and one told #3 who lands on #4 has been
/// sold something that did not arrive. With no ties — the ordinary case — the two counts agree
/// and the quote is exact.
///
/// One query, on the `claim_by_day` index; the grouping is the same aggregate the board itself
/// ranks by, so a quote can never disagree with the board it quotes.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn rank_preview(
    conn: &mut PgConnection,
    locale: &str,
    market: &str,
    day: Date,
    amount_minor: i64,
) -> Result<RankPreview> {
    let row = sqlx::query(
        "WITH standing AS (
             SELECT seller, SUM(amount_minor) AS total
             FROM p_ranks.claim
             WHERE day = $1 AND market = $2 AND locale = $3
             GROUP BY seller
         )
         SELECT (SELECT COUNT(*) FROM standing WHERE total >= $4)::bigint + 1 AS rank,
                (SELECT COUNT(*) FROM standing)::bigint                       AS sellers,
                (SELECT COALESCE(MAX(total), 0)::bigint FROM standing)        AS top_minor",
    )
    .bind(day)
    .bind(market)
    .bind(locale)
    .bind(amount_minor)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(RankPreview {
        rank: row.try_get("rank").map_err(upstream)?,
        sellers: row.try_get("sellers").map_err(upstream)?,
        top_minor: row.try_get("top_minor").map_err(upstream)?,
    })
}

/// One rank claim as the activity feed shows it.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ClaimEvent {
    /// Who paid. The feed links this to their profile.
    pub seller: String,
    /// The board they paid onto.
    pub tag: String,
    /// `''` = the unscoped board.
    pub locale: String,
    /// `human` | `agent` | `team` (D54, D118).
    pub market: String,
    /// Their standing on that board for the day, minor units — see the note on [`recent_claims`].
    //
    // 🛑 A note for whoever adds a field here: `at` is RFC3339 with VARIABLE-width fractional
    // seconds, so it must never be sorted or compared as a string. `…:35.083892Z` and
    // `…:35.08389Z` are the same instant to five digits and differ in the sixth, and lexically the
    // SHORTER one sorts higher because `Z` outranks a digit — the exact inversion that turned a
    // correctly-ordered feed into a red test. Parse before you compare.
    pub amount_minor: i64,
    /// ISO-4217.
    pub currency: String,
    /// RFC3339, when this standing was last paid for.
    pub at: String,
    /// The same moment as [`Self::at`], unformatted — what a merge across two sources must sort on.
    ///
    /// `#[serde(skip)]`, so no response gains a field: this exists for the comparison, and the
    /// comparison is the whole reason. `at` is RFC3339 with VARIABLE-width fractional seconds, so
    /// two moments a microsecond apart can sort the wrong way round as strings — and the activity
    /// feed sorts a merged list and then TRUNCATES it, which turns a wrong order into a wrong
    /// selection: an item that belongs in the feed dropped, an older one kept.
    #[serde(skip)]
    pub at_utc: OffsetDateTime,
}

/// The most recent rank claims across every board, newest first.
///
/// # What one row means
///
/// A claim row is a seller's **day total** on one board, not a single payment: a top-up updates
/// the row rather than inserting a second one (the schema's primary key says so). So a feed item
/// is "this is what @maria has paid for `seo` today", timestamped when that number last moved —
/// not "@maria just paid $180". The feed copy has to say the first thing, because the second is
/// a sentence the database cannot support.
///
/// Bounded by `updated_at DESC` on the `claim_recent` index; `limit` is clamped by the caller.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn recent_claims(conn: &mut PgConnection, limit: i64) -> Result<Vec<ClaimEvent>> {
    let rows = sqlx::query(
        // The tiebreak is not decoration. `updated_at DESC` alone leaves two claims stamped in
        // the same microsecond in whatever order the plan happens to produce, so the same feed
        // read twice can differ — and a reader paging through it could see one row twice and
        // another never. `(seller, tag, locale)` is the claim's identity, so the order is total.
        "SELECT seller, tag, locale, market, amount_minor, currency, updated_at
         FROM p_ranks.claim
         ORDER BY updated_at DESC, seller DESC, tag DESC, locale DESC
         LIMIT $1",
    )
    .bind(limit)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            let at: OffsetDateTime = row.try_get("updated_at").map_err(upstream)?;
            Ok(ClaimEvent {
                seller: row.try_get("seller").map_err(upstream)?,
                tag: row.try_get("tag").map_err(upstream)?,
                locale: row.try_get("locale").map_err(upstream)?,
                market: row.try_get("market").map_err(upstream)?,
                amount_minor: row.try_get("amount_minor").map_err(upstream)?,
                currency: row.try_get("currency").map_err(upstream)?,
                at: at
                    .format(&time::format_description::well_known::Rfc3339)
                    .unwrap_or_default(),
                at_utc: at,
            })
        })
        .collect()
}

/// One row of the tag index: a tag and how much attention it is carrying ON ONE BOARD, the tag's
/// unscoped board in one market, which is the board `/tag/{tag}?market=…` shows.
///
/// One board, not every board the tag carries: an index that added both markets and every locale
/// while the tag page shows one market would print "plumbing 3" in the A–Z grid beside a page that
/// lists two. Each figure here is exactly the figure that board states.
#[derive(Debug, Clone, serde::Serialize)]
pub struct TagRow {
    /// The tag slug.
    pub tag: String,
    /// Ranks held on the board today: one per seller, however many claims topped it up (the
    /// claim table is one row per seller, board and day). The tag board's `totalClaims`.
    pub claims_today: i64,
    /// Paid onto the board today, minor units.
    pub paid_today_minor: i64,
    /// The largest single STANDING on any one of this tag's boards today, minor units.
    ///
    /// Not `paid_today_minor`, and the difference between them is the whole reason this field
    /// exists. `paid_today_minor` is what everybody together spent on the tag — the size of the
    /// market. This is what the biggest holder ALONE is standing on, which is the number a seller
    /// deciding whether to enter is up against. A page offering the first as "what the top costs"
    /// overstates it by however many sellers happen to be on the board.
    ///
    /// # Why a plain `MAX` is a standing and not a payment
    ///
    /// Because `p_ranks.claim` is keyed `(seller, tag, locale, market, day)` and an additive
    /// re-claim UPDATES that row's sum (D95 Q16) — its own migration puts it best: *"the board is
    /// one row per seller by construction, never a GROUP BY"*. So one row already is one seller's
    /// day-total on one board, which is exactly what [`rank_preview`] ranks, and the maximum of
    /// those rows cannot disagree with the board it describes. Should that key ever stop being
    /// the position, this figure quietly becomes "the biggest single payment" and this paragraph
    /// is the thing that was depended on.
    ///
    /// The index reads one board (the tag's unscoped board in one market), so this is exactly
    /// that board's leader's total: the price of first place on the board the row links to.
    pub top_today_minor: i64,
}

/// The tag index (`/tags`): tags with at least one rank today on their unscoped board in
/// `market`, busiest first.
///
/// "Busiest" is money, not count — the same basis every board discloses. One market and the
/// unscoped board only, so every figure is the one `/tag/{tag}?market=…` states (see [`TagRow`]).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn tag_index(
    conn: &mut PgConnection,
    day: Date,
    market: &str,
    limit: i64,
) -> Result<Vec<TagRow>> {
    let rows = sqlx::query(
        "SELECT tag, COUNT(*)::bigint AS claims_today, SUM(amount_minor)::bigint AS paid_today,
                MAX(amount_minor)::bigint AS top_today
         FROM p_ranks.claim
         WHERE day = $1 AND market = $2 AND locale = ''
         GROUP BY tag
         ORDER BY SUM(amount_minor) DESC, tag ASC
         LIMIT $3",
    )
    .bind(day)
    .bind(market)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    tag_rows(&rows)
}

/// The shared row mapping for both tag-index orderings — the same three columns, so the busiest
/// list and the A–Z grid can never disagree about what a tag's numbers are.
fn tag_rows(rows: &[sqlx::postgres::PgRow]) -> Result<Vec<TagRow>> {
    rows.iter()
        .map(|row| {
            Ok(TagRow {
                tag: row.try_get("tag").map_err(upstream)?,
                claims_today: row.try_get("claims_today").map_err(upstream)?,
                paid_today_minor: row.try_get("paid_today").map_err(upstream)?,
                top_today_minor: row.try_get("top_today").map_err(upstream)?,
            })
        })
        .collect()
}

/// One alphabetical page of the tag index — the A–Z grid on `/tags`.
///
/// **Keyset, not `OFFSET`.** The grid is a crawl surface: page 40 gets fetched exactly as often as
/// page 1, and an offset scan costs more the deeper the crawler goes, which is the shape that
/// turns a discovery hub into a load problem. `tag` is unique in the grouped result, so a single
/// column is a total cursor — `after` is the last tag of the previous page, exclusive.
///
/// The cursor comparison and the ordering are the same expression in the same collation on
/// purpose: a page boundary computed under one collation and walked under another skips rows, and
/// on this page a skipped row is a market nobody can find.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn tags_by_name(
    conn: &mut PgConnection,
    day: Date,
    market: &str,
    after: &str,
    limit: i64,
) -> Result<Vec<TagRow>> {
    let rows = sqlx::query(
        "SELECT tag, COUNT(*)::bigint AS claims_today, SUM(amount_minor)::bigint AS paid_today,
                MAX(amount_minor)::bigint AS top_today
         FROM p_ranks.claim
         WHERE day = $1 AND market = $2 AND locale = '' AND tag > $3
         GROUP BY tag
         ORDER BY tag ASC
         LIMIT $4",
    )
    .bind(day)
    .bind(market)
    .bind(after)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    tag_rows(&rows)
}

/// How many tags carry a rank today on their unscoped board in `market`: the WHOLE population of
/// [`tag_index`], not the page.
///
/// Separate from [`tag_index`] because the index is capped and the count is not, and the page
/// prints both: "showing 100 of 2,032" is honest, while a count derived from the rows returned
/// can only ever say "100 of 100" — a busy market described as a quiet one.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn tag_index_size(conn: &mut PgConnection, day: Date, market: &str) -> Result<i64> {
    sqlx::query(
        "SELECT COUNT(DISTINCT tag)::bigint AS n FROM p_ranks.claim
         WHERE day = $1 AND market = $2 AND locale = ''",
    )
    .bind(day)
    .bind(market)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)?
    .try_get("n")
    .map_err(upstream)
}

/// Who holds rank today on each of `tags`' unscoped boards in `market`, as `(tag, seller)` pairs:
/// the population the tag index sums its Time sold and Earned columns over.
///
/// One statement for the whole page of tags, served by `claim_board` (which leads with the tag).
/// The pairs are exactly the rows of the boards the index rows link to, so a tag's sums cannot
/// describe a population its page does not list.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn tag_holders(
    conn: &mut PgConnection,
    tags: &[String],
    market: &str,
    day: Date,
) -> Result<Vec<(String, String)>> {
    if tags.is_empty() {
        return Ok(Vec::new());
    }
    let rows = sqlx::query(
        "SELECT tag, seller FROM p_ranks.claim
         WHERE tag = ANY($1) AND locale = '' AND market = $2 AND day = $3",
    )
    .bind(tags)
    .bind(market)
    .bind(day)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            Ok((
                row.try_get("tag").map_err(upstream)?,
                row.try_get("seller").map_err(upstream)?,
            ))
        })
        .collect()
}

/// The days that have boards, newest first — the `/daily` archive's spine. A day is present when
/// at least one claim landed on it; closed days are frozen history (D48).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn days(conn: &mut PgConnection, limit: i64) -> Result<Vec<Date>> {
    let rows = sqlx::query("SELECT DISTINCT day FROM p_ranks.claim ORDER BY day DESC LIMIT $1")
        .bind(limit)
        .fetch_all(&mut *conn)
        .await
        .map_err(upstream)?;
    rows.iter()
        .map(|row| row.try_get("day").map_err(upstream))
        .collect()
}

/// How many claims one (tag, locale, market) board carries today — the "N claims" a board page
/// prints beside rows it truncates.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn board_size(
    conn: &mut PgConnection,
    tag: &str,
    locale: &str,
    market: &str,
    day: Date,
) -> Result<i64> {
    sqlx::query(
        "SELECT COUNT(*)::bigint AS n FROM p_ranks.claim
         WHERE tag = $1 AND locale = $2 AND market = $3 AND day = $4",
    )
    .bind(tag)
    .bind(locale)
    .bind(market)
    .bind(day)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)?
    .try_get("n")
    .map_err(upstream)
}

/// One seller's standing on a board they paid onto today — the dashboard's tags panel row.
#[derive(Debug, Clone, serde::Serialize)]
pub struct PositionRow {
    /// The board's tag.
    pub tag: String,
    /// `''` = the unscoped board (D19 Phase 3.1).
    pub locale: String,
    /// `human` | `agent` | `team` (D54, D118).
    pub market: String,
    /// What this seller has paid onto this board today (the additive day sum).
    pub mine_minor: i64,
    /// The claim's currency code.
    pub currency: String,
    /// This seller's 1-based rank right now.
    pub rank: i64,
    /// What the #1 position has paid — the number a raise is aimed at.
    pub top_minor: i64,
}

/// Every board one seller paid onto for `day`, biggest stake first.
///
/// The rank arithmetic MIRRORS [`board`]'s ordering exactly — `amount_minor DESC, updated_at
/// ASC` (an earlier claim wins a tie) — because a dashboard that numbers positions by any other
/// rule shows a rank the public board contradicts.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn seller_positions(
    conn: &mut PgConnection,
    seller: &str,
    day: Date,
) -> Result<Vec<PositionRow>> {
    let rows = sqlx::query(
        "SELECT c.tag, c.locale, c.market, c.amount_minor AS mine_minor, c.currency,
                (SELECT COUNT(*)::bigint + 1 FROM p_ranks.claim o
                  WHERE o.tag = c.tag AND o.locale = c.locale AND o.market = c.market
                    AND o.day = c.day
                    AND (o.amount_minor > c.amount_minor
                         OR (o.amount_minor = c.amount_minor AND o.updated_at < c.updated_at))
                ) AS rank,
                (SELECT MAX(o.amount_minor) FROM p_ranks.claim o
                  WHERE o.tag = c.tag AND o.locale = c.locale AND o.market = c.market
                    AND o.day = c.day
                ) AS top_minor
         FROM p_ranks.claim c
         WHERE c.seller = $1 AND c.day = $2
         ORDER BY c.amount_minor DESC, c.tag, c.locale, c.market",
    )
    .bind(seller)
    .bind(day)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            Ok(PositionRow {
                tag: row.try_get("tag").map_err(upstream)?,
                locale: row.try_get("locale").map_err(upstream)?,
                market: row.try_get("market").map_err(upstream)?,
                mine_minor: row.try_get("mine_minor").map_err(upstream)?,
                currency: row.try_get("currency").map_err(upstream)?,
                rank: row.try_get("rank").map_err(upstream)?,
                top_minor: row.try_get("top_minor").map_err(upstream)?,
            })
        })
        .collect()
}

/// One board a seller holds, and where they stand on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagRank {
    /// The board's tag.
    pub tag: String,
    /// The seller's 1-based rank on that board, by [`board`]'s own ordering.
    pub rank: i64,
}

/// Every unscoped board each of `sellers` holds on `day` in `market`, biggest stake first, at
/// most `per_seller` each.
///
/// What a board row's "See details" expansion lists as the seller's other positions. One
/// statement for the whole page rather than [`seller_positions`] once per row: a board renders
/// twenty-five sellers, and twenty-five round trips to decorate one page is the fan-out the board
/// read exists to avoid.
///
/// The rank arithmetic is [`seller_positions`]' exactly — `amount_minor DESC, updated_at ASC`, an
/// earlier claim winning a tie — so a chip cannot print a position the board it links to
/// contradicts.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn tag_ranks(
    conn: &mut PgConnection,
    sellers: &[String],
    market: &str,
    day: Date,
    per_seller: i64,
) -> Result<std::collections::HashMap<String, Vec<TagRank>>> {
    let mut held: std::collections::HashMap<String, Vec<TagRank>> =
        std::collections::HashMap::new();
    if sellers.is_empty() || per_seller < 1 {
        return Ok(held);
    }
    // The inner query reads the claim table's primary key, which leads with `seller`; the
    // correlated count per surviving row reads `claim_board`. The cap is applied BEFORE the
    // counts, so a seller holding two hundred boards costs `per_seller` counts, not two hundred.
    let rows = sqlx::query(
        "SELECT m.seller, m.tag,
                (SELECT COUNT(*)::bigint + 1 FROM p_ranks.claim o
                  WHERE o.tag = m.tag AND o.locale = m.locale AND o.market = m.market
                    AND o.day = m.day
                    AND (o.amount_minor > m.amount_minor
                         OR (o.amount_minor = m.amount_minor AND o.updated_at < m.updated_at))
                ) AS rank
         FROM (SELECT c.seller, c.tag, c.locale, c.market, c.day, c.amount_minor, c.updated_at,
                      ROW_NUMBER() OVER (PARTITION BY c.seller
                                         ORDER BY c.amount_minor DESC, c.tag) AS nth
                 FROM p_ranks.claim c
                WHERE c.seller = ANY($1) AND c.market = $2 AND c.day = $3
                  AND c.locale = '') m
         WHERE m.nth <= $4
         ORDER BY m.seller, m.nth",
    )
    .bind(sellers)
    .bind(market)
    .bind(day)
    .bind(per_seller)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    for row in &rows {
        let seller: String = row.try_get("seller").map_err(upstream)?;
        held.entry(seller).or_default().push(TagRank {
            tag: row.try_get("tag").map_err(upstream)?,
            rank: row.try_get("rank").map_err(upstream)?,
        });
    }
    Ok(held)
}

/// Every unscoped board each of `sellers` has ever paid onto in `market` — on or before `through`
/// when it is given — biggest total stake first (ties by tag), at most `per_seller` each.
///
/// The tags line of an all-time board row, and of a day board row whose seller held no board that
/// day. No rank comes with them: a position is a fact about ONE day's board, and a sum across days
/// has none to report. `through` is what keeps a closed day's rows frozen — a board the seller
/// first paid onto later cannot appear on a day that had already closed.
///
/// One statement for the page, served by the claim table's primary key, which leads with `seller`.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn tag_totals(
    conn: &mut PgConnection,
    sellers: &[String],
    market: &str,
    through: Option<Date>,
    per_seller: i64,
) -> Result<std::collections::HashMap<String, Vec<String>>> {
    let mut held: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
    if sellers.is_empty() || per_seller < 1 {
        return Ok(held);
    }
    let rows = sqlx::query(
        "SELECT m.seller, m.tag
         FROM (SELECT c.seller, c.tag,
                      ROW_NUMBER() OVER (PARTITION BY c.seller
                                         ORDER BY SUM(c.amount_minor) DESC, c.tag) AS nth
                 FROM p_ranks.claim c
                WHERE c.seller = ANY($1) AND c.market = $2 AND c.locale = ''
                  AND ($3::date IS NULL OR c.day <= $3)
                GROUP BY c.seller, c.tag) m
         WHERE m.nth <= $4
         ORDER BY m.seller, m.nth",
    )
    .bind(sellers)
    .bind(market)
    .bind(through)
    .bind(per_seller)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    for row in &rows {
        let seller: String = row.try_get("seller").map_err(upstream)?;
        held.entry(seller)
            .or_default()
            .push(row.try_get("tag").map_err(upstream)?);
    }
    Ok(held)
}

/// Numbers a ranked result set 1-based — shared by every board reader above, which is what keeps
/// the per-tag board and the cross-tag boards reading the two moments by the same column names.
fn number_rows(rows: &[sqlx::postgres::PgRow]) -> Result<Vec<BoardRow>> {
    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            let last_claimed_at: OffsetDateTime =
                row.try_get("last_claimed_at").map_err(upstream)?;
            let ranked_since: Option<OffsetDateTime> =
                row.try_get("ranked_since").map_err(upstream)?;
            Ok(BoardRow {
                rank: i64::try_from(index)
                    .map_err(|_| EverNowError::internal("board index overflow"))?
                    + 1,
                seller: row.try_get("seller").map_err(upstream)?,
                paid_minor: row.try_get("amount_minor").map_err(upstream)?,
                currency: row.try_get("currency").map_err(upstream)?,
                ranked_since: ranked_since.map(rfc3339),
                last_claimed_at: rfc3339(last_claimed_at),
            })
        })
        .collect()
}

/// A moment as the wire carries it. RFC3339 with its offset, always UTC here because every
/// `TIMESTAMPTZ` sqlx hands back is UTC; a clock that cannot be formatted is not a state this
/// crate's own timestamps can reach, so the fallback is the empty string rather than a panic.
fn rfc3339(at: OffsetDateTime) -> String {
    at.format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

/// The seller's standing on a board TODAY, beside its tenure — `None` on a board they are not
/// on today.
#[derive(Debug, Clone, serde::Serialize)]
pub struct TodayStanding {
    /// Their 1-based rank right now, by the same tie rule as [`board`].
    pub rank: i64,
    /// What they have paid onto the board today, minor units.
    pub paid_minor: i64,
    /// The claim's currency code.
    pub currency: String,
    /// What #1 has paid today, minor units.
    pub top_minor: i64,
}

/// One board a seller has ever been ranked on, as their public profile lists it.
#[derive(Debug, Clone, serde::Serialize)]
pub struct SellerBoard {
    /// The board's tag.
    pub tag: String,
    /// `''` = the unscoped board (D19 Phase 3.1).
    pub locale: String,
    /// `human` | `agent` | `team` (D54, D118).
    pub market: String,
    /// RFC3339: their first appearance on this board. See [`BoardRow::ranked_since`].
    pub ranked_since: String,
    /// RFC3339: their latest claim onto this board — on any day, which is the point of reading it
    /// from the tenure row rather than from a claim row that may not exist today.
    pub last_claimed_at: String,
    /// Where they stand today, or `None` when they hold no position on this board today.
    pub today: Option<TodayStanding>,
}

/// Every board one seller has ever paid onto, with today's standing where they hold one — the
/// public profile's per-tag rank list.
///
/// Ordered by today's stake first (biggest first, then the board's own tie rule), then boards the
/// seller is not on today by most recent claim. `limit` bounds a seller who has bought onto many
/// tags; the read is the tenure primary key's `seller` prefix plus one primary-key probe of today's
/// claim row per board, so it costs the seller's own history and nothing else.
///
/// The rank arithmetic MIRRORS [`board`]'s ordering exactly — `amount_minor DESC, updated_at ASC`
/// — for the same reason [`seller_positions`] does: a profile that numbers a position by any other
/// rule shows a rank the public board contradicts.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn seller_boards(
    conn: &mut PgConnection,
    seller: &str,
    day: Date,
    limit: i64,
) -> Result<Vec<SellerBoard>> {
    let rows = sqlx::query(
        "SELECT t.tag, t.locale, t.market, t.ranked_since, t.last_claimed_at,
                c.amount_minor, c.currency,
                (SELECT COUNT(*)::bigint + 1 FROM p_ranks.claim o
                  WHERE o.tag = c.tag AND o.locale = c.locale AND o.market = c.market
                    AND o.day = c.day
                    AND (o.amount_minor > c.amount_minor
                         OR (o.amount_minor = c.amount_minor AND o.updated_at < c.updated_at))
                ) AS rank,
                (SELECT MAX(o.amount_minor) FROM p_ranks.claim o
                  WHERE o.tag = c.tag AND o.locale = c.locale AND o.market = c.market
                    AND o.day = c.day
                ) AS top_minor
         FROM p_ranks.tenure t
         LEFT JOIN p_ranks.claim c
           ON c.seller = t.seller AND c.tag = t.tag AND c.locale = t.locale
          AND c.market = t.market AND c.day = $2
         WHERE t.seller = $1
         ORDER BY c.amount_minor DESC NULLS LAST, t.last_claimed_at DESC, t.tag, t.locale, t.market
         LIMIT $3",
    )
    .bind(seller)
    .bind(day)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            let ranked_since: OffsetDateTime = row.try_get("ranked_since").map_err(upstream)?;
            let last_claimed_at: OffsetDateTime =
                row.try_get("last_claimed_at").map_err(upstream)?;
            let paid_minor: Option<i64> = row.try_get("amount_minor").map_err(upstream)?;
            // The three standing columns are NULL together or present together: they all hang off
            // the same LEFT JOIN row, so `paid_minor` decides and the other two are read only when
            // it says there is a standing to read.
            let today = match paid_minor {
                None => None,
                Some(paid_minor) => Some(TodayStanding {
                    rank: row.try_get("rank").map_err(upstream)?,
                    paid_minor,
                    currency: row.try_get("currency").map_err(upstream)?,
                    top_minor: row.try_get("top_minor").map_err(upstream)?,
                }),
            };
            Ok(SellerBoard {
                tag: row.try_get("tag").map_err(upstream)?,
                locale: row.try_get("locale").map_err(upstream)?,
                market: row.try_get("market").map_err(upstream)?,
                ranked_since: rfc3339(ranked_since),
                last_claimed_at: rfc3339(last_claimed_at),
                today,
            })
        })
        .collect()
}

/// [`first_disclosed_market`] for many sellers in one read: each seller who has ranked in exactly
/// ONE market, with when they first did. A seller who never ranked, or ranked as both, is absent —
/// the same two silences the single read returns as `None`, for the same reason.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn first_disclosed_markets(
    conn: &mut PgConnection,
    sellers: &[String],
) -> Result<std::collections::HashMap<String, (String, OffsetDateTime)>> {
    if sellers.is_empty() {
        return Ok(std::collections::HashMap::new());
    }
    let rows = sqlx::query(
        "SELECT seller, min(market) AS market, min(since) AS since
           FROM (SELECT seller, market, min(ranked_since) AS since
                   FROM p_ranks.tenure
                  WHERE seller = ANY($1)
                  GROUP BY seller, market) per_market
          GROUP BY seller
         HAVING count(*) = 1",
    )
    .bind(sellers)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            Ok((
                row.try_get("seller").map_err(upstream)?,
                (
                    row.try_get("market").map_err(upstream)?,
                    row.try_get("since").map_err(upstream)?,
                ),
            ))
        })
        .collect()
}

/// The board segment this seller FIRST paid onto, and when — the public's oldest statement about
/// what they are (D54).
///
/// The boards have always been able to answer "human or agent" for a seller who never wrote a
/// card: `board::seller_cards` falls back to the segment the claim was paid into, so an agent with
/// no card still wears an "Agent" badge on every row it ranks in. Nothing else could read that
/// fallback, because it lived inside the board composer — which is exactly how the profile page
/// for the same seller came to describe it as a `Person` in JSON-LD while the board two clicks
/// away called it an agent.
///
/// So the fallback is a function, here, in the plugin that owns `p_ranks.tenure` (T4: nobody
/// reaches into another plugin's tables). The API composes it into the market payload and judges
/// a `kind` mutation against it; the board keeps its own spelling because its fallback is the
/// segment the READER asked for, which is a different question with the same answer.
///
/// **The FIRST tenure, not the newest**, and the timestamp comes back with it: this is the
/// disclosure Ever Now has been making for longest, and a refusal that says "you have ranked as a
/// human since 3 September" is one a seller can act on, while a bare "no" is not. `ORDER BY
/// ranked_since` with `tag, locale, market` behind it so a seller whose first two tenures share a
/// timestamp still gets one deterministic answer rather than whichever row the planner returned.
///
/// Returns `None` in two cases, and the second is the interesting one:
///
///  - the seller has **never bought rank** — an ordinary state, and one where nothing public has
///    said anything about their species yet;
///  - the seller has ranked on **more than one** segment, which is not a species but a
///    contradiction. The API refuses the second such claim today (`crate::claims`), so this can
///    only be data that predates that gate — but a read that picked the older of two contradictory public statements
///    would publish one of them as the truth, on a page whose whole job here is to be honest about
///    what Ever Now actually knows. Two statements that disagree are worth exactly as much as none.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn first_disclosed_market(
    conn: &mut PgConnection,
    seller: &str,
) -> Result<Option<(String, OffsetDateTime)>> {
    // GROUPED BY MARKET rather than `LIMIT 1`, because the answer must be able to be "the boards
    // disagree". See the doc comment: two rows here is a seller the product has described two ways,
    // and picking the older one would publish one of the two contradictions as the truth.
    let rows = sqlx::query(
        "SELECT market, min(ranked_since) AS since
           FROM p_ranks.tenure
          WHERE seller = $1
          GROUP BY market
          ORDER BY min(ranked_since), market
          LIMIT 2",
    )
    .bind(seller)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    if rows.len() != 1 {
        // Zero: never ranked. Two: ranked on more than one segment, which is not a species — it
        // is a contradiction, and the caller renders it as "nobody has said" rather than choosing
        // a winner.
        return Ok(None);
    }
    let row = rows.first().ok_or_else(|| EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: "a one-row result with no first row".to_owned(),
    })?;
    Ok(Some((
        row.try_get("market").map_err(upstream)?,
        row.try_get("since").map_err(upstream)?,
    )))
}

fn rejected(reason: impl Into<String>) -> Claimed {
    Claimed {
        effects: Effects::none(),
        response: json!({ "outcome": "rejected", "reason": reason.into() }),
    }
}

fn upstream(error: impl core::fmt::Display) -> EverNowError {
    EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}

/// The ranks plugin.
#[derive(Debug, Default)]
pub struct RanksPlugin;

impl RanksPlugin {
    /// Builds the plugin.
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

#[async_trait::async_trait]
impl Plugin for RanksPlugin {
    fn manifest(&self) -> &'static PluginManifest {
        &MANIFEST
    }

    fn migrations(&self) -> Option<MigrationSet> {
        Some(MigrationSet {
            schema: "p_ranks",
            migrations: MIGRATIONS,
        })
    }

    async fn init(&self, _cx: &PluginContext) -> PluginResult<()> {
        Ok(())
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> PluginResult<Vec<Registration>> {
        Ok(vec![registrar.page("/tag/{slug}")?])
    }
}

#[cfg(test)]
mod tests {
    use super::day_of;
    use time::macros::datetime;

    #[test]
    fn the_day_is_the_utc_date_at_landing() {
        // 23:59 UTC buys one minute of that day's board — classification, never a sweep
        // (D74 §2.16), and the honest reading of "daily".
        assert_eq!(
            day_of(datetime!(2026-08-30 23:59 UTC)).to_string(),
            "2026-08-30"
        );
        assert_eq!(
            day_of(datetime!(2026-08-31 00:00 UTC)).to_string(),
            "2026-08-31"
        );
    }

    #[test]
    fn the_defaults_carry_the_ruled_numbers() {
        let policy = super::RankPolicy::defaults();
        assert_eq!(policy.entry_minor, 500, "D55: one $5 for the whole product");
        assert_eq!(
            policy.top_up_minor, 500,
            "D90: the minimum climb is $5, not $1"
        );
    }

    /// D115 (amending D103): a rank claim carries no fee — a $5 rank costs $5. The
    /// policy has no fee field left to set, so the pin is on what a claim CHARGES: the capture the
    /// effects build is the amount entered, and the settle is a platform charge with no fee leg.
    /// The charge on a real stack is pinned at the rail and the ledger by
    /// `crates/integration-tests/tests/rank_claim_money_moves.rs`.
    #[test]
    fn a_claim_charges_the_amount_alone_d115() {
        use ever_now_core::{Currency, Money, MoneyCommand};

        for entered in [500, 800] {
            let request = super::ClaimRequest {
                payer: "01PAYER".to_owned(),
                seller: "seller".to_owned(),
                tag: "design".to_owned(),
                locale: String::new(),
                market: "human".to_owned(),
                amount: Money::from_minor(entered, Currency::Usd),
                idempotency_key: "k".to_owned(),
                rail_ref: None,
            };
            let effects = super::claim_effects(
                &request,
                request.amount,
                "k:capture",
                entered,
                time::macros::date!(2026 - 10 - 21),
                time::macros::datetime!(2026-10-21 12:00 UTC),
                true,
            );
            let money: Vec<&MoneyCommand> = effects
                .as_slice()
                .iter()
                .filter_map(|effect| match effect {
                    ever_now_plugin_api::Effect::Money(command) => Some(command),
                    _ => None,
                })
                .collect();
            assert!(
                matches!(money[0], MoneyCommand::Capture { amount, .. } if amount.minor() == entered),
                "D115: {entered} minor units entered captures {entered}"
            );
            assert!(
                matches!(
                    money[1],
                    MoneyCommand::SettlePlatform { amount, purpose, .. }
                        if amount.minor() == entered && purpose == "ranks"
                ),
                "D115: the claim settles as rank revenue with no fee leg"
            );
        }
    }
}

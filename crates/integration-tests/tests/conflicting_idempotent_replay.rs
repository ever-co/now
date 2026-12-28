// SPDX-License-Identifier: Apache-2.0
//! One idempotency key, two DIFFERENT requests — and the second is refused, never answered with
//! the first one's success.
//!
//! Idempotency means *this exact request, at most once*, and both halves matter. A key store that
//! hands back the stored `response` before seller, bidder or amount have been looked at cannot
//! tell a retry from a collision. So both plugins keep a fingerprint of what was asked beside the
//! response — the auction in `p_auction.bid_claim`, the ranks plugin in `p_ranks.claim_key` — and
//! compare it before answering from the key.
//!
//! Without that, a caller who reuses a key for a different purchase would be told the purchase
//! succeeded. It would not have: no slot sold, no board position bought, no money moved — and the
//! response would say "won" or "claimed", carrying somebody else's slot id and somebody else's
//! amount.
//!
//! **The ledger cannot catch this.** `ever_now_ledger::post` does compare a fingerprint before
//! handing back an entry under a reused reference, and that guard is real — but it
//! never runs here, because the replay is answered in the domain layer with `Effects::none()` and
//! the host is handed nothing to apply. A money guard is not reached by a request that never
//! becomes money.
//!
//! Each test runs the real paths — `place_bid` / `place_claim`, then
//! [`ever_now_plugin_host::apply`] — takes a full census of domain rows, ledger entries and outbox
//! events either side of the conflicting call, and finishes by re-running the SAME second request
//! under a key of its own. That last step is what stops "refused" from being true for the wrong
//! reason: it proves the request was well-formed and money-moving all along, so the only thing
//! wrong with it was the key it arrived under. Every actor is named uniquely, so the shared test
//! database cannot make one of these pass or fail for somebody else's reasons.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use ever_now_core::{Currency, Money};
use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_api::MigrationSet;
use ever_now_plugin_auction::engine::{AuctionPolicy, BidRequest};
use ever_now_plugin_host::{MoneyScope, apply};
use ever_now_plugin_ranks::{ClaimRequest, RankPolicy, place_claim};
use sqlx::{Acquire, PgPool, Row};
use time::{Duration, OffsetDateTime};

const USD: Currency = Currency::Usd;

/// A $60 slot at D115's Starter 5% buyer fee (a new buyer): charged $63.
const BID_MINOR: i64 = 6_000;
const BID_CHARGED_MINOR: i64 = 6_300;

/// A $20 rank claim, which carries no fee (D115): charged $20.
const CLAIM_MINOR: i64 = 2_000;
const CLAIM_CHARGED_MINOR: i64 = 2_000;

/// What one accepted purchase writes to the ledger: a capture and a settle, both referencing the
/// caller's key. The number a conflicting replay must not move.
const LEDGER_ENTRIES_PER_PURCHASE: i64 = 2;

/// How many outbox rows ONE rank claim writes: one per audience.
///
/// The tag board, the global board, and the seller who paid. The third is the least obvious: both
/// board topics belong to nobody — they are places, not people — and the outbound webhook fan-out
/// only addresses an endpoint events on topics its own account owns, so without a publication on
/// `seller/{handle}` the one party who spent money was the only one no machine could tell.
const CLAIM_AUDIENCES: i64 = 3;

fn usd(minor: i64) -> Money {
    Money::from_minor(minor, USD)
}

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — a caller reusing a key across two different \
             purchases is answered with a success for an operation that never happened, and \
             skipping the proof of it silently is how that reaches money"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 8).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    apply_migrations(
        &pool,
        &MigrationSet {
            schema: "p_auction",
            migrations: ever_now_plugin_auction::MIGRATIONS,
        },
    )
    .await
    .expect("auction migrations");
    apply_migrations(
        &pool,
        &MigrationSet {
            schema: "p_ranks",
            migrations: ever_now_plugin_ranks::MIGRATIONS,
        },
    )
    .await
    .expect("ranks migrations");
    Some(pool)
}

fn unique(label: &str) -> String {
    // A clock alone is not unique. Tests in one binary run CONCURRENTLY, so two calls can read
    // the same nanosecond — and then two ids a test believes are distinct are one id, the second
    // insert fails on a key it believed was fresh, and the failure reads as a product defect.
    //
    // 🔴 The counter is a SEPARATE FIELD, not added to the clock. Adding it looked right and is
    // not: a sum is one number two different pairs can reach — a call at tick T with counter 5
    // and a call at tick T+2 with counter 3 render the same string. A concurrency test meets it
    // only by chance (2 in 2000), so it can pass a test written to prove it cannot happen.
    //
    // Rendered side by side the pair is injective, because the counter alone already is: every
    // caller gets its own value from one atomic. The clock is what keeps ids fresh across RUNS;
    // the counter is what keeps them distinct within one.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{label}-{nanos}-{seq}")
}

/// One `bigint` from a counting query with text parameters.
///
/// The parameters are bound as owned strings so the query outlives the borrows a caller built
/// them from — several are `format!`ed account keys.
async fn scalar(pool: &PgPool, sql: &'static str, args: &[&str]) -> i64 {
    let mut conn = pool.acquire().await.expect("connection");
    let mut query = sqlx::query(sql);
    for arg in args {
        query = query.bind((*arg).to_owned());
    }
    query
        .fetch_one(&mut *conn)
        .await
        .expect("census query")
        .try_get(0)
        .expect("census column")
}

/// Every minor unit that ever moved across an account, debits and credits alike.
///
/// A capture and its settle are equal and opposite on the payer's `payable:` account, so the net
/// balance reads zero both when the pair posted correctly and when neither leg posted at all.
/// Gross movement tells those apart while staying a money figure.
async fn gross_movement(pool: &PgPool, account: &str) -> i64 {
    scalar(
        pool,
        "SELECT COALESCE(SUM(ABS(p.amount_minor)), 0)::bigint
         FROM ledger_posting p JOIN ledger_account a ON a.id = p.account_id
         WHERE a.key = $1",
        &[account],
    )
    .await
}

/// Ledger entries minted from one caller key, whichever plugin qualified it and whichever
/// purpose it was spent on.
///
/// Matched on the key as a substring because every reference in this system is built around it —
/// `auction:bid:{key}:capture`, `ranks:claim:{key}:capture:claim:{key}:settle` — and the point of
/// the count is "did this key mint anything new", not which template it went through. The keys
/// carry a nanosecond stamp, so the match is this test's and no one else's.
async fn ledger_entries_on_key(pool: &PgPool, key: &str) -> i64 {
    scalar(
        pool,
        "SELECT COUNT(*)::bigint FROM ledger_entry WHERE reference LIKE '%' || $1 || '%'",
        &[key],
    )
    .await
}

/// A seller's listing, at the floor every bid in this file is placed at.
async fn list_seller(pool: &PgPool, seller: &str) {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    ever_now_plugin_auction::store::upsert_listing(
        &mut tx,
        seller,
        Duration::hours(1),
        usd(BID_MINOR),
        Duration::ZERO,
        false,
    )
    .await
    .expect("listing");
    tx.commit().await.expect("commit");
}

/// What a plugin call did: the response it would send the caller, or the refusal it raised.
type Outcome = Result<serde_json::Value, String>;

/// A refusal, in either shape a correct implementation could take: an error, or a response whose
/// outcome is not a success.
///
/// Written to accept both because the ruling is about what the second call must NOT do — answer a
/// different request with the first one's success — and which shape carries the refusal is an
/// implementation choice the code is free to make. Returns the refusal's text so a failure prints
/// what actually came back.
fn refusal(outcome: &Outcome) -> Option<String> {
    match outcome {
        Err(error) => Some(error.clone()),
        Ok(response) => match response["outcome"].as_str() {
            Some("won" | "leading" | "claimed") => None,
            _ => Some(response.to_string()),
        },
    }
}

/// One bid, the way the API runs it: decide and record in the plugin, apply the effects in the
/// host, commit once — and on a refusal, drop the transaction unfinished, exactly as an API layer
/// returning an error does.
async fn try_bid(pool: &PgPool, seller: &str, bidder: &str, minor: i64, key: &str) -> Outcome {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let placed = match ever_now_plugin_auction::service::place_bid(
        &mut tx,
        seller,
        &BidRequest {
            bidder: bidder.to_owned(),
            amount: usd(minor),
            idempotency_key: key.to_owned(),
            rail_hold: None,
            buyer_fee: None,
        },
        OffsetDateTime::now_utc(),
        &AuctionPolicy::defaults(),
    )
    .await
    {
        Ok(placed) => placed,
        Err(error) => return Err(error.to_string()),
    };
    if let Err(error) = apply(
        &mut tx,
        ever_now_plugin_auction::MANIFEST.id,
        ever_now_plugin_auction::MANIFEST.capabilities,
        &MoneyScope::launch_defaults(),
        &placed.effects,
    )
    .await
    {
        return Err(error.to_string());
    }
    tx.commit().await.expect("commit");
    Ok(placed.response)
}

/// One rank claim, through the same two steps.
async fn try_claim(pool: &PgPool, request: &ClaimRequest) -> Outcome {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let claimed = match place_claim(
        &mut tx,
        request,
        OffsetDateTime::now_utc(),
        &RankPolicy::defaults(),
    )
    .await
    {
        Ok(claimed) => claimed,
        Err(error) => return Err(error.to_string()),
    };
    if let Err(error) = apply(
        &mut tx,
        ever_now_plugin_ranks::MANIFEST.id,
        ever_now_plugin_ranks::MANIFEST.capabilities,
        &MoneyScope::launch_defaults(),
        &claimed.effects,
    )
    .await
    {
        return Err(error.to_string());
    }
    tx.commit().await.expect("commit");
    Ok(claimed.response)
}

// ── Censuses ────────────────────────────────────────────────────────────────────────────────
//
// Everything a bid or a claim would create, counted in one place and compared as a whole. Taken
// either side of the conflicting call so that "nothing happened" is a pair of numbers rather than
// an assumption — and taken for the SECOND request's identity, because that is the party the
// stored response is not about.

/// The countable footprint of a bid, from the second request's point of view.
#[derive(Debug, PartialEq, Eq)]
struct BidCensus {
    /// Slots sold by the seller this bid names.
    slots_for_seller: i64,
    /// Slots bought by the bidder this bid names.
    slots_for_buyer: i64,
    /// Rows in the round's bid log for this bidder — what a leading bid writes.
    bids_from_bidder: i64,
    /// Idempotency claims held under the key. Exactly one, ever.
    claims_on_key: i64,
    /// Ledger entries this key has minted.
    ledger_entries_on_key: i64,
    /// Outbox events published about this seller.
    outbox_for_seller: i64,
    /// Gross movement across the bidder's obligation account (the buy-now lane).
    payable_moved: i64,
    /// Gross movement across the bidder's held-funds account (the ascending lane).
    held_moved: i64,
}

async fn bid_census(pool: &PgPool, seller: &str, bidder: &str, key: &str) -> BidCensus {
    BidCensus {
        slots_for_seller: scalar(
            pool,
            "SELECT COUNT(*)::bigint FROM p_auction.slot WHERE seller = $1",
            &[seller],
        )
        .await,
        slots_for_buyer: scalar(
            pool,
            "SELECT COUNT(*)::bigint FROM p_auction.slot WHERE buyer = $1",
            &[bidder],
        )
        .await,
        bids_from_bidder: scalar(
            pool,
            "SELECT COUNT(*)::bigint FROM p_auction.bid WHERE bidder = $1",
            &[bidder],
        )
        .await,
        claims_on_key: scalar(
            pool,
            "SELECT COUNT(*)::bigint FROM p_auction.bid_claim WHERE idempotency_key = $1",
            &[key],
        )
        .await,
        ledger_entries_on_key: ledger_entries_on_key(pool, key).await,
        outbox_for_seller: scalar(
            pool,
            "SELECT COUNT(*)::bigint FROM ever_now_outbox WHERE data->>'seller' = $1",
            &[seller],
        )
        .await,
        payable_moved: gross_movement(pool, &format!("payable:{bidder}")).await,
        held_moved: gross_movement(pool, &format!("holds:pending:{bidder}")).await,
    }
}

/// The countable footprint of a rank claim, from the second request's point of view.
#[derive(Debug, PartialEq, Eq)]
struct ClaimCensus {
    /// Board rows for exactly this (seller, tag, locale, market).
    board_rows: i64,
    /// What that board position has been paid, in minor units — the ranking number itself.
    board_paid_minor: i64,
    /// Idempotency claims held under the key. Exactly one, ever.
    claims_on_key: i64,
    /// Ledger entries this key has minted.
    ledger_entries_on_key: i64,
    /// Outbox events published about this (seller, tag) — both the tag board's and the global
    /// board's, since a claim publishes to each.
    outbox_for_claim: i64,
    /// Gross movement across the claimant's obligation account.
    payable_moved: i64,
}

async fn claim_census(pool: &PgPool, request: &ClaimRequest) -> ClaimCensus {
    let board = &[
        request.seller.as_str(),
        request.tag.as_str(),
        request.locale.as_str(),
        request.market.as_str(),
    ];
    ClaimCensus {
        board_rows: scalar(
            pool,
            "SELECT COUNT(*)::bigint FROM p_ranks.claim
             WHERE seller = $1 AND tag = $2 AND locale = $3 AND market = $4",
            board,
        )
        .await,
        board_paid_minor: scalar(
            pool,
            "SELECT COALESCE(SUM(amount_minor), 0)::bigint FROM p_ranks.claim
             WHERE seller = $1 AND tag = $2 AND locale = $3 AND market = $4",
            board,
        )
        .await,
        claims_on_key: scalar(
            pool,
            "SELECT COUNT(*)::bigint FROM p_ranks.claim_key WHERE idempotency_key = $1",
            &[request.idempotency_key.as_str()],
        )
        .await,
        ledger_entries_on_key: ledger_entries_on_key(pool, &request.idempotency_key).await,
        outbox_for_claim: scalar(
            pool,
            "SELECT COUNT(*)::bigint FROM ever_now_outbox
             WHERE data->>'seller' = $1 AND data->>'tag' = $2",
            &[request.seller.as_str(), request.tag.as_str()],
        )
        .await,
        // `payer`, not `seller`: the board row is bought for a handle and the money posts against
        // an ACCOUNT (`ClaimRequest::payer`). Reading the handle's `payable:` account here would
        // count zero on every posture where the two differ — which is every authenticated one.
        payable_moved: gross_movement(pool, &format!("payable:{}", request.payer)).await,
    }
}

// ── The auction ─────────────────────────────────────────────────────────────────────────────

/// The three facts a bid is: who sells, who bids, how much. Varied one at a time, so a failure
/// names the field the guard is missing rather than "something differs".
#[derive(Debug, Clone, Copy)]
enum BidField {
    /// A different seller — the caller buys an hour from somebody else entirely.
    Seller,
    /// A different bidder — the money would come from another person's card.
    Bidder,
    /// A different amount — the caller offers more than the stored response says they paid.
    Amount,
}

#[tokio::test]
async fn a_bid_replay_naming_a_different_seller_is_refused() {
    a_conflicting_bid_is_refused(BidField::Seller).await;
}

#[tokio::test]
async fn a_bid_replay_naming_a_different_bidder_is_refused() {
    a_conflicting_bid_is_refused(BidField::Bidder).await;
}

#[tokio::test]
async fn a_bid_replay_naming_a_different_amount_is_refused() {
    a_conflicting_bid_is_refused(BidField::Amount).await;
}

/// A bid under a key already spent on a DIFFERENT bid must be refused.
///
/// Today it is accepted: `place_bid` returns the first bid's stored response verbatim, and the
/// caller reads "won", a slot id and an amount that belong to a purchase they did not make. The
/// census either side proves what that success is worth — not one row, not one ledger entry, not
/// one event — and the fresh-key control at the end proves the request itself was good.
async fn a_conflicting_bid_is_refused(field: BidField) {
    let Some(pool) = pool().await else { return };
    let seller = unique("seller");
    let bidder = unique("bidder");
    let key = unique("bid-key");
    list_seller(&pool, &seller).await;

    let first = try_bid(&pool, &seller, &bidder, BID_MINOR, &key)
        .await
        .expect("the first bid must be accepted");
    assert_eq!(
        first["outcome"], "won",
        "an idle seller sells buy-now; without a first purchase there is no key to collide with: \
         {first}"
    );

    // The second request differs in exactly one field — and in a field the stored response either
    // names outright or is silently about, so a guard that compared anything at all would catch
    // it. It is a bid the seller would accept: the floor ratcheted to the first bid, so the same
    // amount still clears it and a larger one clears it by more.
    let (other_seller, other_bidder, other_minor) = match field {
        BidField::Seller => (unique("other-seller"), bidder.clone(), BID_MINOR),
        BidField::Bidder => (seller.clone(), unique("other-bidder"), BID_MINOR),
        BidField::Amount => (seller.clone(), bidder.clone(), BID_MINOR + 1_000),
    };
    if matches!(field, BidField::Seller) {
        list_seller(&pool, &other_seller).await;
    }

    let before = bid_census(&pool, &other_seller, &other_bidder, &key).await;
    let second = try_bid(&pool, &other_seller, &other_bidder, other_minor, &key).await;
    let after = bid_census(&pool, &other_seller, &other_bidder, &key).await;

    assert_eq!(
        after, before,
        "a bid that is refused must leave every count exactly where it found it, and a bid that \
         is ACCEPTED must move them — either way {field:?} cannot end here unchanged while the \
         caller is told they won"
    );
    assert_eq!(
        after.claims_on_key, 1,
        "the key stays claimed once, by the bid that actually happened"
    );
    assert_eq!(
        after.ledger_entries_on_key, LEDGER_ENTRIES_PER_PURCHASE,
        "the first bid's capture and settle, and nothing else: the second bid minted no money"
    );

    // The control that makes the refusal mean something. The same second request, under a key of
    // its own, is a good request that moves money — so what is wrong with it above is the key it
    // arrived under and nothing else. Without this, an implementation could pass by refusing
    // everything.
    //
    // It runs BEFORE the ruling below deliberately. An assertion that fails first is an assertion
    // that stops its own control from ever executing, and a control that never runs has proved
    // nothing about the run it was supposed to anchor.
    let fresh = unique("fresh-bid-key");
    let accepted = try_bid(&pool, &other_seller, &other_bidder, other_minor, &fresh)
        .await
        .expect("the same request under a fresh key must be accepted");
    assert!(
        matches!(accepted["outcome"].as_str(), Some("won" | "leading")),
        "the second request is a real purchase when its key is free: {accepted}"
    );
    assert!(
        ledger_entries_on_key(&pool, &fresh).await >= 1,
        "and it moves money — otherwise the census above proved nothing"
    );
    let control = bid_census(&pool, &other_seller, &other_bidder, &key).await;
    assert_eq!(
        control.outbox_for_seller,
        after.outbox_for_seller + 1,
        "and it publishes, which is exactly what the conflicting call did not"
    );

    // The ruling. The stored response describes a purchase this caller did not ask for, so
    // handing it back is not idempotency — it is a success reported for an operation that never
    // happened, on the money path, with no trace anywhere that it did not.
    let reason = refusal(&second).unwrap_or_else(|| {
        panic!(
            "a bid reusing a spent key with a different {field:?} must be REFUSED; it was answered \
             instead with the original bid's response, {second:?} — while the counts above prove \
             not one slot, ledger entry or event was created for it"
        )
    });

    // And the refusal must not READ THE KEY BACK. This message reaches a stranger verbatim (the
    // API maps the refusal straight into a 409 body) and lands in every log sink behind it, while
    // an idempotency key is caller-chosen opaque data. Asserted here rather than only on the
    // hashing helper in isolation: a unit test of the helper stays green while a plugin quietly
    // interpolates the raw key, which is exactly the state this assertion was added to catch.
    assert!(
        !reason.contains(&key),
        "the refusal echoes the caller's idempotency key back: {reason}"
    );
}

/// The control: an EXACT replay is still a no-op that returns the original, verbatim.
///
/// This is what stops the fingerprint check from breaking real idempotency. A retry — the same
/// buyer, the same seller, the same amount, the same key —
/// is the case idempotency exists for: it must not sell a second hour, must not charge a second
/// time, and must hand back the first answer unchanged.
#[tokio::test]
async fn an_exact_bid_replay_is_a_no_op_that_returns_the_original() {
    let Some(pool) = pool().await else { return };
    let seller = unique("replay-seller");
    let bidder = unique("replay-bidder");
    let key = unique("replay-bid-key");
    list_seller(&pool, &seller).await;

    let first = try_bid(&pool, &seller, &bidder, BID_MINOR, &key)
        .await
        .expect("the first bid must be accepted");
    assert_eq!(first["outcome"], "won", "{first}");

    let before = bid_census(&pool, &seller, &bidder, &key).await;
    let again = try_bid(&pool, &seller, &bidder, BID_MINOR, &key)
        .await
        .expect("an exact replay must be accepted, not refused");
    let after = bid_census(&pool, &seller, &bidder, &key).await;

    assert_eq!(
        again, first,
        "a retry receives the original answer byte for byte — a different answer to the same \
         question is a client that cannot tell whether it succeeded"
    );
    assert_eq!(
        after, before,
        "and changes nothing: {before:?} became {after:?}"
    );
    assert_eq!(after.slots_for_seller, 1, "one hour sold, not two");
    assert_eq!(after.claims_on_key, 1, "one claim on the key");
    assert_eq!(
        after.ledger_entries_on_key, LEDGER_ENTRIES_PER_PURCHASE,
        "one capture and one settle"
    );
    assert_eq!(after.outbox_for_seller, 1, "one slot-won event");
    assert_eq!(
        after.payable_moved,
        BID_CHARGED_MINOR * 2,
        "the buyer was charged {BID_CHARGED_MINOR} and discharged once — a second capture would \
         read as double this"
    );
}

// ── The ranks board ─────────────────────────────────────────────────────────────────────────

/// The five facts a rank claim is. The first four together are the board position being bought;
/// the fifth is what it cost.
#[derive(Debug, Clone, Copy)]
enum ClaimField {
    /// A different seller — somebody else's name goes on the board.
    Seller,
    /// A different tag — a different board entirely.
    Tag,
    /// A different locale — the scoped board rather than the unscoped one (D19).
    Locale,
    /// A different market — the agent board rather than the human one (D54).
    Market,
    /// A different amount — the caller pays to climb and does not climb.
    Amount,
}

#[tokio::test]
async fn a_claim_replay_naming_a_different_seller_is_refused() {
    a_conflicting_claim_is_refused(ClaimField::Seller).await;
}

#[tokio::test]
async fn a_claim_replay_naming_a_different_tag_is_refused() {
    a_conflicting_claim_is_refused(ClaimField::Tag).await;
}

#[tokio::test]
async fn a_claim_replay_naming_a_different_locale_is_refused() {
    a_conflicting_claim_is_refused(ClaimField::Locale).await;
}

#[tokio::test]
async fn a_claim_replay_naming_a_different_market_is_refused() {
    a_conflicting_claim_is_refused(ClaimField::Market).await;
}

#[tokio::test]
async fn a_claim_replay_naming_a_different_amount_is_refused() {
    a_conflicting_claim_is_refused(ClaimField::Amount).await;
}

/// `base` with exactly one field changed — the second, conflicting purchase.
///
/// Every variant is a claim the plugin would accept on its own: each names a board position whose
/// standing is either this seller's own (Amount, a legitimate top-up) or empty and cleared by the
/// $5 entry price (all the others).
fn vary_claim(base: &ClaimRequest, field: ClaimField) -> ClaimRequest {
    match field {
        ClaimField::Seller => {
            // One binding for both fields: these tests run the guest posture, where the payer IS
            // the named seller (see `ClaimRequest::payer`), and two calls to `unique` would put
            // this fixture in a shape the API can never produce.
            let other = unique("other-ranker");
            ClaimRequest {
                seller: other.clone(),
                payer: other,
                ..base.clone()
            }
        }
        ClaimField::Tag => ClaimRequest {
            tag: unique("other-tag"),
            ..base.clone()
        },
        ClaimField::Locale => ClaimRequest {
            locale: "de".to_owned(),
            ..base.clone()
        },
        ClaimField::Market => ClaimRequest {
            market: "agent".to_owned(),
            ..base.clone()
        },
        ClaimField::Amount => ClaimRequest {
            amount: usd(CLAIM_MINOR + 1_000),
            ..base.clone()
        },
    }
}

/// A rank claim under a key already spent on a DIFFERENT claim must be refused.
///
/// The amount case is the sharpest: a seller pays $30 to climb, is told "claimed", and stays where
/// they were at $20 — the response even carries the old number. The board is public and sorted by
/// what was paid, so the disclosure "rank is what you pay" is contradicted in the one direction
/// nobody can audit from outside.
async fn a_conflicting_claim_is_refused(field: ClaimField) {
    let Some(pool) = pool().await else { return };
    let seller = unique("ranker");
    let tag = unique("tag");
    let key = unique("claim-key");
    let base = ClaimRequest {
        seller: seller.clone(),
        payer: seller.clone(),
        tag: tag.clone(),
        locale: String::new(),
        market: "human".to_owned(),
        amount: usd(CLAIM_MINOR),
        idempotency_key: key.clone(),
        rail_ref: None,
    };

    let first = try_claim(&pool, &base)
        .await
        .expect("the first claim must be accepted");
    assert_eq!(
        first["outcome"], "claimed",
        "without a first purchase there is no key to collide with: {first}"
    );

    let second = vary_claim(&base, field);

    let before = claim_census(&pool, &second).await;
    let outcome = try_claim(&pool, &second).await;
    let after = claim_census(&pool, &second).await;

    assert_eq!(
        after, before,
        "a claim that is refused must leave every count exactly where it found it, and a claim \
         that is ACCEPTED must move them — either way {field:?} cannot end here unchanged while \
         the caller is told they claimed"
    );
    assert_eq!(
        after.claims_on_key, 1,
        "the key stays claimed once, by the claim that actually happened"
    );
    assert_eq!(
        after.ledger_entries_on_key, LEDGER_ENTRIES_PER_PURCHASE,
        "the first claim's capture and settle, and nothing else: the second claim minted no money"
    );

    // The control: the same request, a key of its own, and it buys exactly what it said it would.
    //
    // It runs BEFORE the ruling below deliberately — an assertion that fails first stops its own
    // control from ever executing, and a control that never runs anchors nothing.
    let fresh = ClaimRequest {
        idempotency_key: unique("fresh-claim-key"),
        ..second.clone()
    };
    let accepted = try_claim(&pool, &fresh)
        .await
        .expect("the same request under a fresh key must be accepted");
    assert_eq!(
        accepted["outcome"], "claimed",
        "the second request is a real purchase when its key is free: {accepted}"
    );
    let control = claim_census(&pool, &fresh).await;
    assert_eq!(
        control.board_paid_minor,
        before.board_paid_minor + second.amount.minor(),
        "and it moves the board by exactly what it paid — otherwise the census above proved \
         nothing"
    );
    assert_eq!(
        control.ledger_entries_on_key, LEDGER_ENTRIES_PER_PURCHASE,
        "with its own capture and settle"
    );
    assert_eq!(
        control.outbox_for_claim,
        after.outbox_for_claim + CLAIM_AUDIENCES,
        "and it publishes to the tag board, the global board and the seller who paid, which is \
         exactly what the \
         conflicting call did not"
    );

    // The ruling. The board is public and sorted by what was paid; answering a different purchase
    // with this one's response reports a position that was never bought.
    let reason = refusal(&outcome).unwrap_or_else(|| {
        panic!(
            "a claim reusing a spent key with a different {field:?} must be REFUSED; it was \
             answered instead with the original claim's response, {outcome:?} — while the counts \
             above prove no board row, ledger entry or event was created for it"
        )
    });

    // The same rule as the bid lane: the refusal must not read the caller's key back. It reaches
    // a stranger through the API verbatim and lands in the logs behind it.
    assert!(
        !reason.contains(&second.idempotency_key),
        "the refusal echoes the caller's idempotency key back: {reason}"
    );
}

/// The control: an EXACT claim replay is still a no-op that returns the original, verbatim.
///
/// Must pass with and without the guard. A rank claim is additive — claiming again is how a seller
/// climbs — which makes this the more dangerous direction to get wrong: a replay that topped up
/// would charge a retrying client twice and move them up the board for it.
#[tokio::test]
async fn an_exact_claim_replay_is_a_no_op_that_returns_the_original() {
    let Some(pool) = pool().await else { return };
    // One binding for both: these fixtures run the guest posture, where the payer IS the
    // named seller (see `ClaimRequest::payer`), and two calls to `unique` would put this
    // request in a shape the API can never produce.
    let request_seller = unique("replay-ranker");
    let request = ClaimRequest {
        seller: request_seller.clone(),
        payer: request_seller,
        tag: unique("replay-tag"),
        locale: String::new(),
        market: "human".to_owned(),
        amount: usd(CLAIM_MINOR),
        idempotency_key: unique("replay-claim-key"),
        rail_ref: None,
    };

    let first = try_claim(&pool, &request)
        .await
        .expect("the first claim must be accepted");
    assert_eq!(first["outcome"], "claimed", "{first}");

    let before = claim_census(&pool, &request).await;
    let again = try_claim(&pool, &request)
        .await
        .expect("an exact replay must be accepted, not refused");
    let after = claim_census(&pool, &request).await;

    assert_eq!(
        again, first,
        "a retry receives the original answer byte for byte, `total_today_minor` included"
    );
    assert_eq!(
        after, before,
        "and changes nothing: {before:?} became {after:?}"
    );
    assert_eq!(after.board_rows, 1, "one board position");
    assert_eq!(
        after.board_paid_minor, CLAIM_MINOR,
        "still paid once — a replayed top-up would read {CLAIM_MINOR} higher and rank higher for it"
    );
    assert_eq!(after.claims_on_key, 1, "one claim on the key");
    assert_eq!(
        after.ledger_entries_on_key, LEDGER_ENTRIES_PER_PURCHASE,
        "one capture and one settle"
    );
    assert_eq!(
        after.outbox_for_claim, CLAIM_AUDIENCES,
        "one tag event, one global event, and one for the seller who paid"
    );
    assert_eq!(
        after.payable_moved,
        CLAIM_CHARGED_MINOR * 2,
        "the claimant was charged {CLAIM_CHARGED_MINOR} and discharged once"
    );
}

/// The same claim TOMORROW is a different purchase, and reusing the key must not replay it.
///
/// `day` is part of `p_ranks.claim`'s primary key, so an identical body on a later day buys a
/// different board row. The tempting argument for leaving the day out of the fingerprint — a
/// retry crossing UTC midnight should still replay — trades a seconds-wide window for a permanent
/// hole: a client keying off `(seller, tag)` for a standing daily buy would spend that key once
/// and be told `claimed` every following day while buying nothing at all.
#[tokio::test]
async fn a_claim_replay_on_a_later_day_is_refused_because_it_is_a_different_purchase() {
    let Some(pool) = pool().await else { return };
    // One binding for both: these fixtures run the guest posture, where the payer IS the
    // named seller (see `ClaimRequest::payer`), and two calls to `unique` would put this
    // request in a shape the API can never produce.
    let request_seller = unique("daily-seller");
    let request = ClaimRequest {
        seller: request_seller.clone(),
        payer: request_seller,
        tag: unique("daily-tag"),
        locale: String::new(),
        market: "human".to_owned(),
        amount: usd(2_000),
        idempotency_key: unique("daily-key"),
        rail_ref: None,
    };
    // Both days are in the PAST, deliberately. `ever_now_test` is shared by the whole workspace and
    // the ranks suite asserts that the newest day carrying claims is today — a future-dated row
    // written here makes that assertion fail in a suite this test has nothing to do with. The
    // property under test is only that the two days DIFFER.
    let first_day = OffsetDateTime::now_utc() - Duration::days(3);
    let second_day = first_day + Duration::days(1);

    let first = claim_on(&pool, &request, first_day).await;
    assert!(
        refusal(&first).is_none(),
        "the first claim must succeed: {first:?}"
    );

    let before = claim_census(&pool, &request).await;
    let replay = claim_on(&pool, &request, second_day).await;

    assert!(
        refusal(&replay).is_some(),
        "the same key on a LATER DAY buys a different board row and must be refused; it was \
         answered instead with yesterday's response: {replay:?}"
    );
    assert_eq!(
        claim_census(&pool, &request).await,
        before,
        "a refused replay moves nothing"
    );

    // The control: the same claim on the later day under a FRESH key is accepted, so the refusal
    // above is the key being spent and not the day itself being unclaimable.
    let fresh = ClaimRequest {
        idempotency_key: unique("daily-key-2"),
        ..request.clone()
    };
    let accepted = claim_on(&pool, &fresh, second_day).await;
    assert!(
        refusal(&accepted).is_none(),
        "the later day is claimable under its own key: {accepted:?}"
    );
}

/// `try_claim` with the clock supplied, so a test can place the same request on two days.
async fn claim_on(pool: &PgPool, request: &ClaimRequest, now: OffsetDateTime) -> Outcome {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let claimed = match place_claim(&mut tx, request, now, &RankPolicy::defaults()).await {
        Ok(claimed) => claimed,
        Err(error) => return Err(error.to_string()),
    };
    if let Err(error) = apply(
        &mut tx,
        ever_now_plugin_ranks::MANIFEST.id,
        ever_now_plugin_ranks::MANIFEST.capabilities,
        &MoneyScope::launch_defaults(),
        &claimed.effects,
    )
    .await
    {
        return Err(error.to_string());
    }
    tx.commit().await.expect("commit");
    Ok(claimed.response)
}

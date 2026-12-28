// SPDX-License-Identifier: Apache-2.0
//! Two plugins, one caller idempotency key, one ledger.
//!
//! Every plugin derives its money references from the key its caller supplied — the auction builds
//! `{key}:capture`, the ranks plugin builds `{key}:capture` — and the ledger dedupes on
//! `(kind, reference)`. Nothing in that chain carries which plugin asked. So two unrelated
//! purchases whose callers happened to choose the same key are, to the ledger, the same purchase.
//!
//! Each plugin's own replay guard sees nothing: the auction claims keys in `p_auction.bid_claim`
//! and the ranks plugin in `p_ranks.claim_key`, two independent key spaces. The domain row is
//! written, the response says the purchase succeeded, and the money silently belongs to whoever
//! got there first.
//!
//! These tests drive the real paths — `place_bid` / `place_claim`, then
//! [`ever_now_plugin_host::apply`] — and assert on the ledger, in both orders, with a control on
//! distinct keys. Every assertion names an account unique to its own test, so the shared test
//! database cannot make one of them pass or fail for somebody else's reasons; that is also why
//! this file needs no serialising mutex.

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

/// A $60 slot at D32's 5% buyer fee: charged $63, of which the seller nets $54.
const BID_MINOR: i64 = 6_000;
const BID_CHARGED_MINOR: i64 = 6_300;
const BID_SELLER_NET_MINOR: i64 = 5_400;

/// A $20 rank claim, which carries no fee (D115): charged $20.
const CLAIM_MINOR: i64 = 2_000;
const CLAIM_CHARGED_MINOR: i64 = 2_000;

fn usd(minor: i64) -> Money {
    Money::from_minor(minor, USD)
}

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — this file is the only place the two money-moving \
             plugins meet, and skipping it silently is how a cross-plugin defect reaches money"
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

async fn balance(pool: &PgPool, account: &str) -> i64 {
    let mut conn = pool.acquire().await.expect("connection");
    ever_now_ledger::balance(&mut conn, account)
        .await
        .expect("balance")
}

/// Every minor unit that ever moved across an account, debits and credits alike.
///
/// A capture and its settle are equal and opposite on the payer's `payable:` account, so the net
/// balance reads zero both when the pair posted correctly and when neither leg posted at all.
/// Gross movement tells those apart while staying a money figure: a wrong amount here is a wrong
/// number, not merely a wrong row count.
async fn gross_movement(pool: &PgPool, account: &str) -> i64 {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "SELECT COALESCE(SUM(ABS(p.amount_minor)), 0)::bigint AS moved
         FROM ledger_posting p JOIN ledger_account a ON a.id = p.account_id
         WHERE a.key = $1",
    )
    .bind(account)
    .fetch_one(&mut *conn)
    .await
    .expect("gross movement query")
    .try_get("moved")
    .expect("moved column")
}

async fn list_seller(pool: &PgPool, seller: &str, escrow: bool) {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    ever_now_plugin_auction::store::upsert_listing(
        &mut tx,
        seller,
        Duration::hours(1),
        usd(BID_MINOR),
        Duration::ZERO,
        escrow,
    )
    .await
    .expect("listing");
    tx.commit().await.expect("commit");
}

/// One bid, the way the API runs it: decide and record in the plugin, apply the effects in the
/// host, commit once.
async fn bid_and_apply(pool: &PgPool, seller: &str, bidder: &str, key: &str) -> serde_json::Value {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let placed = ever_now_plugin_auction::service::place_bid(
        &mut tx,
        seller,
        &BidRequest {
            bidder: bidder.to_owned(),
            amount: usd(BID_MINOR),
            idempotency_key: key.to_owned(),
            rail_hold: None,
            buyer_fee: None,
        },
        OffsetDateTime::now_utc(),
        &AuctionPolicy::defaults(),
    )
    .await
    .expect("place_bid");
    apply(
        &mut tx,
        ever_now_plugin_auction::MANIFEST.id,
        ever_now_plugin_auction::MANIFEST.capabilities,
        &MoneyScope::launch_defaults(),
        &placed.effects,
    )
    .await
    .expect("apply the bid's effects");
    tx.commit().await.expect("commit");
    placed.response
}

/// One rank claim, through the same two steps.
async fn claim_and_apply(pool: &PgPool, ranker: &str, tag: &str, key: &str) -> serde_json::Value {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let claimed = place_claim(
        &mut tx,
        &ClaimRequest {
            seller: ranker.to_owned(),
            payer: ranker.to_owned(),
            tag: tag.to_owned(),
            locale: String::new(),
            market: "human".to_owned(),
            amount: usd(CLAIM_MINOR),
            idempotency_key: key.to_owned(),
            rail_ref: None,
        },
        OffsetDateTime::now_utc(),
        &RankPolicy::defaults(),
    )
    .await
    .expect("place_claim");
    apply(
        &mut tx,
        ever_now_plugin_ranks::MANIFEST.id,
        ever_now_plugin_ranks::MANIFEST.capabilities,
        &MoneyScope::launch_defaults(),
        &claimed.effects,
    )
    .await
    .expect("apply the claim's effects");
    tx.commit().await.expect("commit");
    claimed.response
}

/// **Auction first.** A rank claim whose caller key matches an earlier bid's charges nobody.
///
/// The claim's `Capture` and `Settle` both resolve to references the bid already claimed, so the
/// ledger hands back the bid's entries and the host counts them as applied. The board lists the
/// seller as having paid, and not one minor unit ever left them.
#[tokio::test]
async fn a_rank_claim_sharing_a_bids_key_never_charges_the_claimant() {
    let Some(pool) = pool().await else { return };
    let seller = unique("maria");
    let buyer = unique("ben");
    let ranker = unique("nadia");
    let key = unique("shared-key");
    list_seller(&pool, &seller, false).await;

    let won = bid_and_apply(&pool, &seller, &buyer, &key).await;
    assert_eq!(won["outcome"], "won", "the bid must win outright: {won}");
    assert_eq!(
        balance(&pool, &format!("seller:{seller}")).await,
        -BID_SELLER_NET_MINOR,
        "the bid must have booked its money — otherwise what follows proves nothing about the \
         claim"
    );

    let claimed = claim_and_apply(&pool, &ranker, &unique("design"), &key).await;
    assert_eq!(
        claimed["outcome"], "claimed",
        "the claim is accepted and the board updated: {claimed}"
    );

    assert_eq!(
        gross_movement(&pool, &format!("payable:{ranker}")).await,
        CLAIM_CHARGED_MINOR * 2,
        "the claim must capture {CLAIM_CHARGED_MINOR} from the claimant and discharge it again; \
         zero means the ledger handed back the bid's entries and the claimant was never charged"
    );
}

/// **Rank first.** A bid whose caller key matches an earlier claim leaves the seller unpaid.
///
/// The same collision, the other way round, and the loss lands on a different party: the buyer is
/// told they won a slot they must now be given, and the seller is owed nothing for it.
#[tokio::test]
async fn a_bid_sharing_a_rank_claims_key_never_pays_the_seller() {
    let Some(pool) = pool().await else { return };
    let seller = unique("sam");
    let buyer = unique("chidi");
    let ranker = unique("omar");
    let key = unique("shared-key");
    list_seller(&pool, &seller, false).await;

    let claimed = claim_and_apply(&pool, &ranker, &unique("writing"), &key).await;
    assert_eq!(claimed["outcome"], "claimed", "{claimed}");
    assert_eq!(
        gross_movement(&pool, &format!("payable:{ranker}")).await,
        CLAIM_CHARGED_MINOR * 2,
        "the claim must have booked its money — otherwise what follows proves nothing about the \
         bid"
    );

    let won = bid_and_apply(&pool, &seller, &buyer, &key).await;
    assert_eq!(
        won["outcome"], "won",
        "the buyer is told they own the slot: {won}"
    );

    assert_eq!(
        balance(&pool, &format!("seller:{seller}")).await,
        -BID_SELLER_NET_MINOR,
        "a won slot owes the seller their net; zero means the bid's capture and settle were both \
         answered with the rank claim's entries, and the seller must now give away an hour nobody \
         paid them for"
    );
    assert_eq!(
        gross_movement(&pool, &format!("payable:{buyer}")).await,
        BID_CHARGED_MINOR * 2,
        "and the buyer must have been charged for it"
    );
}

/// **The half-collision, which settles money nobody ever paid.**
///
/// An escrowed seller (D40) captures at the sale and settles at release, so the bid claims
/// `{key}:capture` and nothing else. A claim on the same key therefore loses its capture to the
/// bid but keeps its settle — the one reference the bid never took. The settle then allocates a
/// capture that, for this claimant, never happened: the platform is credited its rank revenue and
/// the claimant's liability account is left standing on the wrong side, asserting the claimant
/// owes Ever Now money.
#[tokio::test]
async fn an_escrowed_bid_lets_a_colliding_claim_settle_money_nobody_paid() {
    let Some(pool) = pool().await else { return };
    let seller = unique("priya");
    let buyer = unique("tom");
    let ranker = unique("lena");
    let key = unique("shared-key");
    list_seller(&pool, &seller, true).await;

    let won = bid_and_apply(&pool, &seller, &buyer, &key).await;
    assert_eq!(won["outcome"], "won", "{won}");
    assert_eq!(
        balance(&pool, &format!("payable:{buyer}")).await,
        -BID_CHARGED_MINOR,
        "an escrowed sale captures and does not settle, so the buyer obligation stands open — \
         otherwise this is not the half-collision it is named for"
    );

    claim_and_apply(&pool, &ranker, &unique("music"), &key).await;

    assert_eq!(
        balance(&pool, &format!("payable:{ranker}")).await,
        0,
        "capture and settle must leave the claimant's obligation square; a positive balance on a \
         liability account says the claimant owes Ever Now money, which is what remains when a settle \
         discharges a capture that was never posted for them"
    );
}

/// The control: the same two purchases under keys that differ, which must book in full.
///
/// Without it, the three failures above could be about this harness — a listing that never took,
/// a claim below the entry price — rather than about the collision.
#[tokio::test]
async fn the_same_two_purchases_under_distinct_keys_both_book_in_full() {
    let Some(pool) = pool().await else { return };
    let seller = unique("ines");
    let buyer = unique("dev");
    let ranker = unique("kai");
    list_seller(&pool, &seller, false).await;

    let won = bid_and_apply(&pool, &seller, &buyer, &unique("bid-key")).await;
    assert_eq!(won["outcome"], "won", "{won}");
    let claimed = claim_and_apply(&pool, &ranker, &unique("photo"), &unique("claim-key")).await;
    assert_eq!(claimed["outcome"], "claimed", "{claimed}");
    assert_eq!(claimed["charged_minor"], CLAIM_CHARGED_MINOR);

    assert_eq!(
        balance(&pool, &format!("seller:{seller}")).await,
        -BID_SELLER_NET_MINOR,
        "the seller is owed their net"
    );
    assert_eq!(
        gross_movement(&pool, &format!("payable:{buyer}")).await,
        BID_CHARGED_MINOR * 2,
        "the buyer was charged and discharged"
    );
    assert_eq!(
        gross_movement(&pool, &format!("payable:{ranker}")).await,
        CLAIM_CHARGED_MINOR * 2,
        "and so was the rank claimant"
    );
    assert_eq!(
        balance(&pool, &format!("payable:{ranker}")).await,
        0,
        "both claim legs posted, so the claimant's obligation is square"
    );
}

/// A stranger must not be able to wedge somebody else's auction shut by choosing a string.
///
/// The plugin qualifier the host adds separates plugins from each other, and stops there. Inside
/// the auction, one reference template was fed by two key spaces: the bidder's free-text
/// idempotency key, and the close's own `close:{auction_id}` — and auction ids travel the world on
/// `SLOT_WON`. So a bid keyed `close:{that id}` minted precisely the reference the close would
/// later need. Before the fingerprint check that was silent money reuse; after it, it became
/// worse — the close's capture refuses, and the worker closes and applies in ONE transaction, so
/// the auction aborted on every retry, permanently, for a third party.
///
/// The fix keeps everything a caller supplies under its own prefix. This test is the guard: it
/// fails against a build where the caller's key reaches the system's namespace.
///
/// The attacker BUYS SOMEWHERE ELSE, which is not incidental. Bidding into the victim's own open
/// round takes the hold lane (`:hold`) and could never meet the close's `:capture` — a test that
/// did that would pass with the guard removed and prove nothing. A
/// buy-now on any idle seller is a capture, and a capture is what the close needs.
#[tokio::test]
async fn a_chosen_key_cannot_collide_with_the_close_of_somebody_elses_auction() {
    let Some(pool) = pool().await else { return };
    let seller = unique("wedge-seller");
    list_seller(&pool, &seller, false).await;

    // Open the auction the way the product does — a buy-now sale rolls the next round — and take
    // the id from the state the page would read.
    bid_and_apply(&pool, &seller, &unique("opener"), &unique("open-key")).await;
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let market = ever_now_plugin_auction::service::market_state(
        &mut tx,
        &seller,
        OffsetDateTime::now_utc(),
        &AuctionPolicy::defaults(),
    )
    .await
    .expect("market state")
    .expect("the sale opened a round");
    tx.commit().await.expect("commit");
    let auction_id = market["auction"].as_str().expect("a round id").to_owned();

    // An innocent bid on the victim's round. Without a leader the close LAPSES and mints no
    // capture at all, so there would be nothing for the attacker's reference to collide with —
    // without this step the test would pass with the guard removed.
    bid_and_apply(&pool, &seller, &unique("innocent"), &unique("innocent-key")).await;

    // The attack: buy a DIFFERENT idle seller's slot — a buy-now, so it captures — using the key
    // the victim's close will derive its own capture from.
    let elsewhere = unique("wedge-bystander");
    list_seller(&pool, &elsewhere, false).await;
    bid_and_apply(
        &pool,
        &elsewhere,
        &unique("attacker"),
        &format!("close:{auction_id}"),
    )
    .await;

    // Now close it, exactly as the worker does. This is the assertion: closing still WORKS. The
    // close is decided by the database's clock alone (spec 033), so the round's
    // close is moved into the past rather than a future clock being handed in.
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "UPDATE p_auction.round SET scheduled_close = now() - interval '1 second' WHERE id = $1",
    )
    .bind(&auction_id)
    .execute(&mut *conn)
    .await
    .expect("make the close due");
    let mut tx = conn.begin().await.expect("begin");
    let closed = ever_now_plugin_auction::service::close_due(&mut tx, &seller, Some(&auction_id))
        .await
        .expect("close_due must not fail because a bidder chose a string")
        .into_placed();
    if let Some(placed) = closed {
        apply(
            &mut tx,
            ever_now_plugin_auction::MANIFEST.id,
            ever_now_plugin_auction::MANIFEST.capabilities,
            &MoneyScope::launch_defaults(),
            &placed.effects,
        )
        .await
        .expect("the close's money must post, not collide with the attacker's bid");
    }
    tx.commit().await.expect("commit");

    // The control: the seller was actually paid, so the close did real work rather than being a
    // no-op that trivially cannot collide.
    assert!(
        balance(&pool, &format!("seller:{seller}")).await < 0,
        "the close settled money to the seller (a liability credit is negative)"
    );
}

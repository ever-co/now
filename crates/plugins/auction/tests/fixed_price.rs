// SPDX-License-Identifier: Apache-2.0
//! Fixed-price listings against real Postgres and the real money path (spec 037; D122).
//!
//! Every acceptance row the auction plugin owns, each beside the control that proves the check can
//! fail: the ratchet skip (A2), the frozen quote (A3), the lanes (A6, and the 100-iteration race of
//! US3.3), idempotency (A10) and the D115 money of a ten-hour block (A1), booked through the host
//! into the ledger the way the API books it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    clippy::too_many_lines,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use ever_now_core::{Currency, EverNowError, Money};
use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_api::{Effect, MigrationSet};
use ever_now_plugin_auction::engine::{self, AuctionPolicy, BidRequest};
use ever_now_plugin_auction::fixed::{BillingMode, HourOffer, ListingMode, Offer, Pricing};
use ever_now_plugin_auction::pool::Settlement;
use ever_now_plugin_auction::service::{self, FrozenQuote, Purchase, Timing};
use ever_now_plugin_auction::{MANIFEST, MIGRATIONS, store};
use ever_now_plugin_host::{MoneyScope, apply};
use sqlx::{Acquire, PgPool, Row};
use time::{Duration, OffsetDateTime};

const USD: Currency = Currency::Usd;

fn usd(minor: i64) -> Money {
    Money::from_minor(minor, USD)
}

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — the fixed-price money \
             path cannot be proved without real Postgres"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 16).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    apply_migrations(
        &pool,
        &MigrationSet {
            schema: "p_auction",
            migrations: MIGRATIONS,
        },
    )
    .await
    .expect("auction migrations");
    Some(pool)
}

/// A clock for freshness across runs and a counter for distinctness within one — side by side,
/// never summed (see `rounds.rs`).
fn unique(label: &str) -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{label}-{nanos}-{seq}")
}

async fn ledger_balance(pool: &PgPool, account: &str) -> i64 {
    sqlx::query(
        "SELECT COALESCE(SUM(p.amount_minor), 0)::bigint AS total
         FROM ledger_posting p JOIN ledger_account a ON a.id = p.account_id
         WHERE a.key = $1",
    )
    .bind(account)
    .fetch_one(pool)
    .await
    .expect("balance query")
    .try_get("total")
    .expect("total column")
}

/// A fixed-price listing: `list_minor` an hour, `block` long, with `offers` as `(hours, bps)`.
async fn list_fixed(
    pool: &PgPool,
    seller: &str,
    list_minor: i64,
    block: Duration,
    offers: &[(i32, i32)],
    billing_mode: Option<BillingMode>,
) {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    store::upsert_listing(&mut tx, seller, block, usd(2_900), Duration::ZERO, false)
        .await
        .expect("listing");
    // A listing that has sold nothing for a minute: its queue tail (the database's clock at
    // creation) is then behind the test's clock, whatever the skew between the two machines, so
    // "free now" means the same thing on every lane.
    sqlx::query(
        "UPDATE p_auction.listing SET queue_until = now() - interval '1 minute' WHERE seller = $1",
    )
    .bind(seller)
    .execute(&mut *tx)
    .await
    .expect("an idle queue");
    store::set_pricing(
        &mut tx,
        seller,
        &Pricing {
            mode: ListingMode::FixedPrice,
            list_price: Some(usd(list_minor)),
            offers: offers
                .iter()
                .map(|(hours, discount_bps)| HourOffer {
                    hours: *hours,
                    discount_bps: *discount_bps,
                })
                .collect(),
            billing_mode,
        },
    )
    .await
    .expect("pricing");
    tx.commit().await.expect("commit");
}

/// One purchase the way the API runs it: lock, decide, persist, apply through the host, commit.
async fn purchase(
    pool: &PgPool,
    seller: &str,
    buyer: &str,
    offer: Offer,
    key: &str,
    concurrency: i32,
    frozen: Option<FrozenQuote>,
) -> Result<service::Placed, EverNowError> {
    purchase_at(
        pool,
        seller,
        buyer,
        (offer, key),
        concurrency,
        frozen,
        OffsetDateTime::now_utc(),
    )
    .await
}

/// [`purchase`] at a given instant — what "three buyers checking out at once" means exactly.
async fn purchase_at(
    pool: &PgPool,
    seller: &str,
    buyer: &str,
    (offer, key): (Offer, &str),
    concurrency: i32,
    frozen: Option<FrozenQuote>,
    now: OffsetDateTime,
) -> Result<service::Placed, EverNowError> {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let placed = service::place_purchase(
        &mut tx,
        seller,
        &Purchase {
            buyer: buyer.to_owned(),
            offer,
            idempotency_key: key.to_owned(),
            rail_hold: None,
            frozen,
        },
        now,
        &AuctionPolicy::defaults(),
        service::SellerFacts {
            concurrency,
            workspace: None,
        },
    )
    .await?;
    apply(
        &mut tx,
        MANIFEST.id,
        MANIFEST.capabilities,
        &MoneyScope::launch_defaults(),
        &placed.effects,
    )
    .await
    .expect("apply effects");
    tx.commit().await.expect("commit");
    Ok(placed)
}

async fn listing(pool: &PgPool, seller: &str) -> store::ListingRow {
    let mut conn = pool.acquire().await.expect("connection");
    store::read_listing(&mut conn, seller)
        .await
        .expect("read")
        .expect("listed")
}

fn start_of(response: &serde_json::Value) -> OffsetDateTime {
    OffsetDateTime::parse(
        response["slot"]["start"].as_str().expect("a start"),
        &time::format_description::well_known::Rfc3339,
    )
    .expect("an RFC 3339 start")
}

fn end_of(response: &serde_json::Value) -> OffsetDateTime {
    OffsetDateTime::parse(
        response["slot"]["end"].as_str().expect("an end"),
        &time::format_description::well_known::Rfc3339,
    )
    .expect("an RFC 3339 end")
}

/// Two instants that are one to Postgres, which stores microseconds: a response carries the clock's
/// full precision, and the next sale starts at the tail the database kept.
fn same_instant(a: OffsetDateTime, b: OffsetDateTime) -> bool {
    (a - b).abs() < Duration::microseconds(1)
}

/// Pairs of sales of `seller` that share a lane and overlap in time — the invariant FR-015 and
/// US3.3 state: there must be none, ever.
async fn overlapping_on_a_lane(pool: &PgPool, seller: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM p_auction.slot a JOIN p_auction.slot b
            ON a.seller = b.seller AND a.lane = b.lane AND a.id < b.id
           AND tstzrange(a.start_at, a.end_at) && tstzrange(b.start_at, b.end_at)
         WHERE a.seller = $1",
    )
    .bind(seller)
    .fetch_one(pool)
    .await
    .expect("overlap query")
}

/// A1 (US2.1–US2.3): $29/h × 10 h at 0 % is a $290.00 price, a $14.50 buyer fee and a $304.50
/// capture for a buyer with no purchases this month; the seller's first $1,000 is charged 10 %, so
/// the seller fee is $29.00 and the seller is owed $261.00, and the books balance (D115). The
/// control: the same ten hours at 10 % off is $261.00, a $13.05 fee and $274.05.
#[tokio::test]
async fn a1_a_ten_hour_block_is_charged_its_quote_and_booked_by_the_fee_schedule() {
    let Some(pool) = pool().await else { return };
    let seller = unique("ninja");
    let buyer = unique("buyer");
    list_fixed(
        &pool,
        &seller,
        2_900,
        Duration::hours(1),
        &[(10, 0), (20, 0), (40, 0)],
        None,
    )
    .await;

    let sold = purchase(
        &pool,
        &seller,
        &buyer,
        Offer::Hours(10),
        &unique("k"),
        1,
        None,
    )
    .await
    .expect("purchase");
    let response = &sold.response;
    assert_eq!(response["outcome"], "won", "{response}");
    assert_eq!(response["list_price_minor"], 2_900);
    assert_eq!(response["hours"], 10);
    assert_eq!(response["discount_bps"], 0);
    assert_eq!(response["price_minor"], 29_000);
    assert_eq!(response["buyer_fee_minor"], 1_450);
    assert_eq!(
        response["charged_minor"], 30_450,
        "the capture is exactly $304.50"
    );
    assert_eq!(end_of(response) - start_of(response), Duration::hours(10));
    assert!(
        response["block_is_what_you_bought"]
            .as_str()
            .is_some_and(|line| line.contains("the block is what you bought")),
        "D89's line rides the answer (FR-014): {response}"
    );
    // ONE capture of the quoted total, then the settle — no new money command.
    let captures: Vec<_> = sold
        .effects
        .as_slice()
        .iter()
        .filter_map(|effect| match effect {
            Effect::Money(ever_now_core::MoneyCommand::Capture { amount, .. }) => Some(*amount),
            _ => None,
        })
        .collect();
    assert_eq!(captures, vec![usd(30_450)]);

    // The books (D115): the seller fee is fixed at settlement, 10 % of $290.00.
    assert_eq!(
        ledger_balance(&pool, &format!("seller:{seller}")).await,
        -26_100,
        "the seller is owed $290.00 − $29.00"
    );
    assert_eq!(
        ledger_balance(&pool, &format!("payable:{buyer}")).await,
        0,
        "the buyer's obligation is discharged by the settle"
    );

    // The control: ten hours at 10 % off.
    let discounted = unique("ninja");
    list_fixed(
        &pool,
        &discounted,
        2_900,
        Duration::hours(1),
        &[(10, 1_000)],
        None,
    )
    .await;
    let control = purchase(
        &pool,
        &discounted,
        &unique("buyer"),
        Offer::Hours(10),
        &unique("k"),
        1,
        None,
    )
    .await
    .expect("purchase")
    .response;
    assert_eq!(control["price_minor"], 26_100);
    assert_eq!(control["buyer_fee_minor"], 1_305);
    assert_eq!(
        control["charged_minor"], 27_405,
        "the control captures $274.05"
    );
    assert_eq!(
        ledger_balance(&pool, &format!("seller:{discounted}")).await,
        -23_490,
        "10 % of $261.00 is $26.10, so $234.90 is owed"
    );
}

/// A2 (US2.4, FR-004, D122): a fixed-price sale leaves the list price, the floor and a pending
/// reset exactly where they were. The control: an auction buy-now at $35 over a $29 floor
/// ratchets the floor to $35 (D9), on the same code path.
#[tokio::test]
async fn a2_a_fixed_price_sale_moves_no_price_and_an_auction_sale_still_ratchets() {
    let Some(pool) = pool().await else { return };
    let seller = unique("fixed");
    list_fixed(&pool, &seller, 2_900, Duration::hours(1), &[(10, 0)], None).await;
    {
        let mut conn = pool.acquire().await.expect("connection");
        store::reset_floor(&mut conn, &seller, usd(3_100))
            .await
            .expect("a pending reset");
    }
    let before = listing(&pool, &seller).await;
    purchase(
        &pool,
        &seller,
        &unique("buyer"),
        Offer::Hours(10),
        &unique("k"),
        1,
        None,
    )
    .await
    .expect("purchase");
    purchase(
        &pool,
        &seller,
        &unique("buyer"),
        Offer::Block,
        &unique("k"),
        1,
        None,
    )
    .await
    .expect("purchase");
    let after = listing(&pool, &seller).await;
    assert_eq!(after.floor, before.floor, "the floor is not ratcheted");
    assert_eq!(
        after.pending_floor,
        Some(usd(3_100)),
        "the reset still waits"
    );
    assert_eq!(
        after.pricing, before.pricing,
        "the list price and offers stand"
    );
    assert!(after.queue_until > before.queue_until, "the queue did move");

    // The control: the auction lane, unchanged.
    let auction = unique("auction");
    {
        let mut conn = pool.acquire().await.expect("connection");
        store::upsert_listing(
            &mut conn,
            &auction,
            Duration::hours(1),
            usd(2_900),
            Duration::ZERO,
            false,
        )
        .await
        .expect("listing");
    }
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let placed = service::place_bid(
        &mut tx,
        &auction,
        &BidRequest {
            bidder: unique("bidder"),
            amount: usd(3_500),
            idempotency_key: unique("k"),
            rail_hold: None,
            buyer_fee: None,
        },
        OffsetDateTime::now_utc(),
        &AuctionPolicy::defaults(),
    )
    .await
    .expect("buy-now");
    assert_eq!(placed.response["outcome"], "won");
    tx.commit().await.expect("commit");
    assert_eq!(
        listing(&pool, &auction).await.floor,
        usd(3_500),
        "the auction control ratchets to the winning bid"
    );
}

/// A3 (US2.5, FR-010): a checkout's frozen quote is charged even after the seller edits the
/// discount. The control: a purchase priced after the edit gets the new price.
#[tokio::test]
async fn a3_a_frozen_quote_is_charged_after_a_discount_edit_and_a_new_one_is_not() {
    let Some(pool) = pool().await else { return };
    let seller = unique("edit");
    list_fixed(&pool, &seller, 2_900, Duration::hours(1), &[(10, 0)], None).await;
    // The quote as the checkout froze it: the offer as priced now, the starter fee.
    let quoted = service::priced_offer(&listing(&pool, &seller).await, Offer::Hours(10))
        .expect("arithmetic")
        .expect("priced");
    let frozen = FrozenQuote {
        offer: quoted,
        buyer_fee: AuctionPolicy::defaults()
            .buyer_fee
            .fee(quoted.price, 0)
            .expect("fee"),
        settlement: Settlement::Block,
    };
    // The seller then gives 10 % off.
    list_fixed(
        &pool,
        &seller,
        2_900,
        Duration::hours(1),
        &[(10, 1_000)],
        None,
    )
    .await;

    let charged = purchase(
        &pool,
        &seller,
        &unique("buyer"),
        Offer::Hours(10),
        &unique("k"),
        1,
        Some(frozen),
    )
    .await
    .expect("purchase")
    .response;
    assert_eq!(
        charged["price_minor"], 29_000,
        "the quoted price, not today's"
    );
    assert_eq!(charged["charged_minor"], 30_450);

    let fresh = purchase(
        &pool,
        &seller,
        &unique("buyer"),
        Offer::Hours(10),
        &unique("k"),
        1,
        None,
    )
    .await
    .expect("purchase")
    .response;
    assert_eq!(
        fresh["price_minor"], 26_100,
        "the control gets the new price"
    );
    assert_eq!(fresh["charged_minor"], 27_405);
}

/// A6 (US3.1, FR-016): on concurrency 3, three buyers checking out at once all start at the
/// earliest start, one per lane — and a fourth is given the end of the earliest lane. The control
/// (US3.2): on concurrency 1 the same three queue serially, exactly as today.
#[tokio::test]
async fn a6_three_racers_share_one_start_on_three_lanes_and_one_lane_queues() {
    let Some(pool) = pool().await else { return };
    let seller = unique("agent");
    list_fixed(&pool, &seller, 2_900, Duration::hours(1), &[], None).await;

    // "At once": three checkouts at one instant, each in its own transaction on its own connection.
    let now = OffsetDateTime::now_utc();
    let racers: Vec<_> = (0..3)
        .map(|_| {
            let pool = pool.clone();
            let seller = seller.clone();
            tokio::spawn(async move {
                purchase_at(
                    &pool,
                    &seller,
                    &unique("buyer"),
                    (Offer::Block, &unique("k")),
                    3,
                    None,
                    now,
                )
                .await
                .expect("purchase")
                .response
            })
        })
        .collect();
    let mut sold = Vec::new();
    for racer in racers {
        sold.push(racer.await.expect("racer"));
    }
    let starts: std::collections::BTreeSet<_> = sold.iter().map(start_of).collect();
    let lanes: std::collections::BTreeSet<_> = sold
        .iter()
        .map(|sale| sale["lane"].as_i64().expect("a lane"))
        .collect();
    assert_eq!(starts.len(), 1, "three lanes, one start: {sold:?}");
    assert_eq!(lanes, [0, 1, 2].into_iter().collect());
    let fourth = purchase_at(
        &pool,
        &seller,
        &unique("buyer"),
        (Offer::Block, &unique("k")),
        3,
        None,
        now,
    )
    .await
    .expect("purchase")
    .response;
    let first_end = sold.iter().map(end_of).min().expect("three sales");
    assert!(
        same_instant(start_of(&fourth), first_end),
        "the fourth starts where the earliest lane ends: {fourth} / {first_end}"
    );
    assert_eq!(overlapping_on_a_lane(&pool, &seller).await, 0);

    // The control: one lane, the serial queue.
    let serial = unique("person");
    list_fixed(&pool, &serial, 2_900, Duration::hours(1), &[], None).await;
    let racers: Vec<_> = (0..3)
        .map(|_| {
            let pool = pool.clone();
            let serial = serial.clone();
            tokio::spawn(async move {
                purchase_at(
                    &pool,
                    &serial,
                    &unique("buyer"),
                    (Offer::Block, &unique("k")),
                    1,
                    None,
                    now,
                )
                .await
                .expect("purchase")
                .response
            })
        })
        .collect();
    let mut queued = Vec::new();
    for racer in racers {
        queued.push(racer.await.expect("racer"));
    }
    queued.sort_by_key(start_of);
    assert!(queued.iter().all(|sale| sale["lane"] == 0));
    assert!(same_instant(start_of(&queued[1]), end_of(&queued[0])));
    assert!(same_instant(start_of(&queued[2]), end_of(&queued[1])));
}

/// US3.3 (FR-015): two buyers racing for the LAST free lane get different starts, and no lane ever
/// holds two overlapping sales — 100 times over, on real Postgres, each race between two
/// transactions on two connections. The control inside every iteration: the lane that was taken
/// first really is the one the race is for (lane 0 is busy, lane 1 is free).
///
/// Two worker threads and a barrier, so the two purchases really are in flight at once (on
/// the current-thread runtime they mostly run one after the other).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn us3_3_two_buyers_racing_for_the_last_lane_never_overlap_in_100_runs() {
    let Some(pool) = pool().await else { return };
    let mut sellers = Vec::new();
    for _ in 0..100 {
        let seller = unique("race");
        list_fixed(&pool, &seller, 2_900, Duration::hours(1), &[], None).await;
        // Lane 0 busy for an hour: lane 1 is the last free lane.
        let first = purchase(
            &pool,
            &seller,
            &unique("buyer"),
            Offer::Block,
            &unique("k"),
            2,
            None,
        )
        .await
        .expect("purchase")
        .response;
        assert_eq!(first["lane"], 0);
        let gate = std::sync::Arc::new(tokio::sync::Barrier::new(2));
        let racers: Vec<_> = (0..2)
            .map(|_| {
                let pool = pool.clone();
                let seller = seller.clone();
                let gate = std::sync::Arc::clone(&gate);
                tokio::spawn(async move {
                    gate.wait().await;
                    purchase(
                        &pool,
                        &seller,
                        &unique("buyer"),
                        Offer::Block,
                        &unique("k"),
                        2,
                        None,
                    )
                    .await
                    .expect("purchase")
                    .response
                })
            })
            .collect();
        let mut raced = Vec::new();
        for racer in racers {
            raced.push(racer.await.expect("racer"));
        }
        // On one lane the later sale starts a whole block after the earlier: different starts
        // alone prove nothing, as two unlocked racers differ by microseconds of clock.
        if raced[0]["lane"] == raced[1]["lane"] {
            let gap = (start_of(&raced[0]) - start_of(&raced[1])).abs();
            assert!(
                gap >= Duration::hours(1),
                "two racers on one lane overlap: {raced:?}"
            );
        }
        assert_eq!(overlapping_on_a_lane(&pool, &seller).await, 0, "{raced:?}");
        sellers.push(seller);
    }
    // And over every race at once: three sales each, none overlapping on any lane.
    let total: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM p_auction.slot a JOIN p_auction.slot b
            ON a.seller = b.seller AND a.lane = b.lane AND a.id < b.id
           AND tstzrange(a.start_at, a.end_at) && tstzrange(b.start_at, b.end_at)
         WHERE a.seller = ANY($1)",
    )
    .bind(&sellers)
    .fetch_one(&pool)
    .await
    .expect("overlap query");
    assert_eq!(total, 0);
    let sold: i64 =
        sqlx::query_scalar("SELECT count(*) FROM p_auction.slot WHERE seller = ANY($1)")
            .bind(&sellers)
            .fetch_one(&pool)
            .await
            .expect("count");
    assert_eq!(sold, 300, "every race sold both racers");
}

/// A10 (FR-015): the same key with the same body returns the same sale and moves no money again;
/// the same key with a different body is refused as `idempotency_mismatch` — and nothing is sold.
#[tokio::test]
async fn a10_a_replay_returns_the_same_sale_and_a_different_body_is_refused() {
    let Some(pool) = pool().await else { return };
    let seller = unique("replay");
    let buyer = unique("buyer");
    let key = unique("k");
    list_fixed(&pool, &seller, 2_900, Duration::hours(1), &[(10, 0)], None).await;
    let first = purchase(&pool, &seller, &buyer, Offer::Hours(10), &key, 1, None)
        .await
        .expect("purchase");
    let owed = ledger_balance(&pool, &format!("seller:{seller}")).await;
    let again = purchase(&pool, &seller, &buyer, Offer::Hours(10), &key, 1, None)
        .await
        .expect("replay");
    assert_eq!(
        again.response, first.response,
        "the stored answer, verbatim"
    );
    assert!(again.effects.is_empty(), "a replay moves nothing");
    assert_eq!(
        ledger_balance(&pool, &format!("seller:{seller}")).await,
        owed
    );

    let different = purchase(&pool, &seller, &buyer, Offer::Block, &key, 1, None)
        .await
        .expect_err("a different body under the same key");
    assert!(
        different.to_string().contains("idempotency_mismatch"),
        "{different}"
    );
    let slots: i64 = sqlx::query_scalar("SELECT count(*) FROM p_auction.slot WHERE seller = $1")
        .bind(&seller)
        .fetch_one(&pool)
        .await
        .expect("count");
    assert_eq!(slots, 1, "one sale, however many times it was asked for");
}

/// FR-005 / OP-037-4: a fixed-price listing takes no bid and opens no round, and an auction listing
/// takes no purchase. Each refusal claims no key and writes nothing. The control: the same bid on
/// an auction listing is a sale.
#[tokio::test]
async fn bids_and_purchases_each_stay_on_their_own_listings() {
    let Some(pool) = pool().await else { return };
    let fixed = unique("fixed");
    list_fixed(&pool, &fixed, 2_900, Duration::hours(1), &[], None).await;
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let bid = service::place_bid(
        &mut tx,
        &fixed,
        &BidRequest {
            bidder: unique("bidder"),
            amount: usd(9_900),
            idempotency_key: unique("k"),
            rail_hold: None,
            buyer_fee: None,
        },
        OffsetDateTime::now_utc(),
        &AuctionPolicy::defaults(),
    )
    .await
    .expect("decided");
    assert_eq!(bid.response["outcome"], "rejected");
    assert_eq!(bid.response["reason"], service::FIXED_PRICE_NOT_BID);
    assert!(bid.effects.is_empty());
    tx.rollback().await.expect("rollback");

    let auction = unique("auction");
    store::upsert_listing(
        &mut conn,
        &auction,
        Duration::hours(1),
        usd(2_900),
        Duration::ZERO,
        false,
    )
    .await
    .expect("listing");
    drop(conn);
    let refused = purchase(
        &pool,
        &auction,
        &unique("buyer"),
        Offer::Block,
        &unique("k"),
        1,
        None,
    )
    .await
    .expect("decided");
    assert_eq!(refused.response["outcome"], "rejected");
    assert_eq!(refused.response["reason"], service::AUCTION_NOT_PURCHASE);
    assert!(refused.effects.is_empty());
}

/// FR-005, FR-013, FR-014: a fixed-price sale is a buy-now's money — capture, settle, transfer —
/// with no close job and no round after it; a stale close job finds nothing to close. Its
/// `time.slot_won` carries the four v2 fields an auction sale leaves `null` (the control).
#[tokio::test]
async fn a_purchase_opens_no_round_and_its_sale_event_names_its_price() {
    let Some(pool) = pool().await else { return };
    let seller = unique("team");
    list_fixed(
        &pool,
        &seller,
        8_500,
        Duration::hours(1),
        &[(20, 500)],
        Some(BillingMode::TeamRate),
    )
    .await;
    let sold = purchase(
        &pool,
        &seller,
        &unique("buyer"),
        Offer::Hours(20),
        &unique("k"),
        1,
        None,
    )
    .await
    .expect("purchase");
    // US4.1: 20 × $85 less 5 % is $1,615.00, plus the buyer fee.
    assert_eq!(sold.response["price_minor"], 161_500);
    assert_eq!(sold.response["billing_mode"], "team_rate");
    let kinds: Vec<String> = sold
        .effects
        .as_slice()
        .iter()
        .filter_map(|effect| match effect {
            Effect::Job(job) => Some(job.kind.clone()),
            _ => None,
        })
        .collect();
    assert!(
        kinds.contains(&engine::TRANSFER_JOB.to_owned()),
        "{kinds:?}"
    );
    assert!(
        !kinds.contains(&engine::CLOSE_JOB.to_owned()),
        "a fixed-price sale schedules no auction close: {kinds:?}"
    );
    let event = sold
        .effects
        .as_slice()
        .iter()
        .find_map(|effect| match effect {
            Effect::Event(event) if event.event_type == engine::SLOT_WON => {
                Some(event.data.clone())
            }
            _ => None,
        })
        .expect("a sale event");
    assert_eq!(event["sale_type"], "buy_now");
    assert_eq!(event["price"]["list_price_minor"], 8_500);
    assert_eq!(event["price"]["discount_bps"], 500);
    assert_eq!(event["block_hours"], 20);
    assert_eq!(event["billing_mode"], "team_rate");
    assert_eq!(event["settlement"], "block");
    assert!(event["slot_id"].is_string());

    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let held = store::lock_listing(&mut tx, &seller)
        .await
        .expect("lock")
        .expect("listed");
    assert!(
        store::open_round(&mut tx, &held)
            .await
            .expect("round read")
            .is_none(),
        "no round opens on a fixed-price listing"
    );
    let stale = service::close_due(&mut tx, &seller, None)
        .await
        .expect("close job");
    assert!(matches!(stale, Timing::Never), "{stale:?}");
    tx.rollback().await.expect("rollback");

    // The control: an auction buy-now publishes the four fields as null.
    let auction = unique("auction");
    store::upsert_listing(
        &mut conn,
        &auction,
        Duration::hours(1),
        usd(2_900),
        Duration::ZERO,
        false,
    )
    .await
    .expect("listing");
    let mut tx = conn.begin().await.expect("begin");
    let placed = service::place_bid(
        &mut tx,
        &auction,
        &BidRequest {
            bidder: unique("bidder"),
            amount: usd(2_900),
            idempotency_key: unique("k"),
            rail_hold: None,
            buyer_fee: None,
        },
        OffsetDateTime::now_utc(),
        &AuctionPolicy::defaults(),
    )
    .await
    .expect("buy-now");
    tx.rollback().await.expect("rollback");
    let event = placed
        .effects
        .as_slice()
        .iter()
        .find_map(|effect| match effect {
            Effect::Event(event) if event.event_type == engine::SLOT_WON => {
                Some(event.data.clone())
            }
            _ => None,
        })
        .expect("a sale event");
    for field in ["block_hours", "billing_mode"] {
        assert!(event[field].is_null(), "{field}: {event}");
    }
    assert!(event["price"]["list_price_minor"].is_null());
    assert!(event["price"]["discount_bps"].is_null());
}

/// FR-001: a listing written as it always was reads as an auction — the mode's default, no list
/// price, no offers, no billing mode, no lane row — and its market read is unchanged.
#[tokio::test]
async fn an_existing_listing_is_an_auction_byte_for_byte() {
    let Some(pool) = pool().await else { return };
    let seller = unique("legacy");
    let mut conn = pool.acquire().await.expect("connection");
    store::upsert_listing(
        &mut conn,
        &seller,
        Duration::hours(1),
        usd(6_000),
        Duration::ZERO,
        false,
    )
    .await
    .expect("listing");
    let row = sqlx::query(
        "SELECT mode, list_price_minor, billing_mode FROM p_auction.listing WHERE seller = $1",
    )
    .bind(&seller)
    .fetch_one(&mut *conn)
    .await
    .expect("row");
    assert_eq!(row.get::<String, _>("mode"), "auction");
    assert_eq!(row.get::<Option<i64>, _>("list_price_minor"), None);
    assert_eq!(row.get::<Option<String>, _>("billing_mode"), None);
    let listed = store::read_listing(&mut conn, &seller)
        .await
        .expect("read")
        .expect("listed");
    assert_eq!(listed.pricing, Pricing::auction());
    let mut tx = conn.begin().await.expect("begin");
    let market = service::market_state(
        &mut tx,
        &seller,
        OffsetDateTime::now_utc(),
        &AuctionPolicy::defaults(),
    )
    .await
    .expect("market")
    .expect("listed");
    assert_eq!(market["mode"], "buy_now");
    assert!(market.get("offers").is_none(), "{market}");
    assert!(market.get("list_price_minor").is_none(), "{market}");
    tx.rollback().await.expect("rollback");

    // The schema refuses a fixed price with no price (FR-001's CHECK), whatever a caller sends.
    let refused = sqlx::query(
        "UPDATE p_auction.listing SET mode = 'fixed_price', list_price_minor = NULL WHERE seller = $1",
    )
    .bind(&seller)
    .execute(&mut *conn)
    .await;
    assert!(refused.is_err(), "a fixed price needs its price");
}

/// FR-025: the market read of a fixed-price listing states the list price, every offer with its
/// total and what it would charge, and the next start on the earliest of the lanes handed in. A
/// paused listing greys every offer with "not selling right now" (D43).
#[tokio::test]
async fn the_market_read_shows_the_list_price_offers_and_next_start() {
    let Some(pool) = pool().await else { return };
    let seller = unique("market");
    list_fixed(
        &pool,
        &seller,
        2_900,
        Duration::hours(1),
        &[(10, 0), (20, 0), (40, 0)],
        None,
    )
    .await;
    // Lane 0 busy for an hour.
    purchase(
        &pool,
        &seller,
        &unique("buyer"),
        Offer::Block,
        &unique("k"),
        2,
        None,
    )
    .await
    .expect("purchase");
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let one = service::market_state_with(&mut tx, &seller, now, &AuctionPolicy::defaults(), 1)
        .await
        .expect("market")
        .expect("listed");
    let two = service::market_state_with(&mut tx, &seller, now, &AuctionPolicy::defaults(), 2)
        .await
        .expect("market")
        .expect("listed");
    tx.rollback().await.expect("rollback");
    assert_eq!(one["mode"], "fixed_price");
    assert_eq!(one["list_price_minor"], 2_900);
    let totals: Vec<i64> = one["offers"]
        .as_array()
        .expect("offers")
        .iter()
        .map(|offer| offer["price_minor"].as_i64().expect("a price"))
        .collect();
    // The one-block offer first, then $290, $580 and $1,160 (US1.1).
    assert_eq!(totals, vec![2_900, 29_000, 58_000, 116_000]);
    assert_eq!(one["offers"][1]["charged_at_price_minor"], 30_450);
    assert!(
        start_of(&two) < start_of(&one),
        "a free second lane starts sooner than the busy first: {one} / {two}"
    );

    store::set_paused(&mut conn, &seller, true)
        .await
        .expect("pause");
    let mut tx = conn.begin().await.expect("begin");
    let paused = service::market_state_with(&mut tx, &seller, now, &AuctionPolicy::defaults(), 2)
        .await
        .expect("market")
        .expect("listed");
    tx.rollback().await.expect("rollback");
    assert_eq!(paused["mode"], "paused");
    assert!(
        paused["offers"]
            .as_array()
            .expect("offers")
            .iter()
            .all(|offer| offer["available"] == false && offer["reason"] == "not selling right now")
    );
    drop(conn);
    let refused = purchase(
        &pool,
        &seller,
        &unique("buyer"),
        Offer::Block,
        &unique("k"),
        2,
        None,
    )
    .await
    .expect("decided");
    assert_eq!(
        refused.response["outcome"], "rejected",
        "no checkout while paused"
    );
}

/// A block that will not be given — its capture declined (void, spec 033 FR-011) or cancelled
/// before its start — gives its hour back to the seller's queue when it is the tail of its lane. A block in the middle of the queue keeps its place, because moving
/// the blocks after it would move times already promised.
#[tokio::test]
async fn a_block_that_will_not_be_given_hands_its_hour_back_when_it_is_the_tail() {
    let Some(pool) = pool().await else { return };
    let seller = unique("tail");
    list_fixed(&pool, &seller, 2_900, Duration::hours(1), &[], None).await;

    let first = purchase(
        &pool,
        &seller,
        &unique("b1"),
        Offer::Block,
        &unique("k"),
        1,
        None,
    )
    .await
    .expect("first");
    let second = purchase(
        &pool,
        &seller,
        &unique("b2"),
        Offer::Block,
        &unique("k"),
        1,
        None,
    )
    .await
    .expect("second");
    let first_slot = first.response["slot_id"]
        .as_str()
        .expect("a slot")
        .to_owned();
    let second_slot = second.response["slot_id"]
        .as_str()
        .expect("a slot")
        .to_owned();
    assert!(same_instant(
        listing(&pool, &seller).await.queue_until,
        end_of(&second.response)
    ));

    let mut conn = pool.acquire().await.expect("connection");
    // The first block is not the tail: it keeps its place, and so does the tail.
    sqlx::query("UPDATE p_auction.slot SET release_state = 'void' WHERE id = $1")
        .bind(&first_slot)
        .execute(&mut *conn)
        .await
        .expect("void the first");
    assert!(
        !store::give_back_queue_time(&mut conn, &first_slot)
            .await
            .expect("give back")
    );
    assert!(same_instant(
        listing(&pool, &seller).await.queue_until,
        end_of(&second.response)
    ));

    // The tail is: with the first void too, nothing stands on the lane, so the tail goes back
    // past both, to no later than now.
    sqlx::query("UPDATE p_auction.slot SET release_state = 'refunded' WHERE id = $1")
        .bind(&second_slot)
        .execute(&mut *conn)
        .await
        .expect("cancel the second");
    assert!(
        store::give_back_queue_time(&mut conn, &second_slot)
            .await
            .expect("give back")
    );
    drop(conn);
    let tail = listing(&pool, &seller).await.queue_until;
    assert!(
        tail < start_of(&second.response),
        "the tail moved back past the void first block too: {tail}"
    );
    // The control: the next purchase starts before the cancelled second block would have, so both
    // hours came back.
    let third = purchase(
        &pool,
        &seller,
        &unique("b3"),
        Offer::Block,
        &unique("k"),
        1,
        None,
    )
    .await
    .expect("third");
    assert!(start_of(&third.response) < start_of(&second.response));
}

/// The case with two blocks: an earlier block still stands and the tail block is voided, so the
/// tail goes back to the standing block's end, not to "now" and not past it.
#[tokio::test]
async fn a_voided_tail_hands_its_hour_back_to_the_end_of_the_block_still_standing() {
    let Some(pool) = pool().await else { return };
    let seller = unique("tail2");
    list_fixed(&pool, &seller, 2_900, Duration::hours(1), &[], None).await;

    let standing = purchase(
        &pool,
        &seller,
        &unique("b1"),
        Offer::Block,
        &unique("k"),
        1,
        None,
    )
    .await
    .expect("standing");
    let refused = purchase(
        &pool,
        &seller,
        &unique("b2"),
        Offer::Block,
        &unique("k"),
        1,
        None,
    )
    .await
    .expect("refused");
    let refused_slot = refused.response["slot_id"]
        .as_str()
        .expect("a slot")
        .to_owned();

    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query("UPDATE p_auction.slot SET release_state = 'void' WHERE id = $1")
        .bind(&refused_slot)
        .execute(&mut *conn)
        .await
        .expect("void the tail");
    assert!(
        store::give_back_queue_time(&mut conn, &refused_slot)
            .await
            .expect("give back")
    );
    drop(conn);

    assert!(same_instant(
        listing(&pool, &seller).await.queue_until,
        end_of(&standing.response)
    ));
    let next = purchase(
        &pool,
        &seller,
        &unique("b3"),
        Offer::Block,
        &unique("k"),
        1,
        None,
    )
    .await
    .expect("next");
    assert!(
        same_instant(start_of(&next.response), end_of(&standing.response)),
        "the next block starts where the standing one ends, in the refused block's place"
    );
    // The refused block's row keeps its old time (it is the record of a sale nobody paid for), so
    // the invariant is over the blocks that STAND: none of them overlap.
    let standing_overlaps: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM p_auction.slot a JOIN p_auction.slot b
            ON a.seller = b.seller AND a.lane = b.lane AND a.id < b.id
           AND tstzrange(a.start_at, a.end_at) && tstzrange(b.start_at, b.end_at)
         WHERE a.seller = $1
           AND a.release_state NOT IN ('void', 'refunded')
           AND b.release_state NOT IN ('void', 'refunded')",
    )
    .bind(&seller)
    .fetch_one(&pool)
    .await
    .expect("overlap query");
    assert_eq!(standing_overlaps, 0);
}

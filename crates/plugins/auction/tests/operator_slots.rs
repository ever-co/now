// SPDX-License-Identifier: Apache-2.0
//! Operator slots and the scheduled start (spec 034 FR-037–FR-043, acceptance A6 and A10) —
//! against real Postgres.
//!
//! Every assertion has its control (constitution VII):
//!
//! - "two racers never share a start" means nothing unless the same race on a window with room for
//!   both DOES put them in one window — so that run is here too;
//! - "an operator listing starts in its window" is paired with a `queue` listing, which must sell
//!   exactly as before;
//! - "a booked window survives a push" is paired with an unbooked window, which the push replaces.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    clippy::too_many_lines,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use ever_now_core::{Currency, Money};
use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_api::MigrationSet;
use ever_now_plugin_auction::engine::{AuctionPolicy, BidRequest};
use ever_now_plugin_auction::operator::{self, Holder, PushedWindow, StartRule};
use ever_now_plugin_auction::{MANIFEST, MIGRATIONS, service, store};
use ever_now_plugin_host::{MoneyScope, apply};
use sqlx::{Acquire, PgPool};
use time::{Duration, OffsetDateTime};

fn usd(minor: i64) -> Money {
    Money::from_minor(minor, Currency::Usd)
}

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — operator capacity is a \
             money-path invariant and must not be skipped silently"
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

fn unique(label: &str) -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{label}{nanos}x{n}")
}

/// Now, on the minute — windows are aligned to it (FR-041).
fn minute() -> OffsetDateTime {
    OffsetDateTime::now_utc()
        .replace_second(0)
        .unwrap()
        .replace_nanosecond(0)
        .unwrap()
}

async fn list(pool: &PgPool, seller: &str, rule: StartRule) {
    let mut conn = pool.acquire().await.unwrap();
    let mut tx = conn.begin().await.unwrap();
    store::upsert_listing(
        &mut tx,
        seller,
        Duration::hours(1),
        usd(6_000),
        Duration::ZERO,
        false,
    )
    .await
    .unwrap();
    store::set_start_rule(&mut tx, seller, rule).await.unwrap();
    tx.commit().await.unwrap();
}

/// Pushes windows `(start offset in hours, capacity)`, each an hour long.
async fn push(
    pool: &PgPool,
    seller: &str,
    base: OffsetDateTime,
    windows: &[(i64, i32)],
) -> Vec<operator::Conflict> {
    let pushed: Vec<PushedWindow> = windows
        .iter()
        .map(|(hours, capacity)| PushedWindow {
            start_at: base + Duration::hours(*hours),
            end_at: base + Duration::hours(*hours + 1),
            capacity: *capacity,
        })
        .collect();
    let mut conn = pool.acquire().await.unwrap();
    let mut tx = conn.begin().await.unwrap();
    store::lock_listing(&mut tx, seller).await.unwrap();
    let conflicts = operator::replace(
        &mut tx,
        seller,
        &pushed,
        "console",
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("a valid push");
    tx.commit().await.unwrap();
    conflicts
}

async fn buy_now(pool: &PgPool, seller: &str, key: &str) -> serde_json::Value {
    let mut conn = pool.acquire().await.unwrap();
    let mut tx = conn.begin().await.unwrap();
    let placed = service::place_bid(
        &mut tx,
        seller,
        &BidRequest {
            bidder: unique("buyer"),
            amount: usd(6_000),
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
        MANIFEST.id,
        MANIFEST.capabilities,
        &MoneyScope::launch_defaults(),
        &placed.effects,
    )
    .await
    .expect("apply");
    tx.commit().await.unwrap();
    placed.response
}

async fn counters(pool: &PgPool, seller: &str, start: OffsetDateTime) -> (i32, i32) {
    sqlx::query_as(
        "SELECT booked, held FROM p_auction.operator_slot WHERE seller = $1 AND start_at = $2",
    )
    .bind(seller)
    .bind(start)
    .fetch_one(pool)
    .await
    .expect("the window")
}

fn start_of(response: &serde_json::Value) -> OffsetDateTime {
    OffsetDateTime::parse(
        response["slot"]["start"].as_str().expect("a slot start"),
        &time::format_description::well_known::Rfc3339,
    )
    .unwrap()
}

#[tokio::test]
async fn an_operator_sale_starts_in_the_first_free_window_and_books_it() {
    let Some(pool) = pool().await else { return };
    let base = minute();
    let seller = unique("operated");
    list(&pool, &seller, StartRule::OperatorSlots).await;
    push(&pool, &seller, base, &[(2, 1), (5, 1)]).await;

    let won = buy_now(&pool, &seller, &unique("k")).await;
    assert_eq!(won["outcome"], "won", "{won}");
    assert_eq!(start_of(&won), base + Duration::hours(2), "{won}");
    assert_eq!(
        counters(&pool, &seller, base + Duration::hours(2)).await,
        (1, 0)
    );

    // The next round opened and holds the NEXT free window, which is what it displays (FR-040).
    assert_eq!(
        counters(&pool, &seller, base + Duration::hours(5)).await,
        (0, 1)
    );
    let mut conn = pool.acquire().await.unwrap();
    let market = service::market_state(
        &mut conn,
        &seller,
        OffsetDateTime::now_utc(),
        &AuctionPolicy::defaults(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(market["mode"], "auction", "{market}");
    assert_eq!(market["starts_kind"], "operator_slot", "{market}");
    assert_eq!(start_of(&market), base + Duration::hours(5), "{market}");
}

#[tokio::test]
async fn a_queue_listing_sells_exactly_as_before() {
    let Some(pool) = pool().await else { return };
    let base = minute();
    let seller = unique("queued");
    list(&pool, &seller, StartRule::Queue).await;
    // Windows on a queue listing are inert: the rule, not the rows, decides.
    push(&pool, &seller, base, &[(5, 1)]).await;
    let before = OffsetDateTime::now_utc();
    let won = buy_now(&pool, &seller, &unique("k")).await;
    assert_eq!(won["outcome"], "won", "{won}");
    let start = start_of(&won);
    assert!(
        start >= before - Duration::seconds(5) && start < before + Duration::minutes(1),
        "a queue sale starts at the queue tail (now), not in a window: {won}"
    );
    assert_eq!(
        counters(&pool, &seller, base + Duration::hours(5)).await,
        (0, 0)
    );
}

#[tokio::test]
async fn no_free_window_sells_nothing_and_says_why() {
    let Some(pool) = pool().await else { return };
    let base = minute();
    let seller = unique("full");
    list(&pool, &seller, StartRule::OperatorSlots).await;

    // No windows at all: refused in words, nothing written, no slot on the market (FR-042).
    let refused = buy_now(&pool, &seller, &unique("k")).await;
    assert_eq!(refused["outcome"], "rejected", "{refused}");
    assert_eq!(refused["reason"], operator::NO_START, "{refused}");
    let mut conn = pool.acquire().await.unwrap();
    let market = service::market_state(
        &mut conn,
        &seller,
        OffsetDateTime::now_utc(),
        &AuctionPolicy::defaults(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(market["slot"].is_null(), "{market}");
    assert_eq!(market["no_start"], operator::NO_START, "{market}");
    drop(conn);

    // One window of one: it sells once, and then no round opens — the profile stays listed.
    push(&pool, &seller, base, &[(3, 1)]).await;
    let won = buy_now(&pool, &seller, &unique("k")).await;
    assert_eq!(won["outcome"], "won", "{won}");
    let mut conn = pool.acquire().await.unwrap();
    let listing = store::read_listing(&mut conn, &seller)
        .await
        .unwrap()
        .unwrap();
    assert!(
        store::open_round(&mut conn, &listing)
            .await
            .unwrap()
            .is_none(),
        "no window, no round"
    );
}

/// A6 / SC-005: two concurrent checkouts against a window of capacity 1 never share a start, a
/// hundred times over — and on a window with room for both they do (the control).
#[tokio::test]
async fn two_racers_never_share_a_start() {
    let Some(pool) = pool().await else { return };
    let base = minute();
    for round in 0..100 {
        let seller = unique(&format!("race{round}"));
        list(&pool, &seller, StartRule::OperatorSlots).await;
        push(&pool, &seller, base, &[(2, 1), (4, 1)]).await;
        let starts = race(&pool, &seller, base).await;
        assert_ne!(
            starts.0, starts.1,
            "round {round}: two holders shared a start"
        );
        assert_eq!(
            counters(&pool, &seller, base + Duration::hours(2)).await,
            (0, 1)
        );
        assert_eq!(
            counters(&pool, &seller, base + Duration::hours(4)).await,
            (0, 1)
        );
    }
    // The control: with capacity 2 the same race lands both in the first window.
    let seller = unique("roomy");
    list(&pool, &seller, StartRule::OperatorSlots).await;
    push(&pool, &seller, base, &[(2, 2), (4, 1)]).await;
    let starts = race(&pool, &seller, base).await;
    assert_eq!(starts.0, starts.1, "both fit in the first window");
    assert_eq!(
        counters(&pool, &seller, base + Duration::hours(2)).await,
        (0, 2)
    );
}

/// Two checkouts holding at once, each in its own transaction.
async fn race(
    pool: &PgPool,
    seller: &str,
    base: OffsetDateTime,
) -> (OffsetDateTime, OffsetDateTime) {
    let one = hold_in_own_tx(pool.clone(), seller.to_owned(), unique("a"), base);
    let two = hold_in_own_tx(pool.clone(), seller.to_owned(), unique("b"), base);
    let (one, two) = tokio::join!(one, two);
    (one.expect("a window"), two.expect("a window"))
}

async fn hold_in_own_tx(
    pool: PgPool,
    seller: String,
    key: String,
    base: OffsetDateTime,
) -> Option<OffsetDateTime> {
    let mut conn = pool.acquire().await.unwrap();
    let mut tx = conn.begin().await.unwrap();
    let held = operator::hold_first(
        &mut tx,
        &seller,
        base,
        Holder::Checkout(&key),
        OffsetDateTime::now_utc(),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    held.map(|(window, _)| window)
}

/// A10: a push that would drop or cut a booked window keeps the booking and reports the conflict;
/// an unbooked window is replaced as pushed (the control).
#[tokio::test]
async fn a_push_keeps_what_is_booked_and_replaces_the_rest() {
    let Some(pool) = pool().await else { return };
    let base = minute();
    let seller = unique("pushed");
    list(&pool, &seller, StartRule::OperatorSlots).await;
    push(&pool, &seller, base, &[(2, 2), (6, 1), (8, 1)]).await;
    let won = buy_now(&pool, &seller, &unique("k")).await;
    assert_eq!(start_of(&won), base + Duration::hours(2), "{won}");

    // The push leaves out the booked window and re-sizes an unbooked one.
    let conflicts = push(&pool, &seller, base, &[(6, 3)]).await;
    let kept: Vec<_> = conflicts.iter().map(|c| c.start_at).collect();
    assert!(
        kept.contains(&(base + Duration::hours(2))),
        "the booked window is kept and reported: {conflicts:?}"
    );
    let mut conn = pool.acquire().await.unwrap();
    let windows = operator::windows(&mut conn, &seller, OffsetDateTime::now_utc(), false, None)
        .await
        .unwrap();
    let booked = windows
        .iter()
        .find(|w| w.start_at == base + Duration::hours(2))
        .expect("kept");
    assert_eq!(booked.booked, 1);
    assert!(booked.capacity >= 1);
    let resized = windows
        .iter()
        .find(|w| w.start_at == base + Duration::hours(6))
        .expect("replaced");
    assert_eq!(
        resized.capacity, 3,
        "the unbooked window is replaced as pushed"
    );
    assert!(
        windows
            .iter()
            .all(|w| w.start_at != base + Duration::hours(8)),
        "an unbooked window left out of the push is gone"
    );

    // A push naming the booked window again, at the size of what it holds, is no conflict, and
    // one below that is: kept at what it holds, reported with both numbers.
    let conflicts = push(&pool, &seller, base, &[(2, 1), (6, 3)]).await;
    assert!(
        conflicts
            .iter()
            .all(|c| c.start_at != base + Duration::hours(2)),
        "{conflicts:?}"
    );
    let won = buy_now(&pool, &seller, &unique("k2")).await;
    assert_eq!(won["outcome"], "leading", "a round is open now: {won}");
    let conflicts = push(&pool, &seller, base, &[(2, 1), (6, 1)]).await;
    let cut = conflicts
        .iter()
        .find(|c| c.start_at == base + Duration::hours(6));
    assert!(
        cut.is_none_or(|c| c.capacity >= c.committed),
        "a window is never cut below what it holds: {conflicts:?}"
    );
}

/// A round that closes with no bid gives back the window it displayed (FR-040).
#[tokio::test]
async fn a_lapsed_round_releases_its_window() {
    let Some(pool) = pool().await else { return };
    let base = minute();
    let seller = unique("lapse");
    list(&pool, &seller, StartRule::OperatorSlots).await;
    push(&pool, &seller, base, &[(2, 1), (5, 1)]).await;
    buy_now(&pool, &seller, &unique("k")).await;
    assert_eq!(
        counters(&pool, &seller, base + Duration::hours(5)).await,
        (0, 1)
    );

    // Make the round due, and close it with nothing bid.
    sqlx::query(
        "UPDATE p_auction.round SET scheduled_close = now() - interval '1 minute',
                hard_cap = now() - interval '1 minute'
          WHERE seller = $1 AND status = 'open'",
    )
    .bind(&seller)
    .execute(&pool)
    .await
    .unwrap();
    let mut conn = pool.acquire().await.unwrap();
    let mut tx = conn.begin().await.unwrap();
    let closed = service::close_due(&mut tx, &seller, None)
        .await
        .unwrap()
        .into_placed()
        .expect("due");
    tx.commit().await.unwrap();
    assert_eq!(closed.response["outcome"], "lapsed", "{}", closed.response);
    assert_eq!(
        counters(&pool, &seller, base + Duration::hours(5)).await,
        (0, 0)
    );
}

/// A buy-now with a key — the same key a checkout held its window under.
async fn buy_now_as(pool: &PgPool, seller: &str, key: &str) -> serde_json::Value {
    buy_now(pool, seller, key).await
}

/// FR-040: a checkout that held a window and whose payment lands in an auction round (one opened
/// in between) gives its window back — the round holds its own. The control: the round's hold
/// stays.
#[tokio::test]
async fn a_checkout_that_bids_into_a_round_gives_its_window_back() {
    let Some(pool) = pool().await else { return };
    let base = minute();
    let seller = unique("roundclash");
    list(&pool, &seller, StartRule::OperatorSlots).await;
    push(&pool, &seller, base, &[(2, 1), (4, 1), (6, 1)]).await;

    // A prepares: their checkout holds the first window.
    let a = unique("ka");
    let held = hold_in_own_tx(pool.clone(), seller.clone(), a.clone(), base).await;
    assert_eq!(held, Some(base + Duration::hours(2)));
    // B buys first: B books the next free window, and the next round opens holding the one after.
    let won = buy_now(&pool, &seller, &unique("kb")).await;
    assert_eq!(won["outcome"], "won", "{won}");
    assert_eq!(start_of(&won), base + Duration::hours(4), "{won}");
    assert_eq!(
        counters(&pool, &seller, base + Duration::hours(6)).await,
        (0, 1)
    );

    // A's payment arrives, bidding into that round: A's window comes back.
    let leading = buy_now_as(&pool, &seller, &a).await;
    assert_eq!(leading["outcome"], "leading", "{leading}");
    assert_eq!(
        counters(&pool, &seller, base + Duration::hours(2)).await,
        (0, 0),
        "the checkout's window is given back"
    );
    assert_eq!(
        counters(&pool, &seller, base + Duration::hours(6)).await,
        (0, 1),
        "the round's own hold stays (the control)"
    );
}

/// A checkout's own hold is the start it is sold: the booking converts it in place.
#[tokio::test]
async fn a_checkout_is_sold_the_window_it_held() {
    let Some(pool) = pool().await else { return };
    let base = minute();
    let seller = unique("converts");
    list(&pool, &seller, StartRule::OperatorSlots).await;
    push(&pool, &seller, base, &[(2, 1), (4, 1)]).await;
    let key = unique("k");
    // The checkout held the second window (the first was taken by another holder meanwhile).
    let other = unique("other");
    hold_in_own_tx(pool.clone(), seller.clone(), other.clone(), base).await;
    let held = hold_in_own_tx(pool.clone(), seller.clone(), key.clone(), base).await;
    assert_eq!(held, Some(base + Duration::hours(4)));
    // The other holder lets go, freeing the EARLIER window — the checkout is still sold its own.
    let mut conn = pool.acquire().await.unwrap();
    operator::release(
        &mut conn,
        Holder::Checkout(&other),
        OffsetDateTime::now_utc(),
    )
    .await
    .unwrap();
    drop(conn);
    let won = buy_now_as(&pool, &seller, &key).await;
    assert_eq!(start_of(&won), base + Duration::hours(4), "{won}");
    assert_eq!(
        counters(&pool, &seller, base + Duration::hours(4)).await,
        (1, 0)
    );
}

/// A window the seller withdrew while it was held does not become sellable again when the
/// hold releases; one the seller kept does (the control).
#[tokio::test]
async fn a_withdrawn_window_never_sells_again_once_its_hold_releases() {
    let Some(pool) = pool().await else { return };
    let base = minute();
    for (keep, label) in [(false, "withdrawn"), (true, "kept")] {
        let seller = unique(label);
        list(&pool, &seller, StartRule::OperatorSlots).await;
        push(&pool, &seller, base, &[(2, 1)]).await;
        let key = unique("k");
        assert_eq!(
            hold_in_own_tx(pool.clone(), seller.clone(), key.clone(), base).await,
            Some(base + Duration::hours(2))
        );
        let pushed: &[(i64, i32)] = if keep { &[(2, 1)] } else { &[] };
        let conflicts = push(&pool, &seller, base, pushed).await;
        assert_eq!(conflicts.len(), usize::from(!keep), "{conflicts:?}");
        let mut conn = pool.acquire().await.unwrap();
        operator::release(&mut conn, Holder::Checkout(&key), OffsetDateTime::now_utc())
            .await
            .unwrap();
        drop(conn);
        let again = hold_in_own_tx(pool.clone(), seller.clone(), unique("next"), base).await;
        if keep {
            assert_eq!(
                again,
                Some(base + Duration::hours(2)),
                "a kept window sells again"
            );
        } else {
            assert_eq!(
                again, None,
                "a withdrawn window is gone once nothing is in it"
            );
        }
    }
}

/// A cancellation before start gives the booking back (D74 2.10).
#[tokio::test]
async fn a_released_booking_frees_its_window() {
    let Some(pool) = pool().await else { return };
    let base = minute();
    let seller = unique("cancelled");
    list(&pool, &seller, StartRule::OperatorSlots).await;
    push(&pool, &seller, base, &[(2, 1)]).await;
    let won = buy_now(&pool, &seller, &unique("k")).await;
    let slot = won["slot_id"].as_str().unwrap().to_owned();
    assert_eq!(
        counters(&pool, &seller, base + Duration::hours(2)).await,
        (1, 0)
    );
    let mut conn = pool.acquire().await.unwrap();
    assert!(
        operator::release_booking(&mut conn, &slot, OffsetDateTime::now_utc())
            .await
            .unwrap()
    );
    assert_eq!(
        counters(&pool, &seller, base + Duration::hours(2)).await,
        (0, 0)
    );
    // And only once.
    assert!(
        !operator::release_booking(&mut conn, &slot, OffsetDateTime::now_utc())
            .await
            .unwrap()
    );
}

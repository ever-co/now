// SPDX-License-Identifier: Apache-2.0
//! The board filters' `rate` and `starts` (spec 036 FR-008, FR-009) — against real Postgres.
//!
//! The filter must say what the market read says. `matching::next_starts` does not call
//! `service::market_state` per seller (that read locks the listing and reads row by row, the shape
//! FR-016 rules out); it reads the pool in batches and composes the start from the read's own
//! pieces. So this file holds the two level on a fixture of every branch the read has — idle on the
//! queue, idle with a lead, idle in operator windows, idle with no window, a round open on the
//! queue, a round open holding its window, and a pause — and the controls prove each branch was
//! really taken, so "they agree" cannot be two empty answers agreeing.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    clippy::too_many_lines,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::collections::HashMap;

use ever_now_core::{Currency, Money};
use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_api::MigrationSet;
use ever_now_plugin_auction::engine::{AuctionPolicy, BidRequest};
use ever_now_plugin_auction::matching::{self, RateBand, StartsWithin};
use ever_now_plugin_auction::operator::{self, PushedWindow, StartRule};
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
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — a public board filter \
             reads the market and must not be skipped silently"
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

/// Now, on the minute — windows are aligned to it (spec 034 FR-041).
fn minute() -> OffsetDateTime {
    OffsetDateTime::now_utc()
        .replace_second(0)
        .unwrap()
        .replace_nanosecond(0)
        .unwrap()
}

/// A one-hour listing at `floor_minor`, on `rule`, with `lead`.
async fn list(pool: &PgPool, seller: &str, rule: StartRule, floor_minor: i64, lead: Duration) {
    let mut conn = pool.acquire().await.unwrap();
    let mut tx = conn.begin().await.unwrap();
    store::upsert_listing(
        &mut tx,
        seller,
        Duration::hours(1),
        usd(floor_minor),
        lead,
        false,
    )
    .await
    .unwrap();
    store::set_start_rule(&mut tx, seller, rule).await.unwrap();
    tx.commit().await.unwrap();
}

/// Moves a listing's queue tail, as sales already made would have.
async fn queue_until(pool: &PgPool, seller: &str, until: OffsetDateTime) {
    sqlx::query("UPDATE p_auction.listing SET queue_until = $2 WHERE seller = $1")
        .bind(seller)
        .bind(until)
        .execute(pool)
        .await
        .unwrap();
}

/// Pushes one-hour windows at `base + hours`, each with room for one sale.
async fn push(pool: &PgPool, seller: &str, base: OffsetDateTime, hours: &[i64]) {
    let pushed: Vec<PushedWindow> = hours
        .iter()
        .map(|hours| PushedWindow {
            start_at: base + Duration::hours(*hours),
            end_at: base + Duration::hours(*hours + 1),
            capacity: 1,
        })
        .collect();
    let mut conn = pool.acquire().await.unwrap();
    let mut tx = conn.begin().await.unwrap();
    store::lock_listing(&mut tx, seller).await.unwrap();
    operator::replace(
        &mut tx,
        seller,
        &pushed,
        "console",
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("a valid push");
    tx.commit().await.unwrap();
}

/// A buy-now sale at `amount_minor`, which opens the seller's next round.
async fn sell(pool: &PgPool, seller: &str, amount_minor: i64) {
    let mut conn = pool.acquire().await.unwrap();
    let mut tx = conn.begin().await.unwrap();
    let placed = service::place_bid(
        &mut tx,
        seller,
        &BidRequest {
            bidder: unique("buyer"),
            amount: usd(amount_minor),
            idempotency_key: unique("k"),
            rail_hold: None,
            buyer_fee: None,
        },
        OffsetDateTime::now_utc(),
        &AuctionPolicy::defaults(),
    )
    .await
    .expect("place_bid");
    assert_eq!(placed.response["outcome"], "won", "{}", placed.response);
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
}

fn rfc3339(text: &str) -> OffsetDateTime {
    OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339).unwrap()
}

/// The market read for each seller, at `now`.
async fn market_reads(
    pool: &PgPool,
    sellers: &[String],
    now: OffsetDateTime,
) -> HashMap<String, serde_json::Value> {
    let mut conn = pool.acquire().await.unwrap();
    let mut out = HashMap::new();
    for seller in sellers {
        if let Some(read) =
            service::market_state(&mut conn, seller, now, &AuctionPolicy::defaults())
                .await
                .unwrap()
        {
            out.insert(seller.clone(), read);
        }
    }
    out
}

/// The fixture: one seller on every branch of the market read, keyed by what it is.
async fn every_branch(pool: &PgPool) -> Vec<(&'static str, String)> {
    let base = minute();
    let named = |label: &'static str| (label, unique(label));
    let fixture = vec![
        named("idle-now"),
        named("idle-lead"),
        named("idle-windows"),
        named("idle-no-window"),
        named("round-queue"),
        named("round-window"),
        named("paused"),
        named("no-listing"),
        named("idle-full-first"),
        named("round-held-far"),
    ];
    let seller = |label: &str| {
        fixture
            .iter()
            .find(|(name, _)| *name == label)
            .map(|(_, seller)| seller.clone())
            .unwrap()
    };
    list(
        pool,
        &seller("idle-now"),
        StartRule::Queue,
        4_000,
        Duration::ZERO,
    )
    .await;
    list(
        pool,
        &seller("idle-lead"),
        StartRule::Queue,
        2_900,
        Duration::minutes(30),
    )
    .await;
    queue_until(pool, &seller("idle-lead"), base + Duration::hours(3)).await;
    list(
        pool,
        &seller("idle-windows"),
        StartRule::OperatorSlots,
        6_000,
        Duration::ZERO,
    )
    .await;
    push(pool, &seller("idle-windows"), base, &[5, 8]).await;
    list(
        pool,
        &seller("idle-no-window"),
        StartRule::OperatorSlots,
        6_000,
        Duration::ZERO,
    )
    .await;
    list(
        pool,
        &seller("round-queue"),
        StartRule::Queue,
        6_000,
        Duration::ZERO,
    )
    .await;
    sell(pool, &seller("round-queue"), 6_000).await;
    list(
        pool,
        &seller("round-window"),
        StartRule::OperatorSlots,
        6_000,
        Duration::ZERO,
    )
    .await;
    push(pool, &seller("round-window"), base, &[2, 5]).await;
    sell(pool, &seller("round-window"), 6_000).await;
    list(
        pool,
        &seller("paused"),
        StartRule::Queue,
        1_900,
        Duration::ZERO,
    )
    .await;
    let mut conn = pool.acquire().await.unwrap();
    store::set_paused(&mut conn, &seller("paused"), true)
        .await
        .unwrap();
    drop(conn);
    // The first window is full, so the start is the next free one.
    list(
        pool,
        &seller("idle-full-first"),
        StartRule::OperatorSlots,
        6_000,
        Duration::ZERO,
    )
    .await;
    push(pool, &seller("idle-full-first"), base, &[2, 5, 8]).await;
    sqlx::query(
        "UPDATE p_auction.operator_slot SET booked = capacity WHERE seller = $1 AND start_at = $2",
    )
    .bind(seller("idle-full-first"))
    .bind(base + Duration::hours(2))
    .execute(pool)
    .await
    .unwrap();
    // A round holding a window 30 hours out, with a free window in 3 hours
    // pushed after it opened. The round prefers its own window, so its start is 30 hours out.
    list(
        pool,
        &seller("round-held-far"),
        StartRule::OperatorSlots,
        6_000,
        Duration::ZERO,
    )
    .await;
    push(pool, &seller("round-held-far"), base, &[2, 30]).await;
    sell(pool, &seller("round-held-far"), 6_000).await;
    push(pool, &seller("round-held-far"), base, &[2, 3, 30]).await;
    fixture
}

/// **FR-009's "the same function".** On every branch of the market read, the filter's start is the
/// read's `slot.start` — and a branch with no slot is a seller with no start. The controls are the
/// branches themselves: each is asserted to be the branch it claims, or the agreement could be
/// eight idle sellers agreeing.
#[tokio::test]
async fn the_filters_start_is_the_market_reads_start_on_every_branch() {
    let Some(pool) = pool().await else { return };
    let fixture = every_branch(&pool).await;
    let sellers: Vec<String> = fixture.iter().map(|(_, seller)| seller.clone()).collect();
    let now = OffsetDateTime::now_utc();
    let reads = market_reads(&pool, &sellers, now).await;
    let mut conn = pool.acquire().await.unwrap();
    let starts = matching::next_starts(&mut conn, &sellers, now)
        .await
        .unwrap();

    for (label, seller) in &fixture {
        let Some(read) = reads.get(seller) else {
            assert!(
                !starts.contains_key(seller),
                "{label}: no listing, no start"
            );
            continue;
        };
        let next = starts
            .get(seller)
            .unwrap_or_else(|| panic!("{label} has a listing"));
        assert_eq!(
            next.start,
            read["slot"]["start"].as_str().map(rfc3339),
            "{label}: the filter's start is the market read's: {read}"
        );
        assert_eq!(next.paused, read["paused"] == true, "{label}: {read}");
        // The profile states the same start (spec 042), as a wait only when nothing is ahead.
        let listing = store::read_listing(&mut conn, seller)
            .await
            .unwrap()
            .unwrap();
        let stated = service::stated_start(&mut conn, &listing, now, 1)
            .await
            .unwrap();
        assert_eq!(stated.start, next.start, "{label}");
        let waits = ["idle-now", "paused"].contains(label);
        assert_eq!(
            stated.within,
            waits.then_some(Duration::ZERO),
            "{label}: {read}"
        );
    }

    // The branches were the branches.
    let read = |label: &str| {
        let seller = &fixture.iter().find(|(name, _)| *name == label).unwrap().1;
        reads.get(seller).cloned().unwrap_or_default()
    };
    assert_eq!(read("idle-now")["mode"], "buy_now");
    assert_eq!(read("idle-windows")["starts_kind"], "operator_slot");
    assert!(read("idle-no-window")["slot"].is_null());
    assert_eq!(read("round-queue")["mode"], "auction");
    assert_eq!(read("round-queue")["starts_kind"], "auction_slot");
    assert_eq!(read("round-window")["mode"], "auction");
    assert_eq!(read("round-window")["starts_kind"], "operator_slot");
    assert_eq!(read("paused")["mode"], "paused");
    assert!(read("no-listing").is_null());
    assert_eq!(read("idle-full-first")["starts_kind"], "operator_slot");
    assert_eq!(read("round-held-far")["mode"], "auction");
    assert_eq!(read("round-held-far")["starts_kind"], "operator_slot");
    // And they disagree with each other where they should: a window start is not "now".
    let start = |label: &str| {
        let seller = &fixture.iter().find(|(name, _)| *name == label).unwrap().1;
        starts.get(seller).and_then(|next| next.start)
    };
    assert_ne!(start("idle-windows"), start("idle-now"));
    assert!(start("idle-lead").unwrap() > now + Duration::hours(3));
    // The full window is skipped, and the held far window wins over the nearer free one.
    let base = start("idle-windows").unwrap() - Duration::hours(5);
    assert_eq!(start("idle-full-first"), Some(base + Duration::hours(5)));
    assert!(start("round-held-far").unwrap() >= now + Duration::hours(29));
}

/// **FR-009 and its edge cases.** `starts` keeps the sellers whose start is inside the window and
/// who are not paused. The controls: the paused seller starts NOW and is still absent; the seller
/// with no window has no start at all; the seller with no listing is never matched; and the sooner
/// window is a subset of the later one.
#[tokio::test]
async fn starts_matches_the_soon_and_never_the_paused() {
    let Some(pool) = pool().await else { return };
    let fixture = every_branch(&pool).await;
    let seller = |label: &str| {
        fixture
            .iter()
            .find(|(name, _)| *name == label)
            .unwrap()
            .1
            .clone()
    };
    let sellers: Vec<String> = fixture.iter().map(|(_, seller)| seller.clone()).collect();
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.unwrap();
    let day = matching::matching_start(&mut conn, &sellers, StartsWithin::Day, now)
        .await
        .unwrap();
    let week = matching::matching_start(&mut conn, &sellers, StartsWithin::Week, now)
        .await
        .unwrap();
    for label in [
        "idle-now",
        "idle-lead",
        "idle-windows",
        "round-queue",
        "round-window",
    ] {
        assert!(day.contains(&seller(label)), "{label} starts within a day");
    }
    for label in ["paused", "idle-no-window", "no-listing"] {
        assert!(!week.contains(&seller(label)), "{label} is never matched");
    }
    assert!(day.is_subset(&week));
    // The bounded read keeps the answer. The full first window is passed over
    // for the free one five hours out; the round's held window thirty hours out is still the start,
    // so it is not "within a day" even though a free window three hours out exists — a read that
    // dropped the held window for being past the day would say it was.
    assert!(day.contains(&seller("idle-full-first")));
    assert!(!day.contains(&seller("round-held-far")));
    assert!(week.contains(&seller("round-held-far")));
    // The control for the window itself: an hour from now is outside "the next minute".
    queue_until(&pool, &seller("idle-lead"), now + Duration::days(3)).await;
    let day = matching::matching_start(&mut conn, &sellers, StartsWithin::Day, now)
        .await
        .unwrap();
    let week = matching::matching_start(&mut conn, &sellers, StartsWithin::Week, now)
        .await
        .unwrap();
    assert!(
        !day.contains(&seller("idle-lead")),
        "three days out is not within a day"
    );
    assert!(week.contains(&seller("idle-lead")), "and is within a week");
}

/// **FR-008.** `rate` reads the market read's floor and block — the open round's when a round is
/// open — and a band holds exactly the sellers whose `floor_minor` per `block_nanos` is inside it.
/// The control: the listing's floor is cut to $10 while a round is open, and the round's floor
/// still decides, because that is what the read would sell the next slot from.
#[tokio::test]
async fn rate_reads_the_next_slots_floor_and_a_rounds_floor_wins() {
    let Some(pool) = pool().await else { return };
    let fixture = every_branch(&pool).await;
    let seller = |label: &str| {
        fixture
            .iter()
            .find(|(name, _)| *name == label)
            .unwrap()
            .1
            .clone()
    };
    let sellers: Vec<String> = fixture.iter().map(|(_, seller)| seller.clone()).collect();
    // The listing under the open round now says $10; the round still says what it opened at.
    let mut conn = pool.acquire().await.unwrap();
    store::upsert_listing(
        &mut conn,
        &seller("round-queue"),
        Duration::hours(1),
        usd(1_000),
        Duration::ZERO,
        false,
    )
    .await
    .unwrap();
    drop(conn);

    let reads = market_reads(&pool, &sellers, OffsetDateTime::now_utc()).await;
    let mut conn = pool.acquire().await.unwrap();
    for band in RateBand::ALL {
        let matched = matching::matching_rate(&mut conn, &sellers, band)
            .await
            .unwrap();
        for (label, seller) in &fixture {
            // The idle read states its block; the auction read states it as its slot's length.
            let block_nanos = |read: &serde_json::Value| {
                read["block_nanos"].as_i64().unwrap_or_else(|| {
                    let slot = &read["slot"];
                    let length = rfc3339(slot["end"].as_str().unwrap())
                        - rfc3339(slot["start"].as_str().unwrap());
                    i64::try_from(length.whole_nanoseconds()).unwrap()
                })
            };
            let expected = reads.get(seller).is_some_and(|read| {
                band.holds(read["floor_minor"].as_i64().unwrap(), block_nanos(read))
            });
            assert_eq!(
                matched.contains(seller),
                expected,
                "{label} in {}: {:?}",
                band.token(),
                reads.get(seller)
            );
        }
    }
    let round_floor = reads[&seller("round-queue")]["floor_minor"]
        .as_i64()
        .unwrap();
    assert!(
        round_floor >= 6_000,
        "the round's floor, not the listing's $10: {round_floor}"
    );
    let under25 = matching::matching_rate(&mut conn, &sellers, RateBand::Under25)
        .await
        .unwrap();
    assert!(!under25.contains(&seller("round-queue")));
    // A pause is not a price: the paused $19 hour is in lt25, and the $29 one in 25-50.
    assert!(under25.contains(&seller("paused")));
    let mid = matching::matching_rate(&mut conn, &sellers, RateBand::From25To50)
        .await
        .unwrap();
    assert!(mid.contains(&seller("idle-lead")));
    assert!(!mid.contains(&seller("no-listing")));
}

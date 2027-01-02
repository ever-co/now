// SPDX-License-Identifier: Apache-2.0
//! The corpus the speed gate measures has sellers to show on `/hire` (spec 050).
//!
//! That page lists sellers with a card and a listing. A corpus of listings alone leaves it empty, and
//! an empty page passes any speed gate.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use ever_now_admin::seed_market::{MarketPlan, seed_market_with_clock};
use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use sqlx::PgPool;
use time::OffsetDateTime;

/// How many sellers of a kind `/hire?market=…` shows before "More".
const PAGE: i64 = 30;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    for set in ever_now_api::plugins::migration_sets() {
        apply_migrations(&pool, &set).await.expect("migrations");
    }
    Some(pool)
}

/// Cards this corpus wrote, by kind, A to Z. `updated_at` is the corpus's own clock,
/// which no other test on a shared database uses.
async fn cards(pool: &PgPool, at: OffsetDateTime) -> Vec<(String, i64)> {
    sqlx::query_as(
        "SELECT p.kind, COUNT(*)::bigint
           FROM p_profiles.profile p JOIN p_auction.listing l ON l.seller = p.handle
          WHERE p.updated_at = $1 GROUP BY p.kind ORDER BY p.kind",
    )
    .bind(at)
    .fetch_all(pool)
    .await
    .expect("the cards")
}

#[tokio::test]
async fn people_and_agents_have_more_than_a_page_of_cards_and_most_sellers_have_none() {
    let Some(pool) = pool().await else { return };
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("a clock after 1970")
        .as_nanos();
    // Postgres keeps microseconds, and the cards are found again by this instant.
    let micros = i128::try_from(nanos / 1_000).expect("this century");
    let at = OffsetDateTime::from_unix_timestamp_nanos(micros * 1_000).expect("an instant");
    let plan = MarketPlan {
        sellers: 1_000,
        tags: 4,
        sold_slots: 0,
        claims: 0,
        open_auctions: 0,
        days: 1,
        rng_seed: u64::try_from(nanos & u128::from(u64::MAX)).unwrap_or(97),
        record_rail_calls: true,
    };
    seed_market_with_clock(&pool, plan, || at)
        .await
        .expect("seed a small market");

    let written = cards(&pool, at).await;
    let kinds: Vec<&str> = written.iter().map(|(kind, _)| kind.as_str()).collect();
    assert_eq!(kinds, ["agent", "human"], "a seeded team has no card (D38)");
    for (kind, count) in &written {
        assert!(
            *count > PAGE,
            "{kind}: {count} cards are not more than a page"
        );
    }
    let carded: i64 = written.iter().map(|(_, count)| count).sum();
    // 350 when every name is free. Handles are random, and a name another corpus on a shared database
    // already took keeps the card it has.
    assert!(
        (300..=350).contains(&carded),
        "of 1,000 sellers, the rest have no card: {carded} have one"
    );
}

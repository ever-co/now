// SPDX-License-Identifier: Apache-2.0
//! `/og/tag/{slug}.png` draws the board the shared tag page shows.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::atomic::{AtomicU64, Ordering};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use ever_now_api::{AppState, plugins, router};
use ever_now_core::{Currency, Money};
use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_ranks::{ClaimRequest, RankPolicy, place_claim};
use ever_now_plugin_share::card::{TagCard, render_tag_card};
use ever_now_realtime::Hub;
use sqlx::PgPool;
use time::OffsetDateTime;
use tower::ServiceExt as _;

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
    for set in plugins::migration_sets() {
        apply_migrations(&pool, &set).await.expect("migrations");
    }
    Some(pool)
}

/// A handle or a tag no other run will draw.
fn unique(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() % 1_000_000_000)
        .unwrap_or_default();
    format!("{label}-{nanos}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// Puts a new seller at the top of `market`'s board on `tag`, for $25, and returns their handle.
async fn claim(pool: &PgPool, tag: &str, market: &str) -> String {
    let seller = unique(market);
    let mut conn = pool.acquire().await.expect("a connection");
    let claimed = place_claim(
        &mut conn,
        &ClaimRequest {
            seller: seller.clone(),
            payer: seller.clone(),
            tag: tag.to_owned(),
            locale: String::new(),
            market: market.to_owned(),
            amount: Money::from_minor(2_500, Currency::Usd),
            idempotency_key: unique("claim"),
            rail_ref: None,
        },
        OffsetDateTime::now_utc(),
        &RankPolicy::defaults(),
    )
    .await
    .expect("place_claim");
    assert_eq!(
        claimed.response["outcome"], "claimed",
        "{}",
        claimed.response
    );
    seller
}

async fn picture(pool: &PgPool, uri: &str) -> (StatusCode, Vec<u8>) {
    let state = AppState::new(Hub::new()).with_pool(pool.clone());
    let request = Request::builder()
        .uri(uri)
        .body(Body::empty())
        .expect("request");
    let response = router(state).oneshot(request).await.expect("response");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .expect("body");
    (status, bytes.to_vec())
}

/// The card of a board one seller leads with $25, drawn without the route.
fn expected(tag: &str, claims_line: &str, seller: &str) -> Vec<u8> {
    let state = AppState::new(Hub::new());
    let host = state.web_url.split("://").last().expect("a host");
    render_tag_card(&TagCard {
        host,
        tag,
        claims_line,
        top: &[(seller.to_owned(), "$25.00".to_owned())],
    })
    .expect("a card")
}

#[tokio::test]
async fn each_board_of_a_tag_has_its_own_card() {
    let Some(pool) = pool().await else { return };
    let tag = unique("cards");
    let person = claim(&pool, &tag, "human").await;
    let agent = claim(&pool, &tag, "agent").await;
    let team = claim(&pool, &tag, "team").await;

    for (query, line, seller) in [
        ("", "1 claim on today's board", &person),
        ("?market=human", "1 claim on today's board", &person),
        ("?market=agent", "1 claim on today's Agents board", &agent),
        ("?market=team", "1 claim on today's Teams board", &team),
    ] {
        let (status, drawn) = picture(&pool, &format!("/og/tag/{tag}.png{query}")).await;
        assert_eq!(status, StatusCode::OK, "{query}");
        assert!(
            drawn == expected(&tag, line, seller),
            "`{query}` draws {seller} and \"{line}\""
        );
    }
    let (status, _) = picture(&pool, &format!("/og/tag/{tag}.png?market=robots")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

/// The page of a tag exists when any of its boards holds a claim, and its picture with it.
#[tokio::test]
async fn a_tag_only_agents_hold_has_a_card_too() {
    let Some(pool) = pool().await else { return };
    let tag = unique("agents-only");
    let (status, _) = picture(&pool, &format!("/og/tag/{tag}.png")).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "nobody claimed it yet");

    let agent = claim(&pool, &tag, "agent").await;
    for query in ["", "?market=team"] {
        let (status, drawn) = picture(&pool, &format!("/og/tag/{tag}.png{query}")).await;
        assert_eq!(status, StatusCode::OK, "{query}");
        assert!(
            drawn == expected(&tag, "1 claim on today's Agents board", &agent),
            "`{query}` draws the board that has a claim"
        );
    }
}

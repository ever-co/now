// SPDX-License-Identifier: Apache-2.0
//! `tags` on a tag-board row: every board the seller holds today, and where.
//!
//! This is what the row's "See details" expansion lists. A chip that printed a rank
//! the board it links to contradicts would be a small lie on the busiest page in the product, so
//! each number is checked against a board built for the purpose, and each exclusion — the other
//! market, another day, past the cap — carries a control that shows the excluded claim is real.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use axum::body::Body;
use axum::http::{Request, StatusCode};
use ever_now_api::{AppState, router};
use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_api::MigrationSet;
use ever_now_realtime::Hub;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt as _;
use ulid::Ulid;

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
    for (schema, migrations) in [
        ("p_auction", ever_now_plugin_auction::MIGRATIONS),
        ("p_ranks", ever_now_plugin_ranks::MIGRATIONS),
        ("p_profiles", ever_now_plugin_profiles::MIGRATIONS),
    ] {
        apply_migrations(&pool, &MigrationSet { schema, migrations })
            .await
            .expect("plugin migrations");
    }
    Some(pool)
}

/// A name nothing else in the suite holds, inside the 30-character cap.
fn unique(label: &str) -> String {
    let tail = Ulid::new().to_string().to_lowercase();
    format!("{label}-{}", &tail[tail.len() - 12..])
}

/// A claim for `seller` on `tag` in `market`, `days_ago` UTC days back.
///
/// The day is computed in UTC here and bound, never `CURRENT_DATE`: the database's session clock
/// is whatever zone its host runs in, and the board reads the UTC day.
async fn claim(pool: &PgPool, seller: &str, tag: &str, market: &str, minor: i64, days_ago: i64) {
    let day = time::OffsetDateTime::now_utc().date() - time::Duration::days(days_ago);
    sqlx::query(
        "INSERT INTO p_ranks.claim (seller, tag, market, day, amount_minor, currency)
         VALUES ($1, $2, $3, $4, $5, 'USD')
         ON CONFLICT (seller, tag, locale, market, day)
         DO UPDATE SET amount_minor = EXCLUDED.amount_minor",
    )
    .bind(seller)
    .bind(tag)
    .bind(market)
    .bind(day)
    .bind(minor)
    .execute(pool)
    .await
    .expect("claim");
}

/// One tag board through the real router.
async fn board(pool: &PgPool, tag: &str, market: &str) -> Value {
    let response = router(AppState::new(Hub::new()).with_pool(pool.clone()))
        .oneshot(
            Request::builder()
                .uri(format!("/v1/tags/{tag}/board?market={market}"))
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(response.status(), StatusCode::OK, "no board for {tag}");
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 22)
        .await
        .expect("body");
    serde_json::from_slice(&bytes).expect("a JSON board")
}

/// The `tags` array on one seller's row.
fn tags_of(board: &Value, seller: &str) -> Value {
    board
        .get("entries")
        .and_then(Value::as_array)
        .and_then(|rows| {
            rows.iter()
                .find(|row| row.get("handle").and_then(Value::as_str) == Some(seller))
        })
        .and_then(|row| row.get("tags"))
        .cloned()
        .unwrap_or_else(|| panic!("{seller} has no row with tags: {board}"))
}

#[tokio::test]
async fn each_row_lists_its_boards_with_the_rank_it_holds_on_each() {
    let Some(pool) = pool().await else { return };
    let here = unique("bt-here");
    let there = unique("bt-there");
    let ada = unique("bt-ada");
    let bo = unique("bt-bo");

    // Ada leads HERE and is second THERE; Bo is the mirror image. Each row must carry its own
    // rank on each board — a chip copying the rank of the board it sits on would read #1 twice.
    claim(&pool, &ada, &here, "human", 900, 0).await;
    claim(&pool, &ada, &there, "human", 100, 0).await;
    claim(&pool, &bo, &here, "human", 500, 0).await;
    claim(&pool, &bo, &there, "human", 400, 0).await;

    let page = board(&pool, &here, "human").await;
    assert_eq!(
        tags_of(&page, &ada),
        json!([{ "tag": here, "rank": 1 }, { "tag": there, "rank": 2 }]),
        "biggest stake first, each with its own rank"
    );
    assert_eq!(
        tags_of(&page, &bo),
        json!([{ "tag": here, "rank": 2 }, { "tag": there, "rank": 1 }]),
    );

    // The control that the numbers are READ from the other board rather than invented: that
    // board, fetched on its own, puts the same two sellers in the same two places.
    let elsewhere = board(&pool, &there, "human").await;
    let order: Vec<&str> = elsewhere
        .get("entries")
        .and_then(Value::as_array)
        .expect("rows")
        .iter()
        .filter_map(|row| row.get("handle").and_then(Value::as_str))
        .collect();
    assert_eq!(order, vec![bo.as_str(), ada.as_str()]);
}

#[tokio::test]
async fn the_list_is_capped_and_holds_only_this_market_and_today() {
    let Some(pool) = pool().await else { return };
    let seller = unique("bt-many");
    let tags: Vec<String> = (0..8).map(|n| unique(&format!("bt-t{n}"))).collect();
    for (n, tag) in tags.iter().enumerate() {
        let minor = 800 - i64::try_from(n).expect("small") * 100;
        claim(&pool, &seller, tag, "human", minor, 0).await;
    }
    // Bigger than any of the eight, and still not on the list: one is on the agent board, the
    // other bought yesterday.
    let agent_tag = unique("bt-agent");
    let old_tag = unique("bt-old");
    claim(&pool, &seller, &agent_tag, "agent", 5_000, 0).await;
    claim(&pool, &seller, &old_tag, "human", 9_000, 1).await;

    let first = tags.first().expect("eight tags");
    let listed = tags_of(&board(&pool, first, "human").await, &seller);
    let listed = listed.as_array().expect("an array");
    assert_eq!(listed.len(), 6, "capped at six: {listed:?}");
    let names: Vec<&str> = listed
        .iter()
        .filter_map(|held| held.get("tag").and_then(Value::as_str))
        .collect();
    let biggest: Vec<&str> = tags.iter().take(6).map(String::as_str).collect();
    assert_eq!(names, biggest, "the six biggest stakes, biggest first");
    assert!(
        !names.contains(&agent_tag.as_str()),
        "the agent board leaked in"
    );
    assert!(!names.contains(&old_tag.as_str()), "yesterday leaked in");

    // THE CONTROL: the agent claim is real and does list — on the agent board, for this seller.
    let agent = tags_of(&board(&pool, &agent_tag, "agent").await, &seller);
    assert_eq!(agent, json!([{ "tag": agent_tag, "rank": 1 }]));
}

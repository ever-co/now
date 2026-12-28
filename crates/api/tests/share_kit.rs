// SPDX-License-Identifier: Apache-2.0
//! `GET /v1/profiles/{handle}/share-kit` and `get_share_kit` — one kit, two doors.
//!
//! What the kit SAYS is unit-tested beside its composer (`crates/plugins/share/src/kit.rs`). What
//! only a request through the router can show is the part the API owns: which names get a kit at
//! all, whether the moment card it offers is one the card route will actually serve, and whether
//! the MCP tool hands back the REST value itself rather than a similar one.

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

/// A handle nothing else in the suite holds, inside the 30-character cap.
fn unique(label: &str) -> String {
    let tail = Ulid::new().to_string().to_lowercase();
    format!("{label}-{}", &tail[tail.len() - 12..])
}

/// A seller with a listing, and optionally one slot — settled or still pending.
async fn seller(pool: &PgPool, label: &str, slot: Option<bool>) -> String {
    let handle = unique(label);
    sqlx::query("INSERT INTO account (id, email, handle) VALUES ($1, $2, $3)")
        .bind(Ulid::new().to_string())
        .bind(format!("{handle}@share-kit.test"))
        .bind(&handle)
        .execute(pool)
        .await
        .expect("account");
    sqlx::query(
        "INSERT INTO p_auction.listing (seller, block_nanos, floor_minor, currency)
         VALUES ($1, $2, $3, 'USD')
         ON CONFLICT (seller) DO NOTHING",
    )
    .bind(&handle)
    .bind(3_600_000_000_000i64)
    .bind(5_000i64)
    .execute(pool)
    .await
    .expect("listing");
    if let Some(settled) = slot {
        sqlx::query(
            "INSERT INTO p_auction.slot
               (id, seller, buyer, amount_minor, currency, start_at, end_at, status,
                settled_at, release_state)
             VALUES ($1, $2, $3, $4, 'USD', now() - interval '3 hours', now() - interval '1 hour',
                     'done', $5, 'released')",
        )
        .bind(Ulid::new().to_string())
        .bind(&handle)
        .bind(unique("sk-buy"))
        .bind(48_000i64)
        .bind(settled.then(time::OffsetDateTime::now_utc))
        .execute(pool)
        .await
        .expect("slot");
    }
    handle
}

/// One GET through the real router, with the body decoded when it is JSON.
async fn get(state: &AppState, uri: &str) -> (StatusCode, Value) {
    let response = router(state.clone())
        .oneshot(
            Request::builder()
                .uri(uri)
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 22)
        .await
        .expect("body");
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// `tools/call get_share_kit` through the real router; returns the JSON-RPC `result`.
async fn tool(state: &AppState, handle: &str) -> Value {
    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": "get_share_kit", "arguments": { "handle": handle } },
    });
    let response = router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/mcp")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .expect("request"),
        )
        .await
        .expect("response");
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 22)
        .await
        .expect("body");
    let decoded: Value = serde_json::from_slice(&bytes).expect("a JSON-RPC envelope");
    decoded
        .get("result")
        .cloned()
        .expect("a result, not an error")
}

#[tokio::test]
async fn a_seller_gets_a_kit_and_the_tool_returns_that_same_value() {
    let Some(pool) = pool().await else { return };
    let state = AppState::new(Hub::new()).with_pool(pool.clone());
    let handle = seller(&pool, "sk-one", Some(true)).await;

    let (status, kit) = get(&state, &format!("/v1/profiles/{handle}/share-kit")).await;
    assert_eq!(status, StatusCode::OK, "{kit}");
    let url = kit.get("url").and_then(Value::as_str).expect("a url");
    assert!(url.ends_with(&format!("/@{handle}")), "{url}");
    let origin = url.trim_end_matches(&format!("/@{handle}"));
    assert_eq!(
        kit.pointer("/badge/svg").and_then(Value::as_str),
        Some(format!("{origin}/badge/{handle}.svg").as_str())
    );
    assert_eq!(
        kit.get("intents").and_then(Value::as_array).map(Vec::len),
        Some(4)
    );
    assert!(
        kit.pointer("/qr/svg")
            .and_then(Value::as_str)
            .is_some_and(|svg| svg.starts_with("<svg")),
        "the QR is drawn and inline: {kit}"
    );

    // The tool is the route, called — so the value must be IDENTICAL, not merely the same shape.
    let result = tool(&state, &handle).await;
    assert_eq!(result.get("isError"), Some(&json!(false)), "{result}");
    assert_eq!(
        result.pointer("/structuredContent/data"),
        Some(&kit),
        "the MCP tool and the REST route offered different kits"
    );
}

#[tokio::test]
async fn the_moment_card_is_offered_only_where_the_card_route_serves_it() {
    let Some(pool) = pool().await else { return };
    let state = AppState::new(Hub::new()).with_pool(pool.clone());

    let settled = seller(&pool, "sk-set", Some(true)).await;
    let (_, kit) = get(&state, &format!("/v1/profiles/{settled}/share-kit")).await;
    let card = kit
        .get("moment_card")
        .and_then(Value::as_str)
        .expect("a settled sale offers its card");
    assert!(
        card.ends_with(&format!("/og/moment/{settled}.png")),
        "{card}"
    );
    let (status, _) = get(&state, &format!("/og/moment/{settled}.png")).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the kit linked a card the route refuses"
    );

    // ONE COLUMN APART: the same seller shape with the sale still pending. The kit must not offer
    // the card, AND the card route must refuse it — the pair is what proves the two agree.
    let pending = seller(&pool, "sk-pen", Some(false)).await;
    let (status, kit) = get(&state, &format!("/v1/profiles/{pending}/share-kit")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(kit.get("moment_card"), Some(&Value::Null), "{kit}");
    let (status, _) = get(&state, &format!("/og/moment/{pending}.png")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_name_nobody_holds_gets_no_kit_through_either_door() {
    let Some(pool) = pool().await else { return };
    let state = AppState::new(Hub::new()).with_pool(pool.clone());

    let nobody = unique("sk-nob");
    let (status, _) = get(&state, &format!("/v1/profiles/{nobody}/share-kit")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let result = tool(&state, &nobody).await;
    assert_eq!(result.get("isError"), Some(&json!(true)), "{result}");
    assert!(
        result
            .pointer("/content/0/text")
            .and_then(Value::as_str)
            .is_some_and(|text| text.contains("404")),
        "{result}"
    );

    // The control: a held name on the same database gets a kit, so the 404 is about the name.
    let held = seller(&pool, "sk-hld", None).await;
    let (status, _) = get(&state, &format!("/v1/profiles/{held}/share-kit")).await;
    assert_eq!(status, StatusCode::OK);
}

/// A malformed name is refused on its shape, before any database is asked.
///
/// Runs with no database at all. The control is a well-formed name on the same pool-less state: it
/// gets PAST the shape check and fails on the missing database instead, so the 404 above it is the
/// shape rule and not the state having no pool.
#[tokio::test]
async fn a_malformed_name_is_refused_before_the_database_is_asked() {
    let state = AppState::new(Hub::new());
    let (status, _) = get(&state, "/v1/profiles/NOT_A_HANDLE/share-kit").await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = get(&state, "/v1/profiles/maya-chen/share-kit").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
}

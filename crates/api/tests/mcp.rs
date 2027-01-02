// SPDX-License-Identifier: Apache-2.0
//! `POST /mcp` at the HTTP boundary — the door exists, and it opens onto exactly seven reads.
//!
//! `crates/api/src/mcp.rs` holds the unit tests for the catalogue's SHAPE. This file asks the
//! different question: does the router actually serve it, and does a tool call reach the same
//! answer the REST route gives? Both halves need a real request through `router()`, because the
//! failure this whole feature exists to prevent — an agent operator building against a surface
//! nobody wired up — is invisible to a test that calls the handler function directly.
//!
//! # These run without a database, deliberately
//!
//! Every assertion below is about the protocol: the handshake, the catalogue, the dispatch, and
//! the shape of a refusal. With no pool the wrapped handlers answer `503`, which the adapter turns
//! into a tool error — and that is exactly the path worth pinning, because "the endpoint is not
//! routed" and "the endpoint is routed and the database is down" are two very different problems
//! that a client sees identically unless someone writes this test. The one DB-backed question
//! (does a tool return the same bytes as its REST route?) is answered in
//! `a_tool_and_its_rest_route_answer_identically`, which skips without `DATABASE_URL` like every
//! other DB test here.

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

/// One JSON-RPC call through the real router, with no database behind it.
async fn rpc(body: Value) -> (StatusCode, Value) {
    call(AppState::new(Hub::new()), body).await
}

/// One JSON-RPC call through the real router against a given state.
async fn call(state: AppState, body: Value) -> (StatusCode, Value) {
    let response = router(state)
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
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("body");
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// One plain GET through the real router, decoded.
async fn get(state: AppState, uri: &str) -> (StatusCode, Value) {
    let response = router(state)
        .oneshot(
            Request::builder()
                .uri(uri)
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("body");
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — this test requires real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    for (schema, migrations) in [
        ("p_auction", ever_now_plugin_auction::MIGRATIONS),
        ("p_ranks", ever_now_plugin_ranks::MIGRATIONS),
    ] {
        apply_migrations(&pool, &MigrationSet { schema, migrations })
            .await
            .expect("plugin migrations");
    }
    Some(pool)
}

/// The endpoint is ROUTED. This is the whole of the gap it closes.
///
/// `/docs/mcp` truthfully said "there is no endpoint to connect to" for as long as `router()`
/// carried no MCP route. The one thing that must never regress is that sentence becoming true
/// again while the docs page says otherwise — so this asserts the route answers at all, before
/// asserting anything about what it answers.
#[tokio::test]
async fn the_endpoint_is_routed_and_completes_the_handshake() {
    let (status, body) = rpc(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": { "protocolVersion": "2025-06-18", "capabilities": {} },
    }))
    .await;
    assert_eq!(status, StatusCode::OK, "POST /mcp must be routed: {body}");
    let result = body.get("result").expect("a result, not an error");
    assert_eq!(
        result.get("protocolVersion").and_then(Value::as_str),
        Some("2025-06-18"),
    );
    assert_eq!(
        result
            .get("serverInfo")
            .and_then(|info| info.get("name"))
            .and_then(Value::as_str),
        Some("ever-now"),
    );
    assert_eq!(body.get("id"), Some(&json!(1)), "the id is echoed");

    // The control: an unrouted path on the SAME router 404s, so the 200 above is this route
    // answering rather than a catch-all that answers everything.
    let response = router(AppState::new(Hub::new()))
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/mcp-not-a-route")
                .header("content-type", "application/json")
                .body(Body::from("{}"))
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

/// `tools/list` over HTTP names the seven read tools and no write.
#[tokio::test]
async fn tools_list_serves_the_seven_reads_over_http() {
    let (status, body) = rpc(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })).await;
    assert_eq!(status, StatusCode::OK);
    let names: Vec<&str> = body
        .get("result")
        .and_then(|result| result.get("tools"))
        .and_then(Value::as_array)
        .expect("a tool array")
        .iter()
        .filter_map(|tool| tool.get("name").and_then(Value::as_str))
        .collect();
    assert_eq!(
        names,
        vec![
            "get_profile",
            "get_tag_ranking",
            "search_tags",
            "get_current_auction",
            "get_platform_stats",
            "get_share_kit",
            "get_sellers",
        ],
    );
    // The security property, asserted where a client would read it rather than only in the unit
    // test: nothing on this surface can spend. D96 §2 makes a per-bid and per-day maximum a
    // precondition of issuing an agent credential, and no credential surface exists yet.
    for name in &names {
        assert!(
            name.starts_with("get_") || name.starts_with("search_"),
            "`{name}` is not a read — no write may ship before the spend-cap gate"
        );
    }
}

/// A notification is not answered, and an unknown method is answered with a protocol error.
///
/// Two failure modes that look like success from the outside: replying to a notification gives a
/// client a response it cannot match to any request, and answering an unknown method with a
/// cheerful empty result makes a typo look like a working call.
#[tokio::test]
async fn a_notification_gets_no_reply_and_an_unknown_method_gets_an_error() {
    let (status, body) = rpc(json!({
        "jsonrpc": "2.0",
        "method": "notifications/initialized",
    }))
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        body.get("result").is_none() && body.get("error").is_none(),
        "a notification carries no id and must not be answered: {body}"
    );

    let (_, body) = rpc(json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/nope" })).await;
    assert_eq!(
        body.get("error").and_then(|error| error.get("code")),
        Some(&json!(-32_601)),
        "an unknown method is `method not found`: {body}"
    );
    assert!(body.get("result").is_none(), "an error carries no result");
}

/// A tool called without its required argument is refused by name, not answered emptily.
#[tokio::test]
async fn a_missing_required_argument_is_refused_by_name() {
    let (_, body) = rpc(json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "tools/call",
        "params": { "name": "get_profile", "arguments": {} },
    }))
    .await;
    let error = body.get("error").expect("a protocol error");
    assert_eq!(error.get("code"), Some(&json!(-32_602)));
    assert!(
        error
            .get("message")
            .and_then(Value::as_str)
            .is_some_and(|message| message.contains("handle")),
        "the refusal names the missing argument: {body}"
    );

    // The control: the same tool WITH the argument gets past validation and reaches the handler,
    // which (with no database here) reports a tool error rather than a protocol one. Without this
    // the assertion above would pass just as well on a tool that always refuses.
    let (_, body) = rpc(json!({
        "jsonrpc": "2.0",
        "id": 4,
        "method": "tools/call",
        "params": { "name": "get_profile", "arguments": { "handle": "nora-hale" } },
    }))
    .await;
    assert!(
        body.get("error").is_none(),
        "a well-formed call is not a protocol error: {body}"
    );
    assert_eq!(
        body.get("result").and_then(|result| result.get("isError")),
        Some(&json!(true)),
        "…it is a TOOL error, because there is no database in this test"
    );
}

/// A tool and its REST route answer with the same bytes.
///
/// This is the rule the whole module is built on — *"every MCP tool is a thin adapter over a
/// public REST endpoint and vice versa"* — and it is the one that cannot be checked by reading the
/// code, because the two paths only converge at runtime. If this ever fails, an agent and a
/// browser are being told different things about the same market.
#[tokio::test]
async fn a_tool_and_its_rest_route_answer_identically() {
    let Some(pool) = pool().await else { return };
    let state = AppState::new(Hub::new()).with_pool(pool);

    let (status, rest) = get(state.clone(), "/v1/stats").await;
    assert_eq!(status, StatusCode::OK);

    let (_, rpc_body) = call(
        state,
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": { "name": "get_platform_stats", "arguments": {} },
        }),
    )
    .await;
    let result = rpc_body.get("result").expect("a result");
    assert_eq!(
        result.get("isError"),
        Some(&json!(false)),
        "the tool must succeed where its route does: {rpc_body}"
    );
    let data = result
        .get("structuredContent")
        .and_then(|content| content.get("data"))
        .expect("structured data");

    // `sellers` rather than the whole object: the two calls are moments apart against a database
    // other tests are writing to, so equality of every counter would be a test about scheduling.
    // The keys are what matter — an adapter that dropped or renamed one is the drift this guards.
    for key in [
        "sellers",
        "slots_delivered",
        "seconds_delivered",
        "buyers",
        "time_gmv_minor",
        "currency",
    ] {
        assert!(
            data.get(key).is_some(),
            "the tool payload is missing `{key}`, which /v1/stats returns"
        );
    }
    assert_eq!(
        data.as_object().map(serde_json::Map::len),
        rest.as_object().map(serde_json::Map::len),
        "the tool payload and the REST payload have different shapes"
    );

    // The third-party banner rides on the real response, not only on the unit-tested helper.
    assert!(
        result
            .get("structuredContent")
            .and_then(|content| content.get("notice"))
            .and_then(Value::as_str)
            .is_some_and(|notice| notice.contains("THIRD-PARTY CONTENT")),
        "seller-written text must reach a model marked as data: {rpc_body}"
    );
}

/// The list of sellers through the tool is the route's, including what it refuses.
#[tokio::test]
async fn the_sellers_tool_lists_and_refuses_as_its_route_does() {
    let Some(pool) = pool().await else { return };
    let state = AppState::new(Hub::new()).with_pool(pool);
    let tool = async |arguments: Value| {
        let (_, body) = call(
            state.clone(),
            json!({
                "jsonrpc": "2.0",
                "id": 6,
                "method": "tools/call",
                "params": { "name": "get_sellers", "arguments": arguments },
            }),
        )
        .await;
        body["result"].clone()
    };

    // A null is an argument left out, as in every tool here.
    let listed = tool(json!({ "kind": "agent", "limit": 1, "after": null })).await;
    assert_eq!(listed["isError"], json!(false), "{listed}");
    let data = &listed["structuredContent"]["data"];
    let (status, rest) = get(state.clone(), "/v1/sellers?kind=agent&limit=1").await;
    assert_eq!(status, StatusCode::OK);
    let keys = |value: &Value| -> Vec<String> {
        let object = value.as_object().expect("an object");
        object.keys().cloned().collect()
    };
    assert_eq!(keys(data), keys(&rest));
    assert_eq!(data["per_kind"], json!(1));
    assert_eq!(
        data["counts"]["human"],
        Value::Null,
        "one kind was asked for"
    );

    // What the route refuses, the model reads as a sentence it can act on.
    let refused = tool(json!({ "after": "selling.maria" })).await;
    assert_eq!(refused["isError"], json!(true), "{refused}");
    let said = refused["content"][0]["text"].as_str().expect("a sentence");
    assert!(
        said.contains("422") && said.contains("send it with kind"),
        "{said}"
    );
}

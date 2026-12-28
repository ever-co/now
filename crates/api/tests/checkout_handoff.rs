// SPDX-License-Identifier: Apache-2.0
//! The checkout hand-off (spec 043) against real Postgres, the fake
//! rail and the assembled router: a seller's own front sends a buyer here with a `ref` and a
//! `return_to`, and the buyer is offered the way back afterwards.
//!
//! What is held here is the server's half, which is the whole of the open-redirect question:
//!
//! - a hand-off purchase stores the reference and the validated address, and the state read —
//!   the only thing the return page builds its link from — reports the address and the host to
//!   name it by (A1, FR-008); the rail is still sent back to Ever Now's own page (FR-007);
//! - a hostile address is refused `422 return_not_allowed` before the rail is called and before a
//!   row is written (A3), and so is any address on a checkout that names no seller (FR-005);
//! - the same idempotency key under another return address is another request (A10);
//! - an origin the deployment stopped naming stops being offered on checkouts already prepared,
//!   and nothing the reader puts in the query changes what is offered (A9, A5).
//!
//! Each refusal has its control beside it: the address that IS accepted, the read that DOES offer.
//! The parsing rule's own corpus is `ever_now_api::handoff`'s unit test; the browser's half is
//! `apps/web/src/checkout.test.ts`.
//!
//! These require Postgres and skip without `DATABASE_URL`, like every integration test here.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    clippy::too_many_lines,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use ever_now_api::handoff::ReturnOrigins;
use ever_now_api::{AppState, plugins, router};
use ever_now_checkout::LEGAL_VERSIONS;
use ever_now_core::{Currency, Money};
use ever_now_db::{PgPool, apply as apply_migrations, connect};
use ever_now_plugin_auction::fixed::{HourOffer, ListingMode, Pricing};
use ever_now_plugin_payments_fake::FakeRail;
use ever_now_realtime::Hub;
use serde_json::{Value, json};
use sqlx::{Acquire as _, Row as _};
use time::Duration;
use tower::ServiceExt as _;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — whether a return \
             address can send a buyer to somebody else's site must not be skipped silently"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 8).await.expect("unreachable database");
    for set in plugins::migration_sets() {
        apply_migrations(&pool, &set).await.expect("migrations");
    }
    Some(pool)
}

fn unique(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() % 1_000_000_000)
        .unwrap_or_default();
    format!("{label}{nanos}x{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// A state with the fake rail and the test sellers' return origins.
async fn app_state() -> Option<(AppState, Arc<FakeRail>)> {
    let rail = Arc::new(FakeRail::new());
    let state = AppState::new(Hub::new())
        .with_pool(pool().await?)
        .with_checkout(ever_now_checkout::CheckoutDeps {
            backend: Arc::new(ever_now_checkout::backend::FakeBackend::new(Arc::clone(
                &rail,
            ))),
            scope: ever_now_plugin_host::MoneyScope::from_parts(None, None).expect("scope"),
            web_url: "https://now.test".to_owned(),
        })
        .with_handoff_origins(
            ReturnOrigins::from_config(Some(
                "https://app.ever.tech,https://ever.tech,https://ever.co",
            ))
            .expect("test origins"),
        );
    Some((state, rail))
}

/// A seller at $29/h, in one-hour blocks: at a fixed price with a 10-hour offer, or by auction.
async fn list(pool: &PgPool, fixed_price: bool) -> String {
    let seller = unique("handoff").to_lowercase();
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    ever_now_plugin_auction::store::upsert_listing(
        &mut tx,
        &seller,
        Duration::hours(1),
        Money::from_minor(2_900, Currency::Usd),
        Duration::ZERO,
        false,
    )
    .await
    .expect("a listing");
    if fixed_price {
        ever_now_plugin_auction::store::set_pricing(
            &mut tx,
            &seller,
            &Pricing {
                mode: ListingMode::FixedPrice,
                list_price: Some(Money::from_minor(2_900, Currency::Usd)),
                offers: vec![HourOffer {
                    hours: 10,
                    discount_bps: 0,
                }],
                billing_mode: None,
            },
        )
        .await
        .expect("pricing");
    }
    tx.commit().await.expect("commit");
    seller
}

/// A purchase of one block of `seller`'s time by a new buyer, plus whatever `extra` adds.
fn purchase(seller: &str, key: &str, extra: &Value) -> Value {
    let mut body = json!({
        "kind": "purchase",
        "seller": seller,
        "offer": "block",
        "email": format!("{}@buyer.test", unique("b")),
        "idempotency_key": key,
        "accept": { "tos": LEGAL_VERSIONS.tos, "privacy": LEGAL_VERSIONS.privacy },
    });
    for (name, value) in extra.as_object().expect("an object") {
        body[name] = value.clone();
    }
    body
}

async fn send(state: &AppState, request: Request<Body>) -> (StatusCode, Value, String) {
    let response = router(state.clone())
        .oneshot(request)
        .await
        .expect("the router answers");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("a body");
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let value = serde_json::from_str(&text).unwrap_or(Value::Null);
    (status, value, text)
}

async fn post(state: &AppState, body: &Value) -> (StatusCode, Value, String) {
    send(
        state,
        Request::builder()
            .method("POST")
            .uri("/v1/checkout/intents")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .expect("a request"),
    )
    .await
}

/// The state read, as the sheet and the return page make it, with whatever `query` adds.
async fn read(state: &AppState, prepared: &Value, query: &str) -> Value {
    let (status, value, text) = send(
        state,
        Request::builder()
            .uri(format!(
                "/v1/checkout/intents/{}?token={}{query}",
                prepared["checkout_id"].as_str().expect("an id"),
                prepared["public_token"].as_str().expect("a token"),
            ))
            .body(Body::empty())
            .expect("a request"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    value
}

/// What the row keeps of the hand-off: (reference, return address).
async fn stored(pool: &PgPool, checkout_id: &str) -> (Option<String>, Option<String>) {
    let row = sqlx::query("SELECT engagement_ref, return_to FROM checkout_intent WHERE id = $1")
        .bind(checkout_id)
        .fetch_one(pool)
        .await
        .expect("the checkout");
    (row.get("engagement_ref"), row.get("return_to"))
}

async fn checkouts_of(pool: &PgPool, seller: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*)::BIGINT FROM checkout_intent WHERE seller = $1")
        .bind(seller)
        .fetch_one(pool)
        .await
        .expect("count")
}

const BACK: &str = "https://app.ever.tech/hires/01JDQ3X8F2?tab=mine";

#[tokio::test]
async fn a_hand_off_purchase_keeps_the_reference_and_the_way_back_and_the_read_reports_both() {
    let Some((state, _rail)) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool").clone();
    let seller = list(&pool, true).await;

    // Written the way a person types a host; stored the way the parser reads it.
    let (status, prepared, text) = post(
        &state,
        &purchase(
            &seller,
            &unique("k"),
            &json!({
                "ref": "etr-01jdq3x8f2-k7m4",
                "return_to": "https://APP.Ever.Tech/hires/01JDQ3X8F2?tab=mine",
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    assert_eq!(prepared["return_to"], BACK);
    assert_eq!(prepared["return_label"], "app.ever.tech");
    // The rail is sent back to Ever Now's own page, never to the seller's address (FR-007).
    let rail_return = prepared["return_url"].as_str().expect("a return url");
    assert!(
        rail_return.starts_with("https://now.test/pay/return?checkout="),
        "{rail_return}"
    );
    assert!(!rail_return.contains("ever.tech"), "{rail_return}");
    let id = prepared["checkout_id"].as_str().expect("an id");
    assert_eq!(
        stored(&pool, id).await,
        (
            Some("etr-01jdq3x8f2-k7m4".to_owned()),
            Some(BACK.to_owned())
        )
    );

    // What the return page reads, and all it reads the way back from.
    let read_back = read(&state, &prepared, "").await;
    assert_eq!(read_back["return_to"], BACK);
    assert_eq!(read_back["return_label"], "app.ever.tech");
    assert_eq!(read_back["state"], "pending");
    // Neither the reference nor the address back is a fact about the buyer.
    assert!(!read_back.to_string().contains("@buyer.test"));

    // The control: the same purchase from a plain link keeps neither and reports neither, as
    // nulls — keys a reader can rely on, not fields that come and go.
    let (status, plain, text) = post(&state, &purchase(&seller, &unique("k"), &json!({}))).await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    assert!(plain["return_to"].is_null() && plain["return_label"].is_null());
    let id = plain["checkout_id"].as_str().expect("an id");
    assert_eq!(stored(&pool, id).await, (None, None));
    let read_back = read(&state, &plain, "").await;
    let keys = read_back.as_object().expect("an object");
    assert!(keys.contains_key("return_to") && keys.contains_key("return_label"));
    assert!(read_back["return_to"].is_null() && read_back["return_label"].is_null());
    // An empty value is no value, as for the reference.
    let (status, empty, text) = post(
        &state,
        &purchase(&seller, &unique("k"), &json!({ "return_to": "" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    assert!(empty["return_to"].is_null());
}

#[tokio::test]
async fn a_hostile_return_address_is_refused_before_the_rail_is_called_and_nothing_is_stored() {
    let Some((state, rail)) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool").clone();
    let seller = list(&pool, true).await;
    let prepared_before = rail.prepared_count();

    let long = format!("https://app.ever.tech/{}", "a".repeat(1_024));
    for address in [
        "https://app.ever.tech.evil.example",
        "https://evil.example/?u=https://app.ever.tech",
        "https://app.ever.tech@evil.example",
        "https://app.ever.tech\\@evil.example",
        "//app.ever.tech",
        "javascript:alert(1)",
        "data:text/html,x",
        "http://app.ever.tech",
        "https://app.ever.tech:8443",
        "https://app.ever.tech.",
        "https://\u{0435}ver.tech/",
        "https://127.0.0.1",
        long.as_str(),
    ] {
        let (status, _, text) = post(
            &state,
            &purchase(&seller, &unique("k"), &json!({ "return_to": address })),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{address}: {text}"
        );
        assert!(text.contains("return_not_allowed"), "{address}: {text}");
    }
    assert_eq!(
        rail.prepared_count(),
        prepared_before,
        "no refused address reached the rail"
    );
    assert_eq!(checkouts_of(&pool, &seller).await, 0, "and none left a row");

    // The control: the address that IS one of the deployment's is accepted by the same route, and
    // it does reach the rail and does leave a row.
    let (status, accepted, text) = post(
        &state,
        &purchase(
            &seller,
            &unique("k"),
            &json!({ "return_to": "https://APP.Ever.Tech/hires/x" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    assert_eq!(accepted["return_to"], "https://app.ever.tech/hires/x");
    assert_eq!(rail.prepared_count(), prepared_before + 1);
    assert_eq!(checkouts_of(&pool, &seller).await, 1);
}

#[tokio::test]
async fn a_return_address_is_for_a_purchase_or_a_bid_on_a_seller_and_for_nothing_else() {
    let Some((state, rail)) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool").clone();
    let prepared_before = rail.prepared_count();

    // A rank claim names no seller: there is nobody's front to go back to.
    let claim = json!({
        "kind": "claim",
        "tag": "rust",
        "market": "human",
        "handle": unique("claimer").to_lowercase(),
        "amount_minor": 2_500,
        "email": format!("{}@buyer.test", unique("c")),
        "idempotency_key": unique("k"),
        "accept": { "tos": LEGAL_VERSIONS.tos, "privacy": LEGAL_VERSIONS.privacy },
        "return_to": BACK,
    });
    let (status, _, text) = post(&state, &claim).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    assert!(text.contains("return_not_allowed"), "{text}");
    assert_eq!(rail.prepared_count(), prepared_before);

    // The control: a bid on a seller's auction carries one, exactly as a purchase does.
    let seller = list(&pool, false).await;
    let bid = json!({
        "kind": "bid",
        "seller": seller,
        "amount_minor": 6_500,
        "email": format!("{}@buyer.test", unique("b")),
        "idempotency_key": unique("k"),
        "accept": { "tos": LEGAL_VERSIONS.tos, "privacy": LEGAL_VERSIONS.privacy },
        "ref": "etr-bid-1",
        "return_to": BACK,
    });
    let (status, prepared, text) = post(&state, &bid).await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    assert_eq!(prepared["return_to"], BACK);
    let id = prepared["checkout_id"].as_str().expect("an id");
    assert_eq!(
        stored(&pool, id).await,
        (Some("etr-bid-1".to_owned()), Some(BACK.to_owned()))
    );
}

#[tokio::test]
async fn the_same_key_under_another_return_address_is_another_request() {
    let Some((state, _rail)) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool").clone();
    let seller = list(&pool, true).await;
    let key = unique("k");
    let first = purchase(&seller, &key, &json!({ "ref": "etr-1", "return_to": BACK }));
    let (status, prepared, text) = post(&state, &first).await;
    assert_eq!(status, StatusCode::CREATED, "{text}");

    // The control: the same body again is the stored preparation.
    let (status, replay, text) = post(&state, &first).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(replay["checkout_id"], prepared["checkout_id"]);
    assert_eq!(replay["replayed"], true);
    assert_eq!(replay["return_to"], BACK);

    // Another address, or none, under the same key: refused, never answered with the first one's
    // checkout and the second address silently dropped.
    for other in [json!("https://ever.co/@ever-tech"), Value::Null] {
        let mut body = first.clone();
        if other.is_null() {
            body.as_object_mut().expect("an object").remove("return_to");
        } else {
            body["return_to"] = other.clone();
        }
        let (status, _, text) = post(&state, &body).await;
        assert_eq!(status, StatusCode::CONFLICT, "{other}: {text}");
    }
    assert_eq!(checkouts_of(&pool, &seller).await, 1);
}

#[tokio::test]
async fn the_way_back_is_the_records_and_only_while_the_deployment_still_names_its_origin() {
    let Some((state, _rail)) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool").clone();
    let seller = list(&pool, true).await;
    let (status, prepared, text) = post(
        &state,
        &purchase(&seller, &unique("k"), &json!({ "return_to": BACK })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{text}");

    // Whatever the reader adds to the query, the answer is the record's.
    for query in [
        "&return_to=https%3A%2F%2Fevil.example%2F",
        "&return=https%3A%2F%2Fevil.example%2F&return_label=evil.example",
    ] {
        let read_back = read(&state, &prepared, query).await;
        assert_eq!(read_back["return_to"], BACK, "{query}");
        assert_eq!(read_back["return_label"], "app.ever.tech", "{query}");
        assert!(!read_back.to_string().contains("evil.example"));
    }

    // The deployment stops naming the origin: the checkout prepared under it offers no way back,
    // and a new checkout naming it is refused.
    let narrowed = state
        .clone()
        .with_handoff_origins(ReturnOrigins::from_config(Some("https://ever.co")).expect("one"));
    let read_back = read(&narrowed, &prepared, "").await;
    assert!(
        read_back["return_to"].is_null() && read_back["return_label"].is_null(),
        "{read_back}"
    );
    let (status, _, text) = post(
        &narrowed,
        &purchase(&seller, &unique("k"), &json!({ "return_to": BACK })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    // And a deployment that names none honours none.
    let closed = state.clone().with_handoff_origins(ReturnOrigins::none());
    assert!(read(&closed, &prepared, "").await["return_to"].is_null());

    // The control: named again, it is offered again — the record never changed.
    let read_back = read(&state, &prepared, "").await;
    assert_eq!(read_back["return_to"], BACK);
    let id = prepared["checkout_id"].as_str().expect("an id");
    assert_eq!(stored(&pool, id).await.1.as_deref(), Some(BACK));
    // A deployment's own list is what decides, whatever the defaults are.
    let staging = state.clone().with_handoff_origins(
        ReturnOrigins::from_config(Some("https://app-stage.ever.tech")).expect("one"),
    );
    let (status, staged, text) = post(
        &staging,
        &purchase(
            &seller,
            &unique("k"),
            &json!({ "return_to": "https://app-stage.ever.tech/hires/1" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    assert_eq!(staged["return_label"], "app-stage.ever.tech");
}

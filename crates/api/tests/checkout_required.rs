// SPDX-License-Identifier: Apache-2.0
//! The direct money lanes shut when this deployment takes payment at a checkout.
//!
//! Under a real rail, `POST /v1/sellers/{s}/bids` and `POST /v1/tags/{slug}/claims` would book a
//! `Hold` with **no payment behind it**. The worker would then have to authorise it off-session
//! against a saved instrument, and at launch nobody has one — so the movement parks and the buyer
//! never hears about it. `402` with the checkout's address is the honest refusal.
//!
//! Under the demo fake the lanes stay open, byte for byte as before, which is what keeps the
//! existing e2e suite running unchanged. That posture is the CONTROL in every test here: without
//! it, "the lane is shut" would be indistinguishable from "the route is broken".
//!
//! The router is assembled in-process and driven with `oneshot`, so both postures are asserted in
//! one binary with no port, no socket, and no process-environment race.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "assertions in tests are the point; a failed expect IS the test failing"
)]

use axum::body::Body;
use axum::http::{Request, StatusCode};
use ever_now_api::{AppState, router};
use ever_now_realtime::Hub;
use serde_json::{Value, json};
use tower::ServiceExt as _;

/// The demo posture: a rail is present but the direct lanes stay open.
fn demo() -> AppState {
    AppState::new(Hub::new()).with_require_auth(false)
}

/// The launch posture: payment happens at the checkout.
fn checkout_only() -> AppState {
    AppState::new(Hub::new())
        .with_require_auth(false)
        .with_checkout_required(true)
}

fn post(path: &str, payload: &Value) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(path)
        .header("content-type", "application/json")
        .body(Body::from(payload.to_string()))
        .expect("a well-formed request")
}

async fn send(state: &AppState, request: Request<Body>) -> (StatusCode, String) {
    let response = router(state.clone())
        .oneshot(request)
        .await
        .expect("the router cannot fail");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .expect("a response body");
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

fn bid_body() -> Value {
    json!({
        "bidder": "someone",
        "amount_minor": 6_500,
        "currency": "USD",
        "idempotency_key": "01J-direct-bid",
    })
}

fn claim_body() -> Value {
    json!({
        "seller": "someone",
        "amount_minor": 2_500,
        "currency": "USD",
        "market": "human",
        "locale": "",
        "idempotency_key": "01J-direct-claim",
    })
}

#[tokio::test]
async fn the_direct_bid_lane_is_shut_when_payment_happens_at_the_checkout() {
    let (status, body) = send(
        &checkout_only(),
        post("/v1/sellers/maria/bids", &bid_body()),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::PAYMENT_REQUIRED,
        "a bid with no payment behind it must be refused, not booked"
    );
    assert!(
        body.contains("/v1/checkout/intents"),
        "the refusal must say where to pay, got: {body}"
    );

    // The control. The SAME request in the demo posture is not refused with 402 — it gets as far
    // as needing a database, which is a different failure entirely. Without this, the assertion
    // above would hold just as well for a route that had been deleted.
    let (status, _) = send(&demo(), post("/v1/sellers/maria/bids", &bid_body())).await;
    assert_ne!(
        status,
        StatusCode::PAYMENT_REQUIRED,
        "the demo posture must leave the direct lane open — the existing suite depends on it"
    );
    assert_eq!(
        status,
        StatusCode::SERVICE_UNAVAILABLE,
        "with no database the open lane answers 503, which is what proves it was reached"
    );
}

#[tokio::test]
async fn the_direct_claim_lane_is_shut_when_payment_happens_at_the_checkout() {
    let (status, body) = send(
        &checkout_only(),
        post("/v1/tags/rust/claims", &claim_body()),
    )
    .await;
    assert_eq!(status, StatusCode::PAYMENT_REQUIRED);
    assert!(
        body.contains("/v1/checkout/intents"),
        "the refusal must say where to pay, got: {body}"
    );

    let (status, _) = send(&demo(), post("/v1/tags/rust/claims", &claim_body())).await;
    assert_eq!(
        status,
        StatusCode::SERVICE_UNAVAILABLE,
        "the demo posture must leave the direct lane open"
    );
}

/// The checkout entry answers `503` rather than pretending when no rail was configured — and the
/// refusal is about the RAIL, not about the route being absent.
#[tokio::test]
async fn the_checkout_entry_says_so_when_this_deployment_has_no_rail() {
    let (status, body) = send(
        &demo(),
        post(
            "/v1/checkout/intents",
            &json!({
                "kind": "bid",
                "seller": "maria",
                "amount_minor": 6_500,
                "email": "b@x.test",
                "idempotency_key": "01J-no-rail",
                "accept": { "tos": "2026-09-01", "privacy": "2026-09-01" },
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        body.contains("database") || body.contains("checkout rail"),
        "the refusal must name what is missing, got: {body}"
    );

    // The control: the route EXISTS. A typo'd path answers 404, so the 503 above is the handler
    // speaking rather than the fallback.
    let (status, _) = send(&demo(), post("/v1/checkout/intent", &json!({}))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// The legal versions a payment page must display are served, so a stale page can find out before
/// the buyer types a card rather than after.
#[tokio::test]
async fn the_current_legal_versions_are_served_without_a_database() {
    let response = router(demo())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/v1/checkout/terms")
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("the router cannot fail");
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .expect("body");
    let terms: Value = serde_json::from_slice(&bytes).expect("json");
    for field in ["tos", "privacy", "disclosures"] {
        assert!(
            terms[field].as_str().is_some_and(|v| !v.is_empty()),
            "`{field}` must be served; a page cannot tell it is stale without one"
        );
    }
}

/// The posture rides on the same response, because the web decides how to render a purchase
/// control from it — Payment Element or direct POST — and only this process knows the answer.
///
/// Both halves are asserted in both postures. Asserting only "the launch posture says required"
/// would pass just as well if the field were hard-coded `true`, and a page that always renders the
/// checkout would then meet a `503` on a deployment that has no rail.
#[tokio::test]
async fn the_terms_state_which_lanes_this_deployment_takes_payment_on() {
    async fn posture(state: AppState) -> Value {
        let response = router(state)
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/v1/checkout/terms")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("the router cannot fail");
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .expect("body");
        serde_json::from_slice(&bytes).expect("json")
    }

    // No rail installed in either posture here (a rail needs a database and a provider), so the
    // page is told so — and would render its direct control rather than a checkout that is `503`.
    let open = posture(demo()).await;
    assert_eq!(open["checkout"], json!(false));
    assert_eq!(open["required"], json!(false));

    // The control: `required` follows the flag, so the field is reporting rather than asserting.
    let shut = posture(checkout_only()).await;
    assert_eq!(shut["checkout"], json!(false));
    assert_eq!(shut["required"], json!(true));
}

/// The LAUNCH posture: the sign-in gate on and a payment rail configured — both at once.
///
/// Nothing in this file or in `require_auth.rs` covered the combination, which is how the defect
/// below survived: each suite held one flag and the interaction between them was untested, while
/// the interaction is the only posture a real deployment runs in (`main.rs` sets
/// `with_checkout_required(!composed.fake)` and `EVER_NOW_REQUIRE_AUTH` cannot be turned off).
fn launch() -> AppState {
    AppState::new(Hub::new())
        .with_require_auth(true)
        .with_checkout_required(true)
}

/// **The payment door is named before the sign-in door.**
///
/// An agent arriving with no credential on the launch posture would otherwise get `401 sign in to
/// bid` — a dead end that names no way forward, on a deployment whose purchase route accepts no
/// credential at all. The checkout is how an account is BORN, so answering "sign in first" tells
/// the caller to do the thing that route exists to make unnecessary.
///
/// The control is what makes this a statement about ordering rather than about the 402 existing at
/// all: where NO rail is configured there is no door to point at, and the same credential-free
/// request still gets the 401.
#[tokio::test]
async fn a_credential_free_caller_is_sent_to_the_checkout_rather_than_to_a_dead_end() {
    for (lane, body) in [
        ("/v1/sellers/maria/bids", bid_body()),
        ("/v1/tags/rust/claims", claim_body()),
    ] {
        let (status, body_text) = send(&launch(), post(lane, &body)).await;
        assert_eq!(
            status,
            StatusCode::PAYMENT_REQUIRED,
            "{lane}: a caller with no credential must be shown the door, got: {body_text}"
        );
        // The token is a FIELD now, which is what this assertion always wanted. Its own message
        // said so — "an agent needs a stable token to branch on" — while the only way to read it
        // was `starts_with` on prose, so any edit that improved the sentence would have broken
        // every client silently. `problem.rs` lifts it into `code` and leaves the sentence exactly
        // as it was, which is why the second assertion below still holds on the raw text.
        let document: serde_json::Value =
            serde_json::from_str(&body_text).unwrap_or_else(|error| {
                panic!("{lane}: the refusal is not a problem document ({error}): {body_text}")
            });
        assert_eq!(
            document["code"], "payment_required",
            "{lane}: an agent needs a stable token to branch on, got: {body_text}"
        );
        // And the envelope is the one RFC 9457 names, so a generated client parses it rather than
        // special-casing this API.
        assert_eq!(document["status"], 402, "{lane}: {body_text}");
        assert_eq!(document["title"], "Payment Required", "{lane}: {body_text}");
        assert!(
            body_text.contains("/v1/checkout/intents"),
            "{lane}: the refusal must say where to pay, got: {body_text}"
        );
        assert!(
            body_text.contains("no credential"),
            "{lane}: and that the door needs none, got: {body_text}"
        );

        // 🛑 The control. With the gate on and NO rail, the same request is still `401`: the rule
        // is about which refusal a caller hears where a payment door exists, and it opens nothing.
        // Without this assertion the test would also pass against a build that had simply deleted
        // the sign-in gate.
        let gated = AppState::new(Hub::new()).with_require_auth(true);
        let (status, body_text) = send(&gated, post(lane, &body)).await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "{lane}: with no checkout to point at, the sign-in gate answers exactly as before: {body_text}"
        );
    }
}

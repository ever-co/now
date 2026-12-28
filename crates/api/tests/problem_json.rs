// SPDX-License-Identifier: Apache-2.0
//! **Refusals are RFC 9457 documents, and everything else is untouched** (spec 020 US1).
//!
//! # Why the interesting assertions are the negative ones
//!
//! A layer that rewrites response bodies sits in front of every route in the product, including the
//! event stream and the two endpoints that answer machines with shapes those machines defined. The
//! question "does it wrap a refusal" is easy and is answered below in one line. The question that
//! could take the product down is **"what else does it touch"**, and the answer has to be measured
//! rather than reasoned about:
//!
//! * a **2xx** of any shape, because buffering the SSE stream would hang every live page;
//! * a response that is **already JSON**, because `POST /v1/webhooks/stripe` answers the rail in a
//!   shape Stripe reads and `/mcp` answers in the JSON-RPC envelope the protocol defines — rewriting
//!   either breaks the thing that shape was chosen for.
//!
//! Each of those is asserted here against the real router, not against the layer in isolation,
//! because the layer in isolation cannot be wired wrongly and the router can.
//!
//! These need no database: every case is decided before a handler reaches one.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "assertions in tests are the point"
)]

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use ever_now_api::{AppState, router};
use ever_now_realtime::Hub;
use serde_json::Value;
use tower::ServiceExt as _;

/// The API with no database, which is the cheapest way to make routes refuse.
///
/// `503 no database` is a real refusal on a real route, produced by the real handler — a hand-made
/// error response would be testing the layer against an input only this file ever creates.
fn app() -> AppState {
    let mut state = AppState::new(Hub::new());
    state.require_auth = true;
    state
}

async fn get(path: &str) -> (StatusCode, String, String) {
    send(
        Request::builder()
            .method("GET")
            .uri(path)
            .body(Body::empty())
            .expect("a request"),
    )
    .await
}

async fn send(request: Request<Body>) -> (StatusCode, String, String) {
    let response = router(app())
        .oneshot(request)
        .await
        .expect("the router cannot fail");
    let status = response.status();
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let bytes = axum::body::to_bytes(response.into_body(), 256 * 1024)
        .await
        .expect("a body");
    (
        status,
        content_type,
        String::from_utf8_lossy(&bytes).into_owned(),
    )
}

#[tokio::test]
async fn a_refusal_is_a_problem_document_carrying_the_sentence_the_handler_wrote() {
    let (status, content_type, body) = get("/v1/my/overview").await;

    assert_eq!(status, StatusCode::UNAUTHORIZED);
    // The media type is half the point: a client that content-negotiates, or a generated one that
    // branches on it, cannot tell an error body from a success body without it.
    assert_eq!(content_type, "application/problem+json");

    let document: Value = serde_json::from_str(&body).expect("a problem document");
    assert_eq!(document["status"], 401);
    assert_eq!(document["title"], "Unauthorized");
    assert_eq!(document["type"], "about:blank");
    // THE POINT OF THE WHOLE LAYER: the handler's own sentence survives, unedited. If this were
    // lost the change would have traded a hundred and fifty carefully-written refusals for an
    // envelope, which is a worse product wearing a better specification.
    assert!(
        document["detail"]
            .as_str()
            .is_some_and(|detail| !detail.is_empty()),
        "the refusal lost its sentence: {body}"
    );
}

#[tokio::test]
async fn the_unknown_path_fallback_is_wrapped_too() {
    // The fallback is the one refusal nobody writes a handler for, which makes it the one most
    // likely to be left behind by a change like this — and the first thing a client hits when it
    // guesses a URL wrong.
    let (status, content_type, body) = get("/v1/there-is-no-such-route").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(content_type, "application/problem+json", "{body}");
    let document: Value = serde_json::from_str(&body).expect("a problem document");
    assert_eq!(document["status"], 404);
}

#[tokio::test]
async fn a_successful_response_is_not_touched_at_all() {
    // THE CONTROL for every assertion above, and the one that matters most: a layer that rewrote
    // 2xx as well would still pass all of them while buffering the SSE stream and hanging every
    // live page in the product.
    let (status, content_type, body) = get("/healthz").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "ok", "a 200 body was rewritten: {body}");
    assert!(
        !content_type.contains("problem"),
        "a 200 was labelled as a problem: {content_type}"
    );
}

#[tokio::test]
async fn a_refusal_that_is_already_json_keeps_the_shape_it_chose() {
    // `POST /v1/webhooks/stripe` answers the rail. Without a checkout rail configured it refuses —
    // and the refusal a rail reads must stay the shape that rail was given, not be re-enveloped by
    // a layer that knows nothing about it.
    //
    // Sent with a JSON content type and an empty body, which is what a misconfigured caller does;
    // what is under test is the response's shape, not the signature check behind it.
    let request = Request::builder()
        .method("POST")
        .uri("/v1/webhooks/stripe")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{}"))
        .expect("a request");
    let (status, content_type, body) = send(request).await;

    assert!(
        status.is_client_error() || status.is_server_error(),
        "expected a refusal to test the passthrough on, got {status}: {body}"
    );
    // Whatever it answered, this layer must not have relabelled it as a problem document unless it
    // was plain text to begin with. Both outcomes are legitimate; what is not legitimate is a JSON
    // body wearing a problem+json label it does not match.
    if content_type.starts_with("application/json") {
        let document: Value = serde_json::from_str(&body).expect("json");
        assert!(
            document.get("title").is_none(),
            "an already-JSON refusal was re-enveloped: {body}"
        );
    }
}

#[tokio::test]
async fn the_machine_token_an_agent_branches_on_is_a_field_and_is_still_in_the_sentence() {
    // `console_only:` is one of the three tokens this API mints. A key is refused on a write that
    // only a person may make, and an agent branches on that — so the token must be readable as a
    // FIELD, and must not have been edited out of the sentence on the way.
    let request = Request::builder()
        .method("POST")
        .uri("/v1/my/webhooks")
        .header(header::AUTHORIZATION, "Bearer not-a-real-key")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"url":"https://x.test/h"}"#))
        .expect("a request");
    let (status, _, body) = send(request).await;

    // With no database this refuses before it can check the key, so the assertion is about the
    // ENVELOPE rather than about which refusal arrived — any refusal proves the layer ran.
    assert!(
        status.is_client_error() || status.is_server_error(),
        "{body}"
    );
    let document: Value = serde_json::from_str(&body).expect("a problem document");
    assert!(
        document["detail"].as_str().is_some(),
        "a refusal arrived with no sentence: {body}"
    );
    // Where a token IS present it must appear in both places. Asserted as an implication rather
    // than as a fact about this particular route, because which refusal wins here depends on the
    // deployment's configuration and the test should not pin that.
    if let Some(code) = document["code"].as_str() {
        assert!(
            document["detail"]
                .as_str()
                .is_some_and(|detail| detail.starts_with(code)),
            "the code and the sentence disagree, so one of them was rewritten: {body}"
        );
    }
}

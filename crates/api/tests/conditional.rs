// SPDX-License-Identifier: Apache-2.0
//! **A repeat read costs a header, and the event stream is never touched** (spec 020 US1).
//!
//! # The assertion that matters and the one that could take the product down
//!
//! "A second identical GET answers 304" is the feature, and it is three lines. The dangerous
//! question is what the layer does to a response it was never meant to see — above all the SSE
//! stream, which has no end: buffering it to hash it would hold the connection open for ever, one
//! hung request per subscriber, and every live page in the product waits on one of those.
//!
//! `etag.rs` guards that by reading the body's size hint BEFORE touching the body, and a stream has
//! no upper hint. This file proves the guard rather than trusting it — with a real request to the
//! real route through the real router, and a timeout, because the failure mode under test is
//! "never returns" and a test that would also never return proves nothing.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "assertions in tests are the point"
)]

use std::time::Duration;

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use ever_now_api::{AppState, router};
use ever_now_realtime::Hub;
use tower::ServiceExt as _;

fn app() -> AppState {
    let mut state = AppState::new(Hub::new());
    state.require_auth = true;
    state
}

/// One request, with an optional `If-None-Match`.
async fn get(path: &str, if_none_match: Option<&str>) -> (StatusCode, Option<String>, usize) {
    let mut builder = Request::builder().method("GET").uri(path);
    if let Some(value) = if_none_match {
        builder = builder.header(header::IF_NONE_MATCH, value);
    }
    let response = router(app())
        .oneshot(builder.body(Body::empty()).expect("a request"))
        .await
        .expect("the router cannot fail");
    let status = response.status();
    let tag = response
        .headers()
        .get(header::ETAG)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("a body");
    (status, tag, bytes.len())
}

#[tokio::test]
async fn a_repeat_read_answers_304_with_no_body() {
    // `/healthz` is the one 200 this suite can produce with no database, and it is a perfectly
    // ordinary cacheable GET as far as the layer is concerned.
    let (status, tag, length) = get("/healthz", None).await;
    assert_eq!(status, StatusCode::OK);
    let tag = tag.expect("a 200 GET must carry an ETag for a client to revalidate with");
    assert!(length > 0, "the first read returned no body");

    let (status, echoed, length) = get("/healthz", Some(&tag)).await;
    assert_eq!(
        status,
        StatusCode::NOT_MODIFIED,
        "a conditional read of unchanged bytes must not resend them"
    );
    assert_eq!(
        length, 0,
        "a 304 carried a body, which is the one thing it may not do"
    );
    // The tag rides along, so a client that re-reads it does not have to remember the one it sent.
    assert_eq!(echoed.as_deref(), Some(tag.as_str()));
}

#[tokio::test]
async fn a_stale_validator_gets_the_whole_answer() {
    // THE CONTROL for the test above, and the failure it guards against is the quietest one this
    // layer can have: a `matches` that returned true for everything would answer 304 to every
    // conditional request, and every client would be stuck on its first response for ever while
    // the server reported nothing at all.
    let (status, _, length) = get("/healthz", Some("\"not-the-tag\"")).await;
    assert_eq!(status, StatusCode::OK, "a stale validator was honoured");
    assert!(length > 0, "a 200 answered with no body");
}

#[tokio::test]
async fn the_event_stream_is_never_buffered() {
    // The failure under test is "never returns", so this is wrapped in a timeout — a test that
    // would itself hang proves nothing except that the suite is broken.
    //
    // `/rt/sse` is an infinite response. If the layer read its body to hash it, this request would
    // never produce a head and the timeout below would fire; the product's symptom would be every
    // live page hanging, one connection at a time, with no error anywhere.
    let request = Request::builder()
        .method("GET")
        .uri("/rt/sse?topic=seller/nobody")
        .body(Body::empty())
        .expect("a request");
    let response =
        tokio::time::timeout(Duration::from_secs(5), router(app()).oneshot(request)).await;

    let response = response
        .expect("the SSE route did not answer within five seconds — the layer buffered the stream")
        .expect("the router cannot fail");

    // It answered a head, which is the whole assertion. Whether it carries an ETag is not the
    // point: what matters is that the layer did not sit on the stream waiting for an end.
    assert!(
        response.status().is_success() || response.status().is_client_error(),
        "the stream answered {}",
        response.status()
    );
}

#[tokio::test]
async fn a_refusal_carries_no_validator() {
    // A 304 answers "your copy is still good", and a client has no copy of a 401. Tagging refusals
    // would also mean a client could be told its cached refusal is unchanged — which is true and
    // useless, and would let a stale 401 outlive the session that fixed it.
    let (status, tag, _) = get("/v1/my/overview", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(tag.is_none(), "a refusal carried an ETag: {tag:?}");
}

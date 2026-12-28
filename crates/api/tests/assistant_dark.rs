// SPDX-License-Identifier: Apache-2.0
//! A server whose assistant is off serves no assistant route at all (AGENTS §2; the API half of
//! spec 021 FR122 — whether the web shell goes too is an open question, see
//! `crates/plugins/assistant/src/lib.rs`).
//!
//! # What "off" looks like from outside
//!
//! Exactly what "never built" looks like: every path spec 021's contract names answers the router's
//! own `404`, signed in or not, for every method — the same answer as a path nobody ever planned.
//! Not `401`, not `403`, not `503`: each of those says a route is there and refusing, which is
//! itself a disclosure that the feature exists on this deployment.
//!
//! # The controls
//!
//! A `404` from a router that `404`s everything proves nothing, so the same requests are sent to
//! real routes beside them: a private route answers `401` without a session and something other
//! than `404` with one. When the assistant's first route lands, its switched-on half joins this
//! file — the same paths, mounted, answering something other than `404`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "assertions in tests are the point"
)]

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use ever_now_api::{AppState, router};
use ever_now_realtime::Hub;
use tower::ServiceExt as _;

/// Every path spec 021's contract names (`contracts/openapi.yaml`), with ids filled in.
const ASSISTANT_PATHS: &[&str] = &[
    "/v1/assistant/conversations",
    "/v1/assistant/conversations/01K4D3H2F9Q7A6M5N4P3R2S1TV",
    "/v1/assistant/conversations/01K4D3H2F9Q7A6M5N4P3R2S1TV/archive",
    "/v1/assistant/conversations/01K4D3H2F9Q7A6M5N4P3R2S1TV/export",
    "/v1/assistant/exports/01K4D3H2F9Q7A6M5N4P3R2S1TV",
    "/v1/assistant/deletions/01K4D3H2F9Q7A6M5N4P3R2S1TV",
    "/v1/assistant/previews/01K4D3H2F9Q7A6M5N4P3R2S1TV",
    "/v1/assistant/previews/01K4D3H2F9Q7A6M5N4P3R2S1TV/confirm",
    "/v1/assistant/ws",
    "/v1/my/assistant",
    "/v1/my/assistant/conversations",
];

/// A server in its default posture — what `AppState::new` builds is what an unconfigured
/// deployment runs.
fn server() -> axum::Router {
    router(AppState::new(Hub::new()))
}

async fn status(method: Method, path: &str, session: bool) -> StatusCode {
    let mut request = Request::builder().method(method).uri(path);
    if session {
        // Not a real session: the router never gets far enough to check one on a path it does not
        // have, and on a path it does have the answer only has to differ from 404.
        request = request.header("x-ever-now-session", "not-a-real-session-token");
    }
    server()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap()
        .status()
}

#[tokio::test]
async fn no_assistant_path_is_served_by_a_server_whose_assistant_is_off() {
    for path in ASSISTANT_PATHS {
        for method in [Method::GET, Method::POST, Method::PUT, Method::DELETE] {
            for session in [false, true] {
                assert_eq!(
                    status(method.clone(), path, session).await,
                    StatusCode::NOT_FOUND,
                    "{method} {path} (session: {session})"
                );
            }
        }
    }
}

#[tokio::test]
async fn the_same_requests_reach_the_routes_that_do_exist() {
    // A private route: refused without a session, which is not a 404.
    assert_eq!(
        status(Method::GET, "/v1/my/overview", false).await,
        StatusCode::UNAUTHORIZED
    );
    assert_ne!(
        status(Method::GET, "/v1/my/overview", true).await,
        StatusCode::NOT_FOUND
    );
    // A public route, through the same router.
    assert_eq!(status(Method::GET, "/healthz", false).await, StatusCode::OK);
    // And a path no plan ever named answers exactly what the assistant's paths answer.
    assert_eq!(
        status(Method::GET, "/v1/never-planned", true).await,
        StatusCode::NOT_FOUND
    );
}

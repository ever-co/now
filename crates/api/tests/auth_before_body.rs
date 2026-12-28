// SPDX-License-Identifier: Apache-2.0
//! **An unauthenticated request is answered by its CREDENTIAL, never by its body.**
//!
//! Axum runs the body extractor before a line of the handler. A route written as
//!
//! ```ignore
//! pub async fn dispute(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<Gate>)
//! ```
//!
//! therefore judges the BODY first and the CALLER second, and answers a credential-free request
//! with a body error. Two things are wrong with that, and the second is the serious one:
//!
//! 1. It is untrue. `422` says the credentials were fine and the body was not.
//! 2. It is a disclosure. An unauthenticated prober learns the wire shape of a route they may not
//!    call — on the staff surface, which field names an admin endpoint accepts and which it
//!    rejects as unknown. Spec 017's private surface is explicit that a caller without a session
//!    "learns nothing", and a body-validation error is something.
//!
//! Observed on `/v1/slots/{id}/dispute`, which answered `422` to a credential-free probe and made
//! an operating note in this repository report the wrong thing about the lane's posture.
//!
//! # The property, stated so it cannot pass by accident
//!
//! Not "an unauthenticated request gets 401" — that passes on a route which refuses everything.
//! The property is that **the answer does not depend on the body**: the same route, with no
//! credential, answers a well-formed body, a wrongly-shaped body and a body that is not JSON at
//! all with the SAME status.
//!
//! And its control, on the one route where a session is cheap to mint: an AUTHENTICATED caller
//! sending the same wrongly-shaped body still gets the body's own refusal. Without it, "every
//! answer is 401" would satisfy every assertion here and mean the body check had been deleted.
//!
//! Requires Postgres; skips without `DATABASE_URL`, like every integration test here.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::atomic::{AtomicU64, Ordering};

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use ever_now_api::{AppState, plugins, router};
use ever_now_db::{PgPool, apply as apply_migrations, connect};
use ever_now_realtime::Hub;
use tower::ServiceExt as _;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — what an \
             unauthenticated caller learns is a security property and must not be skipped silently"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    for set in plugins::migration_sets() {
        apply_migrations(&pool, &set).await.expect("migrations");
    }
    Some(pool)
}

/// The second-factor key a real staff deployment has.
///
/// Without it the staff router is never nested and every /v1/staff path falls through to the
/// 404 fallback (D97 section 1) — which would make the three staff routes below contribute
/// nothing at all to this file: they would be answering "no such route", not "no credential".
fn totp_key() -> ever_now_auth::SeedKey {
    use base64::Engine as _;
    ever_now_auth::SeedKey::from_base64(
        &base64::engine::general_purpose::STANDARD.encode([23_u8; 32]),
    )
    .expect("a 32-byte key")
}

async fn app_state() -> Option<AppState> {
    let mut state = AppState::new(Hub::new())
        .with_pool(pool().await?)
        .with_totp_key(Some(totp_key()));
    // The closed posture, which is the launch posture (D77) and the one these routes ship in.
    state.require_auth = true;
    Some(state)
}

fn unique(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() % 1_000_000_000)
        .unwrap_or_default();
    format!("{label}{nanos}{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// One POST, with an optional session and a raw body string.
///
/// The body is a STRING rather than a `Value` on purpose: one of the three shapes under test is
/// not JSON at all, and a serialiser cannot express that.
async fn post(state: &AppState, path: &str, token: Option<&str>, body: &'static str) -> StatusCode {
    let mut builder = Request::builder()
        .method("POST")
        .uri(path)
        .header("content-type", "application/json");
    if let Some(token) = token {
        builder = builder.header("x-ever-now-session", token);
    }
    let request = builder
        .body(Body::from(body))
        .expect("a well-formed request");
    router(state.clone())
        .oneshot(request)
        .await
        .expect("the router cannot fail")
        .status()
}

/// The three bodies every route below is probed with, credential-free.
///
/// A well-formed one, one whose fields are wrong for the route (the `deny_unknown_fields` case),
/// and one that is not JSON. All three must be answered identically, because none of them is the
/// reason the request is refused.
const SHAPES: [(&str, &str); 3] = [
    ("well-formed", r#"{"buyer":"someone"}"#),
    ("wrongly-shaped", r#"{"definitely_not_a_field":1}"#),
    ("not JSON at all", "this is not json"),
];

/// Every route where a credential is resolved before the body is read.
///
/// `{id}` is a slot that does not exist, deliberately: a caller with no credential must not get as
/// far as learning whether it does, so the answer is the same either way and the fixture costs
/// nothing.
fn gated_routes(slot: &str) -> Vec<(&'static str, String)> {
    vec![
        (
            "the buyer's release gate",
            format!("/v1/slots/{slot}/confirm"),
        ),
        ("the buyer's refusal", format!("/v1/slots/{slot}/dispute")),
        ("the two-party relay", format!("/v1/my/slots/{slot}/relay")),
        ("feedback on a block", format!("/v1/slots/{slot}/feedback")),
        (
            "staff 2FA enrolment",
            "/v1/staff/2fa/enrol/confirm".to_owned(),
        ),
        ("staff 2FA verification", "/v1/staff/2fa/verify".to_owned()),
        ("staff 2FA recovery", "/v1/staff/2fa/recover".to_owned()),
    ]
}

#[tokio::test]
async fn a_credential_free_request_is_answered_the_same_whatever_its_body_says() {
    let Some(state) = app_state().await else {
        return;
    };
    let slot = unique("abb-slot-");

    for (what, path) in gated_routes(&slot) {
        let mut answers = Vec::new();
        for (shape, body) in SHAPES {
            let status = post(&state, &path, None, body).await;
            // The disclosure, named directly: a body-validation status handed to somebody who has
            // not been identified is the route describing its own wire shape to a stranger.
            assert_ne!(
                status,
                StatusCode::UNPROCESSABLE_ENTITY,
                "{what} ({path}) answered a credential-free {shape} body with 422 — it validated \
                 the body before it looked at the caller"
            );
            assert_ne!(
                status,
                StatusCode::BAD_REQUEST,
                "{what} ({path}) answered a credential-free {shape} body with 400 — same defect, \
                 different rejection"
            );
            answers.push((shape, status));
        }
        // And the property itself: one answer for all three, so nothing about the body reaches a
        // caller who has not been identified.
        let first = answers[0].1;
        for (shape, status) in &answers {
            assert_eq!(
                *status, first,
                "{what} ({path}) answered the {shape} body {status} and the well-formed one \
                 {first} — the refusal depends on the body"
            );
        }
        // The refusal is a credential refusal, which is the only honest one here. 403 is allowed
        // beside 401 because the staff surface is closed rather than merely unauthenticated.
        assert!(
            first == StatusCode::UNAUTHORIZED || first == StatusCode::FORBIDDEN,
            "{what} ({path}) refused a credential-free caller with {first}, which is neither 401 \
             nor 403"
        );
    }
}

/// **The control: the body check still exists.**
///
/// Every assertion above is satisfied by a route that refuses everything, and a route that refuses
/// everything is a route whose body validation has been deleted. So one route — the one where a
/// session is cheap — is driven with a LIVE session and the same wrongly-shaped body, and must
/// answer the body's own refusal.
#[tokio::test]
async fn an_authenticated_caller_still_gets_the_body_refusal() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool");
    let mut conn = pool.acquire().await.expect("a connection");
    let id = unique("abb-acct-");
    sqlx::query("INSERT INTO account (id, email) VALUES ($1, $2)")
        .bind(&id)
        .bind(format!("{id}@example.test"))
        .execute(&mut *conn)
        .await
        .expect("account");
    let token = ever_now_auth::create_session(&mut conn, &id, time::OffsetDateTime::now_utc())
        .await
        .expect("session");

    let slot = unique("abb-slot-");
    let path = format!("/v1/slots/{slot}/dispute");

    let refused = post(
        &state,
        &path,
        Some(&token.raw),
        r#"{"definitely_not_a_field":1}"#,
    )
    .await;
    assert!(
        refused == StatusCode::UNPROCESSABLE_ENTITY || refused == StatusCode::BAD_REQUEST,
        "an authenticated caller sending a wrongly-shaped body got {refused} — the body check is \
         gone, which would make every assertion in this file vacuous"
    );

    // And the same session with a WELL-FORMED body gets past the body entirely, to the gate's own
    // answer about a slot that does not exist. That is what proves the status above came from the
    // body rather than from the session.
    let accepted = post(&state, &path, Some(&token.raw), r#"{"buyer":"someone"}"#).await;
    assert_ne!(
        accepted, refused,
        "a well-formed body and a wrongly-shaped one got the same answer from an authenticated \
         caller — the body is not being read at all"
    );
}

// ─────────────────────────────────────────────────────────────────────────────────────────────
// The gate that cannot miss a route, because it does not list them.
// ─────────────────────────────────────────────────────────────────────────────────────────────

/// Markers that mean "this handler decides whether the caller may be here at all".
const AUTHORISES: &[&str] = &[
    "require_own_handle",
    "require_scope",
    "require_scope_grant",
    "request_actor",
    "console_account",
    "session_only",
    "refuse_key",
    "answering_buyer",
    "state.require_auth",
];

/// Strips `//`, `///`, `//!` and `/* */`, so a doc example of the defect is not read as the defect.
fn without_comments(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut chars = source.chars().peekable();
    let mut in_block = false;
    let mut in_line = false;
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_block {
            if c == '*' && chars.peek() == Some(&'/') {
                chars.next();
                in_block = false;
            }
            continue;
        }
        if in_line {
            if c == '\n' {
                in_line = false;
                out.push('\n');
            }
            continue;
        }
        if in_string {
            if c == '\\' {
                chars.next();
            } else if c == '"' {
                in_string = false;
            }
            out.push(c);
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                out.push(c);
            }
            '/' if chars.peek() == Some(&'/') => in_line = true,
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                in_block = true;
            }
            _ => out.push(c),
        }
    }
    out
}

/// Every `pub async fn` in a source file, as `(name, signature, body)`.
fn handlers(source: &str) -> Vec<(String, String, String)> {
    const MARKER: &str = "pub async fn ";
    let clean = without_comments(source);
    let starts: Vec<usize> = clean.match_indices(MARKER).map(|(i, _)| i).collect();
    let mut out = Vec::new();
    for (n, &start) in starts.iter().enumerate() {
        let end = starts.get(n + 1).copied().unwrap_or(clean.len());
        let chunk = &clean[start..end];
        let name: String = chunk[MARKER.len()..]
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        let split = chunk.find(") ->").map_or(chunk.len(), |i| i + 1);
        out.push((name, chunk[..split].to_owned(), chunk[split..].to_owned()));
    }
    out
}

/// Handlers that both authorise and destructure their body in the signature.
fn offenders(source: &str) -> Vec<String> {
    handlers(source)
        .into_iter()
        .filter(|(_, signature, body)| {
            signature.contains("Json(") && AUTHORISES.iter().any(|marker| body.contains(marker))
        })
        .map(|(name, _, _)| name)
        .collect()
}

/// **No handler that judges its caller may let Axum judge the body first.**
///
/// The HTTP probe above names seven routes by hand. A hand-written list misses routes with
/// the identical defect — three seller-market lanes,
/// the dispute resolver, and three staff desks. The list was the defect: a gate you have to
/// remember to extend is a gate that documents the routes somebody happened to think of.
///
/// So this one enumerates nothing. It reads the crate's own source, finds every `pub async fn`
/// that calls an authorization helper, and refuses to let it take `Json(..)` in its signature —
/// which is the only shape that puts Axum's extractor in front of the check.
#[test]
fn no_authorised_handler_extracts_its_body_in_the_signature() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut scanned = 0_usize;
    let mut authorising = 0_usize;
    let mut found: Vec<String> = Vec::new();

    for entry in std::fs::read_dir(&src).expect("the crate has a src/ directory") {
        let path = entry.expect("a readable directory entry").path();
        if path.extension().is_none_or(|ext| ext != "rs") {
            continue;
        }
        let source = std::fs::read_to_string(&path).expect("a readable source file");
        let file = path
            .file_name()
            .expect("a named file")
            .to_string_lossy()
            .into_owned();
        for (name, signature, body) in handlers(&source) {
            scanned += 1;
            if AUTHORISES.iter().any(|marker| body.contains(marker)) {
                authorising += 1;
                if signature.contains("Json(") {
                    found.push(format!("{file}::{name}"));
                }
            }
        }
    }

    // Two controls, because "no offenders" and "the scan read nothing" are the same empty list.
    assert!(
        scanned > 40,
        "only {scanned} handlers were scanned — the walk is not reaching the source"
    );
    assert!(
        authorising > 15,
        "only {authorising} handlers looked authorised — the markers no longer match the code"
    );
    // And the known-bad control: the predicate must actually fire on the shape it exists for.
    assert_eq!(
        offenders(
            "pub async fn suspend(State(s): State<AppState>, Json(body): Json<B>) -> R {\n\
             let a = require_scope(&s, &h, Scope::AccountSuspend, \"x\", (\"account\", &id)).await?;\n\
             }"
        ),
        vec!["suspend".to_owned()],
        "the detector does not detect the defect it exists for"
    );

    assert!(
        found.is_empty(),
        "these handlers judge the caller but let Axum judge the body first — take the body as \
         `crate::auth::DeferredJson<T>` and unwrap it with `body_after_authority` AFTER the \
         authorization call: {found:?}"
    );
}

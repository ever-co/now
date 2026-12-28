// SPDX-License-Identifier: Apache-2.0
//! The client against an issuer on loopback: discovery, the code exchange as the issuer sees it,
//! userinfo, and the answers a relying party must refuse.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "assertions in tests are the point"
)]

use std::sync::{Arc, Mutex};

use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::{get, post},
};
use ever_now_oidc_client::{Client, Error, Provider, pkce_challenge};
use serde_json::json;

/// What the fake issuer saw, for the assertions about what the client sent.
#[derive(Default)]
struct Seen {
    authorization: Option<String>,
    form: Option<String>,
    bearer: Option<String>,
}

#[derive(Clone)]
struct Issuer {
    base: String,
    /// The `issuer` the discovery document claims (normally `base`).
    claims: String,
    seen: Arc<Mutex<Seen>>,
}

const CODE: &str = "good-code";
const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";

async fn discovery(State(issuer): State<Issuer>) -> Json<serde_json::Value> {
    Json(json!({
        "issuer": issuer.claims,
        "authorization_endpoint": format!("{}/oauth/v2/authorize", issuer.base),
        "token_endpoint": format!("{}/oauth/v2/token", issuer.base),
        "userinfo_endpoint": format!("{}/oidc/v1/userinfo", issuer.base),
        "code_challenge_methods_supported": ["S256"],
    }))
}

async fn token(
    State(issuer): State<Issuer>,
    headers: HeaderMap,
    body: String,
) -> axum::response::Response {
    {
        let mut seen = issuer.seen.lock().unwrap();
        seen.authorization = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        seen.form = Some(body.clone());
    }
    // Client authentication first, as an issuer does: a wrong secret is `invalid_client`, whatever
    // the code.
    let client = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Basic "))
        .and_then(|v| base64::Engine::decode(&base64::engine::general_purpose::STANDARD, v).ok())
        .and_then(|v| String::from_utf8(v).ok());
    if client.as_deref() != Some("client-1:se%3Acret") {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error": "invalid_client"})),
        )
            .into_response();
    }
    let form: std::collections::BTreeMap<String, String> =
        url::form_urlencoded::parse(body.as_bytes())
            .into_owned()
            .collect();
    if form.get("code").map(String::as_str) != Some(CODE)
        || form.get("code_verifier").map(String::as_str) != Some(VERIFIER)
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "invalid_grant", "error_description": "code good-code-xyz is invalid"})),
        )
            .into_response();
    }
    Json(json!({"access_token": "at-123", "token_type": "Bearer", "expires_in": 43199, "id_token": "x.y.z"}))
        .into_response()
}

async fn userinfo(State(issuer): State<Issuer>, headers: HeaderMap) -> axum::response::Response {
    let bearer = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    issuer.seen.lock().unwrap().bearer.clone_from(&bearer);
    if bearer.as_deref() != Some("Bearer at-123") {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(json!({
        "sub": "402782982558975362",
        "email": "ever-apps-e2e@example.com",
        "email_verified": true,
        "name": "E2E",
    }))
    .into_response()
}

/// A token endpoint that redirects — the client must not follow it with the secret attached.
async fn redirecting() -> axum::response::Response {
    (
        StatusCode::TEMPORARY_REDIRECT,
        [("location", "http://127.0.0.1:9/steal")],
    )
        .into_response()
}

async fn oversized() -> String {
    "x".repeat(ever_now_oidc_client::MAX_BODY_BYTES + 1)
}

async fn spawn(claims_suffix: &str) -> (Issuer, Provider) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let issuer = Issuer {
        claims: format!("{base}{claims_suffix}"),
        base: base.clone(),
        seen: Arc::default(),
    };
    let app = Router::new()
        .route("/.well-known/openid-configuration", get(discovery))
        .route("/oauth/v2/token", post(token))
        .route("/oidc/v1/userinfo", get(userinfo))
        .route("/redirecting", post(redirecting))
        .route("/oversized", post(oversized))
        .with_state(issuer.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let provider = Provider::new(
        &base,
        "client-1",
        "se:cret",
        "http://127.0.0.1:8991/login/ever-id/callback",
    )
    .unwrap();
    (issuer, provider)
}

#[tokio::test]
async fn a_code_becomes_a_profile_through_discovery_exchange_and_userinfo() {
    let (issuer, provider) = spawn("").await;
    let client = Client::new().unwrap();

    let endpoints = client.discover(&provider).await.unwrap();
    assert_eq!(
        endpoints.token.as_str(),
        format!("{}/oauth/v2/token", issuer.base)
    );

    let tokens = client
        .exchange_code(&endpoints, &provider, CODE, VERIFIER)
        .await
        .unwrap();
    assert!(
        !format!("{tokens:?}").contains("at-123"),
        "tokens never print"
    );

    let profile = client.userinfo(&endpoints, &tokens).await.unwrap();
    assert_eq!(profile.sub, "402782982558975362");
    assert_eq!(profile.email.as_deref(), Some("ever-apps-e2e@example.com"));
    assert!(profile.email_verified);

    let seen = issuer.seen.lock().unwrap();
    // client_secret_basic, with the secret form-encoded before base64 (`:` → `%3A`).
    assert_eq!(
        seen.authorization.as_deref(),
        Some("Basic Y2xpZW50LTE6c2UlM0FjcmV0")
    );
    let form: std::collections::BTreeMap<String, String> =
        url::form_urlencoded::parse(seen.form.as_deref().unwrap().as_bytes())
            .into_owned()
            .collect();
    assert_eq!(form["grant_type"], "authorization_code");
    assert_eq!(
        form["redirect_uri"],
        "http://127.0.0.1:8991/login/ever-id/callback"
    );
    assert_eq!(form["code_verifier"], VERIFIER);
    assert!(
        !form.contains_key("client_secret"),
        "the secret travels in the header, not the body"
    );
    assert_eq!(seen.bearer.as_deref(), Some("Bearer at-123"));
    // The verifier is what binds the code; its challenge is what the browser carried.
    assert_eq!(
        pkce_challenge(VERIFIER),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
}

#[tokio::test]
async fn a_secret_the_issuer_does_not_accept_is_ours_to_fix_not_the_visitors() {
    let (issuer, _provider) = spawn("").await;
    let wrong = Provider::new(
        &issuer.base,
        "client-1",
        "rotated",
        "http://127.0.0.1:8991/login/ever-id/callback",
    )
    .unwrap();
    let client = Client::new().unwrap();
    let endpoints = client.discover(&wrong).await.unwrap();
    let error = client
        .exchange_code(&endpoints, &wrong, CODE, VERIFIER)
        .await
        .unwrap_err();
    assert!(matches!(error, Error::Config(_)), "{error:?}");
    assert!(!format!("{error}").contains("rotated"), "{error}");
}

#[tokio::test]
async fn a_refused_code_is_refused_with_the_oauth_code_and_nothing_it_echoed() {
    let (_issuer, provider) = spawn("").await;
    let client = Client::new().unwrap();
    let endpoints = client.discover(&provider).await.unwrap();
    let error = client
        .exchange_code(&endpoints, &provider, "stolen-code", VERIFIER)
        .await
        .unwrap_err();
    match error {
        Error::Refused(code) => assert_eq!(code, "invalid_grant"),
        other => panic!("expected a refusal, got {other:?}"),
    }
    // Right code, wrong verifier: PKCE is what makes an intercepted code worthless.
    let error = client
        .exchange_code(&endpoints, &provider, CODE, "another-verifier")
        .await
        .unwrap_err();
    assert!(matches!(error, Error::Refused(_)), "{error:?}");
}

#[tokio::test]
async fn discovery_for_another_issuer_is_untrusted() {
    let (_issuer, provider) = spawn("/other-tenant").await;
    let error = Client::new()
        .unwrap()
        .discover(&provider)
        .await
        .unwrap_err();
    assert!(matches!(error, Error::Untrusted(_)), "{error:?}");
}

#[tokio::test]
async fn a_redirecting_token_endpoint_is_not_followed() {
    let (issuer, provider) = spawn("").await;
    let client = Client::new().unwrap();
    let mut endpoints = client.discover(&provider).await.unwrap();
    endpoints.token = format!("{}/redirecting", issuer.base).parse().unwrap();
    let error = client
        .exchange_code(&endpoints, &provider, CODE, VERIFIER)
        .await
        .unwrap_err();
    assert!(matches!(error, Error::Unavailable(_)), "{error:?}");
}

#[tokio::test]
async fn an_oversized_reply_is_refused() {
    let (issuer, provider) = spawn("").await;
    let client = Client::new().unwrap();
    let mut endpoints = client.discover(&provider).await.unwrap();
    endpoints.token = format!("{}/oversized", issuer.base).parse().unwrap();
    let error = client
        .exchange_code(&endpoints, &provider, CODE, VERIFIER)
        .await
        .unwrap_err();
    assert!(matches!(error, Error::Unavailable(_)), "{error:?}");
}

#[tokio::test]
async fn a_rejected_access_token_is_refused_at_userinfo() {
    let (issuer, provider) = spawn("").await;
    let client = Client::new().unwrap();
    let endpoints = client.discover(&provider).await.unwrap();
    let tokens = client
        .exchange_code(&endpoints, &provider, CODE, VERIFIER)
        .await
        .unwrap();
    let mut endpoints = endpoints;
    // The same route, but behind a path the fake does not know: a 404 is a client error, so it
    // is a refusal rather than an outage.
    endpoints.userinfo = format!("{}/oidc/v1/missing", issuer.base).parse().unwrap();
    let error = client.userinfo(&endpoints, &tokens).await.unwrap_err();
    assert!(matches!(error, Error::Refused(_)), "{error:?}");
}

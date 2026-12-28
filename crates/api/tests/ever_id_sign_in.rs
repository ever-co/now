// SPDX-License-Identifier: Apache-2.0
//! Spec 044 over HTTP: the Ever ID door against an issuer on loopback, through the assembled
//! router, on real Postgres — and the switch that decides which doors are on offer.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use axum::{
    Json, Router,
    body::Body,
    extract::State,
    http::{HeaderMap, Request, StatusCode},
    response::IntoResponse,
    routing::{get, post},
};
use ever_now_api::{AppState, plugins, router, sign_in::SignIn};
use ever_now_db::{PgPool, apply as apply_migrations, connect};
use ever_now_realtime::Hub;
use serde_json::{Value, json};
use tower::ServiceExt as _;

const WEB: &str = "http://127.0.0.1:8991";

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — sign-in is a security path"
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

fn unique(label: &str) -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{label}-{nanos}-{seq}")
}

/// One code the fake issuer will honour: the PKCE challenge it was issued against, and whose it is.
struct Grant {
    challenge: String,
    profile: Value,
}

#[derive(Clone, Default)]
struct Issuer {
    base: Arc<Mutex<String>>,
    grants: Arc<Mutex<HashMap<String, Grant>>>,
    tokens: Arc<Mutex<HashMap<String, Value>>>,
}

async fn discovery(State(issuer): State<Issuer>) -> Json<Value> {
    let base = issuer.base.lock().unwrap().clone();
    Json(json!({
        "issuer": base,
        "authorization_endpoint": format!("{base}/oauth/v2/authorize"),
        "token_endpoint": format!("{base}/oauth/v2/token"),
        "userinfo_endpoint": format!("{base}/oidc/v1/userinfo"),
        "code_challenge_methods_supported": ["S256"],
    }))
}

/// The token endpoint as an issuer runs it: the client authenticates, the code is single-use, and
/// the verifier must hash to the challenge the code was issued against.
async fn token(
    State(issuer): State<Issuer>,
    headers: HeaderMap,
    body: String,
) -> axum::response::Response {
    let expected = format!(
        "Basic {}",
        base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            "now-client:now-secret"
        )
    );
    if headers.get("authorization").and_then(|v| v.to_str().ok()) != Some(expected.as_str()) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error": "invalid_client"})),
        )
            .into_response();
    }
    let form: BTreeMap<String, String> = url::form_urlencoded::parse(body.as_bytes())
        .into_owned()
        .collect();
    let code = form.get("code").cloned().unwrap_or_default();
    let verifier = form.get("code_verifier").cloned().unwrap_or_default();
    let Some(grant) = issuer.grants.lock().unwrap().remove(&code) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "invalid_grant"})),
        )
            .into_response();
    };
    if ever_now_oidc_client::pkce_challenge(&verifier) != grant.challenge
        || form.get("redirect_uri").map(String::as_str)
            != Some(&format!("{WEB}/login/ever-id/callback"))
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "invalid_grant"})),
        )
            .into_response();
    }
    let access = unique("at");
    issuer
        .tokens
        .lock()
        .unwrap()
        .insert(access.clone(), grant.profile);
    Json(json!({"access_token": access, "token_type": "Bearer", "expires_in": 3600}))
        .into_response()
}

async fn userinfo(State(issuer): State<Issuer>, headers: HeaderMap) -> axum::response::Response {
    let token = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or_default()
        .to_owned();
    match issuer.tokens.lock().unwrap().get(&token) {
        Some(profile) => Json(profile.clone()).into_response(),
        None => StatusCode::UNAUTHORIZED.into_response(),
    }
}

async fn spawn_issuer() -> Issuer {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer = Issuer::default();
    *issuer.base.lock().unwrap() = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new()
        .route("/.well-known/openid-configuration", get(discovery))
        .route("/oauth/v2/token", post(token))
        .route("/oidc/v1/userinfo", get(userinfo))
        .with_state(issuer.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    issuer
}

async fn state(issuer: &Issuer, switch: Option<&str>) -> Option<AppState> {
    let pool = pool().await?;
    let base = issuer.base.lock().unwrap().clone();
    let mut config: HashMap<&str, String> = HashMap::from([
        ("EVER_NOW_EVER_ID_ISSUER", base),
        ("EVER_NOW_EVER_ID_CLIENT_ID", "now-client".to_owned()),
        ("EVER_NOW_EVER_ID_CLIENT_SECRET", "now-secret".to_owned()),
    ]);
    if let Some(switch) = switch {
        config.insert("EVER_NOW_SIGN_IN_PROVIDERS", switch.to_owned());
    }
    let sign_in = SignIn::from_config(|name| config.get(name).cloned(), WEB).unwrap();
    Some(
        AppState::new(Hub::new())
            .with_pool(pool)
            .with_sign_in(sign_in),
    )
}

async fn send(
    state: &AppState,
    method: &str,
    path: &str,
    body: Option<&Value>,
    session: Option<&str>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(path);
    if let Some(session) = session {
        builder = builder.header("x-ever-now-session", session);
    }
    let request = match body {
        Some(body) => builder
            .header("content-type", "application/json")
            .body(Body::from(body.to_string())),
        None => builder.body(Body::empty()),
    }
    .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .unwrap();
    let value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
    (status, value)
}

/// What the browser leg would carry: starts an attempt, "signs in" at the fake issuer as
/// `profile`, and returns the callback's `state` and `code` with the cookie's `binding`.
async fn browser_round_trip(
    state: &AppState,
    issuer: &Issuer,
    profile: Value,
) -> (String, String, String) {
    let (status, started) = send(state, "POST", "/v1/auth/oidc/ever-id/start", None, None).await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let authorize = url::Url::parse(started["authorize_url"].as_str().unwrap()).unwrap();
    let query: BTreeMap<String, String> = authorize.query_pairs().into_owned().collect();
    assert_eq!(query["response_type"], "code");
    assert_eq!(query["client_id"], "now-client");
    assert_eq!(query["code_challenge_method"], "S256");
    assert_eq!(
        query["redirect_uri"],
        format!("{WEB}/login/ever-id/callback")
    );
    let code = unique("code");
    issuer.grants.lock().unwrap().insert(
        code.clone(),
        Grant {
            challenge: query["code_challenge"].clone(),
            profile,
        },
    );
    (
        query["state"].clone(),
        code,
        started["binding"].as_str().unwrap().to_owned(),
    )
}

fn person(subject: &str, email: &str, verified: bool) -> Value {
    json!({"sub": subject, "email": email, "email_verified": verified, "name": "Test Person"})
}

#[tokio::test]
async fn ever_id_signs_a_person_in_once_per_attempt() {
    let issuer = spawn_issuer().await;
    let Some(state) = self::state(&issuer, None).await else {
        return;
    };

    let (status, offered) = send(&state, "GET", "/v1/auth/providers", None, None).await;
    assert_eq!(status, StatusCode::OK);
    let ids: Vec<&str> = offered["providers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        ["ever_id", "email"],
        "unset switch: every configured door, Ever ID first"
    );

    let email = format!("{}@example.test", unique("person"));
    let subject = unique("sub");
    let (st, code, binding) =
        browser_round_trip(&state, &issuer, person(&subject, &email, true)).await;

    // The callback URL alone (no cookie, or another browser's) redeems nothing — and does not
    // burn the attempt for the browser that owns it.
    let (status, _) = send(
        &state,
        "POST",
        "/v1/auth/oidc/ever-id/finish",
        Some(&json!({"state": st, "code": code, "binding": "f".repeat(64)})),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let finish = json!({"state": st, "code": code, "binding": binding});
    let (status, signed) = send(
        &state,
        "POST",
        "/v1/auth/oidc/ever-id/finish",
        Some(&finish),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{signed}");
    assert_eq!(signed["account"]["email"], email);
    assert_eq!(signed["method"], "ever_id");
    let session = signed["session_token"].as_str().unwrap().to_owned();

    let (status, me) = send(&state, "GET", "/v1/me", None, Some(&session)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["email"], email);

    // Replay: the attempt is spent.
    let (status, _) = send(
        &state,
        "POST",
        "/v1/auth/oidc/ever-id/finish",
        Some(&finish),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // A second sign-in of the same subject lands on the same account.
    let (st, code, binding) =
        browser_round_trip(&state, &issuer, person(&subject, &email, true)).await;
    let (status, again) = send(
        &state,
        "POST",
        "/v1/auth/oidc/ever-id/finish",
        Some(&json!({"state": st, "code": code, "binding": binding})),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again["account"]["id"], signed["account"]["id"]);
}

#[tokio::test]
async fn refusals_are_told_apart_and_none_signs_anyone_in() {
    let issuer = spawn_issuer().await;
    let Some(state) = self::state(&issuer, None).await else {
        return;
    };

    // A code the issuer refuses (a stolen or reused one): 401, and the attempt is spent anyway.
    let (st, _code, binding) = browser_round_trip(
        &state,
        &issuer,
        person(&unique("sub"), "x@example.test", true),
    )
    .await;
    let (status, _) = send(
        &state,
        "POST",
        "/v1/auth/oidc/ever-id/finish",
        Some(&json!({"state": st, "code": "forged", "binding": binding})),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // An address the issuer has not verified, for a person new here: 403.
    let (st, code, binding) = browser_round_trip(
        &state,
        &issuer,
        person(
            &unique("sub"),
            &format!("{}@example.test", unique("unverified")),
            false,
        ),
    )
    .await;
    let (status, body) = send(
        &state,
        "POST",
        "/v1/auth/oidc/ever-id/finish",
        Some(&json!({"state": st, "code": code, "binding": binding})),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    // An address whose account is already bound to another Ever ID subject: 409.
    let shared = format!("{}@example.test", unique("shared"));
    for (subject, expected) in [
        (unique("sub-a"), StatusCode::OK),
        (unique("sub-b"), StatusCode::CONFLICT),
    ] {
        let (st, code, binding) =
            browser_round_trip(&state, &issuer, person(&subject, &shared, true)).await;
        let (status, body) = send(
            &state,
            "POST",
            "/v1/auth/oidc/ever-id/finish",
            Some(&json!({"state": st, "code": code, "binding": binding})),
            None,
        )
        .await;
        assert_eq!(status, expected, "{body}");
    }

    // A door this deployment does not have.
    let (status, _) = send(&state, "POST", "/v1/auth/oidc/rauthy/start", None, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_switch_can_close_the_link_door_and_keeps_redeeming_links() {
    let issuer = spawn_issuer().await;
    let Some(only_ever_id) = self::state(&issuer, Some("ever_id")).await else {
        return;
    };

    let (_, offered) = send(&only_ever_id, "GET", "/v1/auth/providers", None, None).await;
    assert_eq!(offered["providers"].as_array().unwrap().len(), 1);
    assert_eq!(offered["providers"][0]["id"], "ever_id");
    let email = format!("{}@example.test", unique("closed"));
    let (status, _) = send(
        &only_ever_id,
        "POST",
        "/v1/auth/login",
        Some(&json!({"email": email})),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "the link door is closed");

    // Control: the same deployment with the link door open issues a link.
    let Some(both) = self::state(&issuer, Some("ever_id,email")).await else {
        return;
    };
    let (status, body) = send(
        &both,
        "POST",
        "/v1/auth/login",
        Some(&json!({"email": email})),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // And with Ever ID left out, its routes answer as if they did not exist.
    let Some(only_email) = self::state(&issuer, Some("email")).await else {
        return;
    };
    let (status, _) = send(
        &only_email,
        "POST",
        "/v1/auth/oidc/ever-id/start",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

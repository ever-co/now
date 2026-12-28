// SPDX-License-Identifier: Apache-2.0
//! The Gauzy connector's routes (spec 041): A7 and A9 at the router, and FR-003's refusals.
//!
//! - **A9**: with the plugin off (`EVER_NOW_GAUZY` unset) no `gauzy` path is a route — the router's
//!   own `404` — and with it on every one answers (the control).
//! - **A7**: on, but without `EVER_NOW_GAUZY_SECRET_KEY`, connecting is refused with a sentence naming
//!   the key and nothing is stored; with the key the same request connects (the control).
//! - **FR-003**: a workspace credential holding every scope, and an operator API key, are refused
//!   (`403 console_only`); a member reads and cannot write; the owner can (the control).
//!
//! Every Gauzy here is the in-process fake (FR-013). The token pasted, and the rotated one the
//! connector keeps, appear in no response.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    clippy::too_many_lines,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::atomic::{AtomicU64, Ordering};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use ever_now_api::{AppState, plugins, router};
use ever_now_auth::workspace::Scope;
use ever_now_auth::{Account, create_session, issue_login, verify_login};
use ever_now_db::{PgPool, apply as apply_migrations, connect};
use ever_now_gauzy_client::fake::{FakeConfig, FakeGauzy};
use ever_now_plugin_gauzy::{CredentialKey, Keys, Reach, Settings};
use ever_now_realtime::Hub;
use serde_json::{Value, json};
use sqlx::Acquire as _;
use time::OffsetDateTime;
use tower::ServiceExt as _;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — who may point a seller's \
             time at a Gauzy is a safety property and must not be skipped silently"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 6).await.expect("unreachable database");
    for set in plugins::migration_sets() {
        apply_migrations(&pool, &set).await.expect("migrations");
    }
    Some(pool)
}

fn key() -> CredentialKey {
    use base64::Engine as _;
    CredentialKey::from_base64(&base64::engine::general_purpose::STANDARD.encode([29_u8; 32]))
        .expect("a 32-byte key")
}

/// The plugin on, with or without its key.
/// The plugin on, with or without its key — on the development reach, because the fake Gauzy
/// listens on loopback.
fn on(with_key: bool) -> Settings {
    Settings::new(with_key.then(|| Keys::single(key())), Reach::WITH_LOOPBACK)
        .expect("valid settings")
}

fn state(pool: PgPool, gauzy: Option<Settings>) -> AppState {
    let mut state = AppState::new(Hub::new()).with_pool(pool).with_gauzy(gauzy);
    state.require_auth = true;
    state
}

fn unique(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() % 1_000_000_000)
        .unwrap_or_default();
    format!("{label}{nanos}x{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

async fn call(
    state: &AppState,
    method: &str,
    path: &str,
    headers: &[(&str, String)],
    body: Option<Value>,
) -> (StatusCode, Value, String) {
    let mut builder = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        builder = builder.header(*name, value);
    }
    let request = match body {
        Some(body) => builder
            .header("content-type", "application/json")
            .body(Body::from(body.to_string())),
        None => builder.body(Body::empty()),
    }
    .expect("a request");
    let response = router(state.clone())
        .oneshot(request)
        .await
        .expect("the router cannot fail");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("a body");
    let text = String::from_utf8_lossy(&bytes).into_owned();
    (
        status,
        serde_json::from_str(&text).unwrap_or(Value::Null),
        text,
    )
}

/// A person, signed in.
async fn person(pool: &PgPool, label: &str) -> (Account, String) {
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let issued = issue_login(
        &mut tx,
        &format!("{}@example.test", unique(label)),
        "http://web.test/login/verify",
        now,
    )
    .await
    .expect("login");
    let account = verify_login(&mut tx, &issued.raw, now)
        .await
        .expect("verify");
    let session = create_session(&mut tx, &account.id, now)
        .await
        .expect("session");
    tx.commit().await.expect("commit");
    (account, session.raw)
}

fn session(token: &str) -> Vec<(&'static str, String)> {
    vec![("x-ever-now-session", token.to_owned())]
}

/// A workspace opened by `owner` through its route, with one seller account it owns.
async fn workspace(state: &AppState, owner_session: &str) -> (String, String) {
    let (status, value, text) = call(
        state,
        "POST",
        "/v1/my/workspaces",
        &session(owner_session),
        Some(json!({ "name": "Gauzy routes", "accept_seller_terms": true })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    let workspace_id = value["workspace"]["id"].as_str().unwrap().to_owned();
    let handle = unique("gz").to_lowercase();
    sqlx::query("INSERT INTO account (id, email, handle, workspace_id) VALUES ($1, NULL, $2, $3)")
        .bind(ulid::Ulid::new().to_string())
        .bind(&handle)
        .bind(&workspace_id)
        .execute(state.pool.as_ref().unwrap())
        .await
        .expect("an owned seller account");
    (workspace_id, handle)
}

async fn fake() -> FakeGauzy {
    FakeGauzy::start(FakeConfig::with_employees(&[
        "00000000-0000-4000-8000-0000000000e1",
    ]))
    .await
    .expect("a fake Gauzy")
}

fn connect_body(fake: &FakeGauzy) -> Value {
    json!({
        "api_url": fake.url(),
        "tenant_id": fake.tenant_id(),
        "organization_id": fake.organization_id(),
        "default_project_id": "00000000-0000-4000-8000-0000000000aa",
        "refresh_token": fake.refresh_token().unwrap(),
    })
}

const PATHS: &[(&str, &str)] = &[
    ("GET", "/v1/seller-workspace/gauzy"),
    ("PUT", "/v1/seller-workspace/gauzy"),
    ("POST", "/v1/seller-workspace/gauzy/disconnect"),
    ("PUT", "/v1/seller-workspace/gauzy/mappings"),
    ("POST", "/v1/seller-workspace/gauzy/mappings/remove"),
    ("GET", "/v1/seller-workspace/gauzy/employees"),
    ("POST", "/v1/seller-workspace/gauzy/retry"),
    ("GET", "/v1/my/gauzy"),
    ("PUT", "/v1/my/gauzy"),
    ("POST", "/v1/my/gauzy/disconnect"),
    ("PUT", "/v1/my/gauzy/mappings"),
    ("POST", "/v1/my/gauzy/mappings/remove"),
    ("GET", "/v1/my/gauzy/employees"),
    ("POST", "/v1/my/gauzy/retry"),
];

/// A9 — off, not one `gauzy` path is a route; on, every one answers (the control).
#[tokio::test]
async fn off_mounts_no_gauzy_route_and_on_mounts_every_one() {
    let Some(pool) = pool().await else { return };
    let (_, token) = person(&pool, "a9").await;
    let off = state(pool.clone(), None);
    let on = state(pool, Some(on(true)));
    for (method, path) in PATHS {
        let body = (*method != "GET" && !path.ends_with("disconnect") && !path.ends_with("retry"))
            .then(|| json!({}));
        let (status, _, text) = call(&off, method, path, &session(&token), body.clone()).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path} off: {text}");
        // Signed out, so a mounted route answers its own refusal — anything but the router's 404.
        let (status, _, text) = call(&on, method, path, &[], body).await;
        assert_ne!(status, StatusCode::NOT_FOUND, "{method} {path} on: {text}");
    }
    // And the plugin-absent host still starts (constitution I's standing guarantee).
    let mut host = ever_now_plugin_host::PluginHost::new();
    host.add(std::sync::Arc::new(
        ever_now_plugin_gauzy::GauzyPlugin::new(false),
    ))
    .expect("add");
    host.start()
        .await
        .expect("an off plugin does not affect boot");
    assert!(host.registry().is_empty(), "off contributes nothing");
}

/// A7 at the route — no key, refused with the key's name and nothing stored; with it, connected.
#[tokio::test]
async fn connecting_without_the_key_is_refused_and_with_it_connects() {
    let Some(pool) = pool().await else { return };
    let fake = fake().await;
    let (_, token) = person(&pool, "a7").await;
    let pasted = fake.refresh_token().unwrap();

    let dormant = state(pool.clone(), Some(on(false)));
    let (status, _, text) = call(
        &dormant,
        "PUT",
        "/v1/my/gauzy",
        &session(&token),
        Some(connect_body(&fake)),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{text}");
    assert!(text.contains("EVER_NOW_GAUZY_SECRET_KEY"), "{text}");
    assert!(
        fake.requests().is_empty(),
        "refused before Gauzy was asked anything"
    );
    let (status, value, _) = call(&dormant, "GET", "/v1/my/gauzy", &session(&token), None).await;
    assert_eq!(
        (status, value["connection"].clone()),
        (StatusCode::OK, Value::Null)
    );

    // The control: the same request on a deployment with the key.
    let keyed = state(pool, Some(on(true)));
    let (status, value, text) = call(
        &keyed,
        "PUT",
        "/v1/my/gauzy",
        &session(&token),
        Some(connect_body(&fake)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(value["connection"]["status"], "active");
    assert_eq!(
        value["employees"][0]["id"],
        "00000000-0000-4000-8000-0000000000e1"
    );
    let rotated = fake.refresh_token().unwrap();
    assert_ne!(rotated, pasted, "the test call spent the pasted token");
    let (_, _, read) = call(&keyed, "GET", "/v1/my/gauzy", &session(&token), None).await;
    for body in [&text, &read] {
        assert!(
            !body.contains(&pasted) && !body.contains(&rotated),
            "a token leaked: {body}"
        );
    }
}

/// FR-003 — a credential with every scope and an operator key are refused; a member reads but does
/// not write; the owner connects (the control).
#[tokio::test]
async fn a_credential_and_a_key_are_refused_and_a_member_only_reads() {
    let Some(pool) = pool().await else { return };
    let fake = fake().await;
    let state = state(pool.clone(), Some(on(true)));
    let (owner, owner_token) = person(&pool, "owner").await;
    let (workspace_id, _) = workspace(&state, &owner_token).await;

    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.unwrap();
    let mut tx = conn.begin().await.unwrap();
    let credential = ever_now_auth::workspace::mint_credential(
        &mut tx,
        &workspace_id,
        "everything",
        &Scope::ALL,
        &owner.id,
        now,
    )
    .await
    .expect("a credential");
    tx.commit().await.unwrap();
    let bearer = vec![("authorization", format!("Bearer {}", credential.raw))];
    for (method, path) in PATHS
        .iter()
        .filter(|(_, path)| path.contains("seller-workspace"))
    {
        let body = (*method == "PUT").then(|| connect_body(&fake));
        let (status, _, text) = call(&state, method, path, &bearer, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}: {text}");
        assert!(text.contains("console_only"), "{text}");
    }

    // An operator API key on the seller's own routes.
    let (keyholder, _) = person(&pool, "keyholder").await;
    let mut tx = conn.begin().await.unwrap();
    sqlx::query("UPDATE account SET activated_at = now() WHERE id = $1")
        .bind(&keyholder.id)
        .execute(&mut *tx)
        .await
        .unwrap();
    let caps = ever_now_auth::KeyCaps {
        per_bid_max_minor: 1_000,
        per_day_max_minor: 5_000,
        approval_threshold_minor: None,
        currency: "USD".to_owned(),
    };
    let issued = ever_now_auth::keys::issue_api_key(&mut tx, &keyholder.id, "agent", &caps, now)
        .await
        .expect("a key");
    tx.commit().await.unwrap();
    let key_header = vec![("authorization", format!("Bearer {}", issued.raw))];
    let (status, _, text) = call(
        &state,
        "PUT",
        "/v1/my/gauzy",
        &key_header,
        Some(connect_body(&fake)),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(
        fake.requests().is_empty(),
        "no refused caller reached Gauzy"
    );

    // A member reads, and is told members read when they try to write.
    let (member, member_token) = person(&pool, "member").await;
    sqlx::query(
        "INSERT INTO workspace_member (workspace_id, account_id, role, added_by, accepted_at)
         VALUES ($1, $2, 'member', $3, now())",
    )
    .bind(&workspace_id)
    .bind(&member.id)
    .bind(&owner.id)
    .execute(&pool)
    .await
    .unwrap();
    let (status, _, text) = call(
        &state,
        "GET",
        "/v1/seller-workspace/gauzy",
        &session(&member_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let (status, _, text) = call(
        &state,
        "PUT",
        "/v1/seller-workspace/gauzy",
        &session(&member_token),
        Some(connect_body(&fake)),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");

    // The control: the owner connects the same workspace with the same body.
    let (status, value, text) = call(
        &state,
        "PUT",
        "/v1/seller-workspace/gauzy",
        &session(&owner_token),
        Some(connect_body(&fake)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(value["connection"]["status"], "active");
    let audited: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM workspace_audit WHERE workspace_id = $1 AND action = 'gauzy.connect'",
    )
    .bind(&workspace_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audited, 1);
}

/// The URL rule, a mapping, and a disconnect that keeps both the map and the connection's identity
/// for the reconnect.
#[tokio::test]
async fn plain_http_is_refused_and_a_reconnect_keeps_the_connection_and_its_map() {
    let Some(pool) = pool().await else { return };
    let fake = fake().await;
    let state = state(pool.clone(), Some(on(true)));
    let (_, owner_token) = person(&pool, "map").await;
    let (_, handle) = workspace(&state, &owner_token).await;
    let owner = session(&owner_token);

    let mut body = connect_body(&fake);
    body["api_url"] = json!("http://gauzy.example.test");
    let (status, _, text) = call(
        &state,
        "PUT",
        "/v1/seller-workspace/gauzy",
        &owner,
        Some(body),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    assert!(text.contains("https"), "{text}");
    // The control: the fake's loopback http URL is accepted.
    let (status, first, text) = call(
        &state,
        "PUT",
        "/v1/seller-workspace/gauzy",
        &owner,
        Some(connect_body(&fake)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");

    let mapping = json!({
        "worker_kind": "account", "worker_ref": handle,
        "employee_id": "00000000-0000-4000-8000-0000000000e1",
    });
    let (status, _, text) = call(
        &state,
        "PUT",
        "/v1/seller-workspace/gauzy/mappings",
        &owner,
        Some(mapping),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    // An account of no workspace of ours cannot be mapped.
    let stranger = json!({
        "worker_kind": "account", "worker_ref": "nobody-owns-this-handle",
        "employee_id": "00000000-0000-4000-8000-0000000000e1",
    });
    let (status, _, text) = call(
        &state,
        "PUT",
        "/v1/seller-workspace/gauzy/mappings",
        &owner,
        Some(stranger),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{text}");

    let (status, value, text) = call(
        &state,
        "POST",
        "/v1/seller-workspace/gauzy/disconnect",
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(value["connection"]["status"], "disabled");
    let (_, read, _) = call(&state, "GET", "/v1/seller-workspace/gauzy", &owner, None).await;
    assert_eq!(read["mappings"][0]["worker_ref"], json!(handle), "{read}");

    let (status, again, text) = call(
        &state,
        "PUT",
        "/v1/seller-workspace/gauzy",
        &owner,
        Some(connect_body(&fake)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(
        again["connection"]["id"], first["connection"]["id"],
        "the same connection"
    );
    assert_eq!(again["connection"]["status"], "active");
    let (_, read, _) = call(&state, "GET", "/v1/seller-workspace/gauzy", &owner, None).await;
    assert_eq!(read["mappings"].as_array().map(Vec::len), Some(1), "{read}");
}

/// The pasted token is a `Secret` from the moment the body is parsed, so not
/// even the body's `Debug` can print it; the control is that the token really is inside.
#[test]
fn a_pasted_token_is_a_secret_from_the_moment_it_is_parsed() {
    let body: ever_now_api::gauzy::ConnectBody = serde_json::from_value(json!({
        "api_url": "https://gauzy.example.test",
        "tenant_id": "t",
        "organization_id": "o",
        "refresh_token": "pasted-refresh-token-value",
    }))
    .expect("a body");
    let printed = format!("{body:?}");
    assert!(!printed.contains("pasted-refresh-token-value"), "{printed}");
    assert_eq!(body.refresh_token.expose(), "pasted-refresh-token-value");
}

/// At the route, a URL that reaches inside is `422` and reaches nothing; a
/// connect to another Gauzy while the feed is live is `409`, with the sentence, not a storage error.
/// The control is the fake's own URL, which connects.
#[tokio::test]
async fn an_inside_url_is_422_and_another_gauzy_while_live_is_409() {
    let Some(pool) = pool().await else { return };
    let other = fake().await;
    let fake = fake().await;
    let state = state(pool.clone(), Some(on(true)));
    let (_, token) = person(&pool, "inside").await;
    let mine = session(&token);
    let mut body = connect_body(&fake);
    body["api_url"] = json!(format!("http://10.0.0.12:{}\\@localhost", fake.port()));
    let (status, _, text) = call(&state, "PUT", "/v1/my/gauzy", &mine, Some(body)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    assert!(text.contains("gauzy_invalid"), "{text}");
    assert!(fake.requests().is_empty(), "nothing was reached");
    // The control.
    let (status, _, text) = call(
        &state,
        "PUT",
        "/v1/my/gauzy",
        &mine,
        Some(connect_body(&fake)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    // Another Gauzy while live.
    let (status, _, text) = call(
        &state,
        "PUT",
        "/v1/my/gauzy",
        &mine,
        Some(connect_body(&other)),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert!(
        text.contains("gauzy_conflict") && text.contains("Disconnect"),
        "{text}"
    );
    assert!(other.requests().is_empty(), "the other Gauzy was not asked");
}

/// The API's loopback door follows the rail the composition root BUILT, not
/// `EVER_NOW_DEMO_MODE` (which a compiled provider ignores): with no rail, or a live one (a required
/// checkout, what `EVER_NOW_RAIL=stripe` composes whatever the demo flag says), the door is refused even
/// on loopback. The control is the in-memory fake, on loopback, which is allowed.
#[test]
fn the_loopback_door_follows_the_composed_rail_not_the_demo_flag() {
    let loopback: std::net::IpAddr = "127.0.0.1".parse().expect("loopback");
    let fake_checkout = || ever_now_checkout::CheckoutDeps {
        backend: std::sync::Arc::new(ever_now_checkout::backend::FakeBackend::new(
            std::sync::Arc::new(ever_now_plugin_payments_fake::FakeRail::new()),
        )),
        scope: ever_now_plugin_host::MoneyScope::from_parts(None, None).expect("scope"),
        web_url: "http://web.test".to_owned(),
    };
    let open = || AppState::new(Hub::new()).with_gauzy(Some(on(true)));
    let judge = |state: &AppState| {
        let (door, fake) = ever_now_api::gauzy_loopback_posture(state);
        ever_now_api::check_gauzy_loopback_binding(door, fake, loopback)
    };
    // No rail composed.
    assert!(judge(&open()).is_err());
    // A live rail: the checkout is required.
    let live = open()
        .with_checkout(fake_checkout())
        .with_checkout_required(true);
    assert!(judge(&live).is_err());
    // The control: the fake rail, whose direct lanes stay open.
    let demo = open()
        .with_checkout(fake_checkout())
        .with_checkout_required(false);
    assert!(judge(&demo).is_ok());
    // And a closed door needs no posture at all.
    let closed = AppState::new(Hub::new())
        .with_gauzy(Some(Settings::new(None, Reach::PUBLIC).expect("settings")));
    let (door, fake) = ever_now_api::gauzy_loopback_posture(&closed);
    assert!(!door && !fake);
}

// ── The console's API gaps: the employee list, removing a mapping, paging the waiting
// list, and `/v1/me` saying which workspace holds the account. ─────────────────────────────────

/// A session naming one workspace, as the console sends it.
fn naming(token: &str, workspace_id: &str) -> Vec<(&'static str, String)> {
    vec![
        ("x-ever-now-session", token.to_owned()),
        ("ever-now-workspace", workspace_id.to_owned()),
    ]
}

/// Adds `account_id` to the workspace with `role`, accepted.
async fn join(pool: &PgPool, workspace_id: &str, account_id: &str, role: &str, by: &str) {
    sqlx::query(
        "INSERT INTO workspace_member (workspace_id, account_id, role, added_by, accepted_at)
         VALUES ($1, $2, $3, $4, now())",
    )
    .bind(workspace_id)
    .bind(account_id)
    .bind(role)
    .bind(by)
    .execute(pool)
    .await
    .expect("a member");
}

/// A credential of the workspace holding every scope.
async fn every_scope(pool: &PgPool, workspace_id: &str, by: &str) -> Vec<(&'static str, String)> {
    let mut conn = pool.acquire().await.unwrap();
    let mut tx = conn.begin().await.unwrap();
    let credential = ever_now_auth::workspace::mint_credential(
        &mut tx,
        workspace_id,
        &unique("all"),
        &Scope::ALL,
        by,
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("a credential");
    tx.commit().await.unwrap();
    vec![("authorization", format!("Bearer {}", credential.raw))]
}

/// Connects the workspace (one workspace per owner, so no header is needed) and returns the
/// connection's id.
async fn connect_workspace(state: &AppState, owner_token: &str, fake: &FakeGauzy) -> String {
    let (status, value, text) = call(
        state,
        "PUT",
        "/v1/seller-workspace/gauzy",
        &session(owner_token),
        Some(connect_body(fake)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    value["connection"]["id"].as_str().unwrap().to_owned()
}

/// `value`, percent-encoded for a query string (a cursor holds `|` and `:`).
fn enc(value: &str) -> String {
    value
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

/// A fake Gauzy whose organisation has three employees, out of order, one with no name.
async fn named_fake() -> FakeGauzy {
    let mut config = FakeConfig::with_employees(&[]);
    config.employees = vec![
        (
            "00000000-0000-4000-8000-0000000000e2".to_owned(),
            "zed Zimmer".to_owned(),
        ),
        (
            "00000000-0000-4000-8000-0000000000e3".to_owned(),
            String::new(),
        ),
        (
            "00000000-0000-4000-8000-0000000000e1".to_owned(),
            "Ada Lovelace".to_owned(),
        ),
    ];
    FakeGauzy::start(config).await.expect("a fake Gauzy")
}

/// Gap 1 — the employee list. The owner lists the connected organisation's employees through the
/// stored connection (the control); signed out, a member, a credential with every scope, a person
/// naming a workspace they do not belong to, and the owner of another workspace on its own feed are
/// refused — and not one of those reaches Gauzy. A seller with no connection gets its own refusal,
/// never another seller's list.
#[tokio::test]
async fn the_employee_list_answers_the_feeds_writers_and_nobody_else() {
    let Some(pool) = pool().await else { return };
    let fake = named_fake().await;
    let state = state(pool.clone(), Some(on(true)));
    let (owner, owner_token) = person(&pool, "emp-owner").await;
    let (workspace_id, _) = workspace(&state, &owner_token).await;
    let connection_id = connect_workspace(&state, &owner_token, &fake).await;
    let path = "/v1/seller-workspace/gauzy/employees";
    fake.clear_requests();

    let (status, _, text) = call(&state, "GET", path, &[], None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "signed out: {text}");
    let (member, member_token) = person(&pool, "emp-member").await;
    join(&pool, &workspace_id, &member.id, "member", &owner.id).await;
    let (status, _, text) = call(&state, "GET", path, &session(&member_token), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a member: {text}");
    assert!(text.contains("role_read_only"), "{text}");
    let bearer = every_scope(&pool, &workspace_id, &owner.id).await;
    let (status, _, text) = call(&state, "GET", path, &bearer, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a credential: {text}");
    assert!(text.contains("console_only"), "{text}");
    // The owner of another workspace: naming this one is not found; its own feed has no connection.
    let (_, other_token) = person(&pool, "emp-other").await;
    let (other_workspace, _) = workspace(&state, &other_token).await;
    let (status, _, text) = call(
        &state,
        "GET",
        path,
        &naming(&other_token, &workspace_id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "a stranger: {text}");
    assert!(text.contains("workspace_not_found"), "{text}");
    let (status, _, text) = call(
        &state,
        "GET",
        path,
        &naming(&other_token, &other_workspace),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "its own feed: {text}");
    assert!(text.contains("gauzy_not_connected"), "{text}");
    // Another seller, on its own route: its own (empty) feed, never this workspace's list.
    let (_, seller_token) = person(&pool, "emp-seller").await;
    let (status, _, text) = call(
        &state,
        "GET",
        "/v1/my/gauzy/employees",
        &session(&seller_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "another seller: {text}");
    assert!(text.contains("gauzy_not_connected"), "{text}");
    assert!(
        fake.requests().is_empty(),
        "no refused caller reached Gauzy: {:?}",
        fake.requests()
    );

    // The control: the owner, the same route — sorted by name, the unnamed one last.
    let (status, value, text) = call(&state, "GET", path, &session(&owner_token), None).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(value["count"], 3, "{text}");
    let ids: Vec<&str> = value["employees"]
        .as_array()
        .unwrap()
        .iter()
        .map(|employee| employee["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        [
            "00000000-0000-4000-8000-0000000000e1",
            "00000000-0000-4000-8000-0000000000e2",
            "00000000-0000-4000-8000-0000000000e3",
        ]
    );
    assert_eq!(value["employees"][0]["name"], "Ada Lovelace");
    assert_eq!(value["employees"][2]["name"], Value::Null);
    // The read spent the stored token: the rotated one is sealed, and neither is in the answer.
    assert_eq!(fake.refreshes(), 1);
    let current = fake.refresh_token().unwrap();
    assert!(!text.contains(&current), "a token leaked: {text}");
    let mut conn = pool.acquire().await.unwrap();
    let sealed = ever_now_plugin_gauzy::store::open_credential(
        &mut conn,
        &Keys::single(key()),
        &connection_id,
    )
    .await
    .expect("the stored credential opens");
    assert_eq!(
        sealed.expose(),
        current,
        "the token Gauzy rotated to is the one stored"
    );
    // A second read reuses the access token: no second rotation of the seller's refresh token.
    let (status, _, text) = call(&state, "GET", path, &session(&owner_token), None).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(fake.refreshes(), 1, "the kept access token was reused");
}

/// Gap 1 — the read never refreshes while the writer may: with the connection's planner lock held
/// elsewhere it is `409 gauzy_busy` and Gauzy is not asked; released, it lists (the control). An
/// expired access token earns one refresh and the list; a revoked refresh token sets the
/// connection aside exactly as the writer would, and a disconnected feed is not read at all.
#[tokio::test]
async fn the_employee_list_waits_for_the_writer_and_keeps_its_credential_rules() {
    let Some(pool) = pool().await else { return };
    let fake = named_fake().await;
    let state = state(pool.clone(), Some(on(true)));
    let (_, token) = person(&pool, "emp-lock").await;
    let mine = session(&token);
    let (status, value, text) = call(
        &state,
        "PUT",
        "/v1/my/gauzy",
        &mine,
        Some(connect_body(&fake)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let connection_id = value["connection"]["id"].as_str().unwrap().to_owned();
    let path = "/v1/my/gauzy/employees";
    fake.clear_requests();

    let mut held = pool.acquire().await.unwrap();
    let mut writer = held.begin().await.unwrap();
    assert!(
        ever_now_plugin_gauzy::writer::planner_lock(&mut writer, &connection_id)
            .await
            .unwrap(),
        "the test holds the writer's lock"
    );
    let (status, _, text) = call(&state, "GET", path, &mine, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert!(text.contains("gauzy_busy"), "{text}");
    assert!(fake.requests().is_empty(), "nothing was refreshed or read");
    writer.rollback().await.unwrap();
    // The control: the lock released, the same read lists.
    let (status, value, text) = call(&state, "GET", path, &mine, None).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(value["count"], 3);
    assert_eq!(fake.refreshes(), 1);

    // The kept access token expires: one refresh, then the list.
    fake.expire_access();
    let (status, _, text) = call(&state, "GET", path, &mine, None).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(fake.refreshes(), 2, "exactly one refresh for the 401");

    // The connector user's session is revoked in Gauzy: the feed is set aside, as the writer does.
    fake.revoke_refresh();
    let (status, _, text) = call(&state, "GET", path, &mine, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert!(text.contains("gauzy_needs_credentials"), "{text}");
    let (_, read, _) = call(&state, "GET", "/v1/my/gauzy", &mine, None).await;
    assert_eq!(read["connection"]["status"], "needs_credentials", "{read}");
    let refreshes = fake.refreshes();
    let (status, _, text) = call(&state, "GET", path, &mine, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert!(text.contains("gauzy_not_active"), "{text}");
    assert_eq!(
        fake.refreshes(),
        refreshes,
        "a set-aside feed is not refreshed again"
    );

    // A disconnected feed is not read either.
    let (status, _, _) = call(&state, "POST", "/v1/my/gauzy/disconnect", &mine, None).await;
    assert_eq!(status, StatusCode::OK);
    let asked = fake.requests().len();
    let (status, _, text) = call(&state, "GET", path, &mine, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert!(
        text.contains("gauzy_not_active") && text.contains("disconnected"),
        "{text}"
    );
    assert_eq!(fake.requests().len(), asked, "Gauzy was not asked");
}

/// Gap 2 — removing a mapping, with the authorisation creating one has. Signed out, a member, a
/// credential with every scope, and a person naming a workspace they do not belong to are refused;
/// the owner of another workspace removing "the same" worker on its own feed finds no such mapping;
/// another seller has no feed. Through all of that the mapping stays. Then the owner removes it (the
/// control): audited, gone from the read, and a second removal is `404`. An admin can too, as an
/// admin can map.
#[tokio::test]
async fn a_mapping_is_removed_by_the_feeds_writers_and_nobody_else() {
    let Some(pool) = pool().await else { return };
    let other_fake = fake().await;
    let fake = fake().await;
    let state = state(pool.clone(), Some(on(true)));
    let (owner, owner_token) = person(&pool, "rm-owner").await;
    let (workspace_id, handle) = workspace(&state, &owner_token).await;
    connect_workspace(&state, &owner_token, &fake).await;
    let mapping = json!({
        "worker_kind": "account", "worker_ref": handle,
        "employee_id": "00000000-0000-4000-8000-0000000000e1",
    });
    let (status, _, text) = call(
        &state,
        "PUT",
        "/v1/seller-workspace/gauzy/mappings",
        &session(&owner_token),
        Some(mapping.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let path = "/v1/seller-workspace/gauzy/mappings/remove";
    let body = json!({ "worker_kind": "account", "worker_ref": handle });
    let mapped = |read: &Value| read["mappings"].as_array().map_or(0, Vec::len);

    let (status, _, text) = call(&state, "POST", path, &[], Some(body.clone())).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "signed out: {text}");
    let (member, member_token) = person(&pool, "rm-member").await;
    join(&pool, &workspace_id, &member.id, "member", &owner.id).await;
    let (status, _, text) = call(
        &state,
        "POST",
        path,
        &session(&member_token),
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a member: {text}");
    let bearer = every_scope(&pool, &workspace_id, &owner.id).await;
    let (status, _, text) = call(&state, "POST", path, &bearer, Some(body.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a credential: {text}");
    assert!(text.contains("console_only"), "{text}");
    let (_, other_token) = person(&pool, "rm-other").await;
    let (other_workspace, _) = workspace(&state, &other_token).await;
    let (status, _, text) = call(
        &state,
        "POST",
        path,
        &naming(&other_token, &workspace_id),
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "a stranger: {text}");
    assert!(text.contains("workspace_not_found"), "{text}");
    // The other workspace, connected to its own Gauzy, removing the same worker on its own feed.
    let (status, _, text) = call(
        &state,
        "PUT",
        "/v1/seller-workspace/gauzy",
        &naming(&other_token, &other_workspace),
        Some(connect_body(&other_fake)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let (status, _, text) = call(
        &state,
        "POST",
        path,
        &naming(&other_token, &other_workspace),
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "its own feed: {text}");
    assert!(text.contains("gauzy_unknown_mapping"), "{text}");
    let (_, seller_token) = person(&pool, "rm-seller").await;
    let (status, _, text) = call(
        &state,
        "POST",
        "/v1/my/gauzy/mappings/remove",
        &session(&seller_token),
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "another seller: {text}");
    assert!(text.contains("gauzy_not_connected"), "{text}");
    let (_, read, _) = call(
        &state,
        "GET",
        "/v1/seller-workspace/gauzy",
        &session(&owner_token),
        None,
    )
    .await;
    assert_eq!(mapped(&read), 1, "every refusal left the mapping: {read}");

    // The control: the owner removes it.
    let (status, value, text) = call(
        &state,
        "POST",
        path,
        &session(&owner_token),
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(
        value["removed"]["employee_id"],
        "00000000-0000-4000-8000-0000000000e1"
    );
    let (_, read, _) = call(
        &state,
        "GET",
        "/v1/seller-workspace/gauzy",
        &session(&owner_token),
        None,
    )
    .await;
    assert_eq!(mapped(&read), 0, "{read}");
    let audited: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM workspace_audit WHERE workspace_id = $1 AND action = 'gauzy.unmap'",
    )
    .bind(&workspace_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audited, 1);
    let (status, _, text) = call(
        &state,
        "POST",
        path,
        &session(&owner_token),
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "already removed: {text}");
    assert!(text.contains("gauzy_unknown_mapping"), "{text}");
    // A malformed body is the API's own sentence, after authority.
    let (status, _, text) = call(
        &state,
        "POST",
        path,
        &session(&owner_token),
        Some(json!({ "worker_kind": "robot", "worker_ref": handle })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");

    // An admin removes as an admin maps.
    let (admin, admin_token) = person(&pool, "rm-admin").await;
    join(&pool, &workspace_id, &admin.id, "admin", &owner.id).await;
    let (status, _, text) = call(
        &state,
        "PUT",
        "/v1/seller-workspace/gauzy/mappings",
        &session(&admin_token),
        Some(mapping),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let (status, _, text) = call(&state, "POST", path, &session(&admin_token), Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{text}");
}

/// Inserts `count` records into a connection, each waiting for a person, in a known order: record
/// `i` sorts `i`th (`billing_day`, then `record_key`). A non-waiting record sits beside each, which
/// no page may list. Returns each waiting record's cursor, in order.
async fn waiting_records(pool: &PgPool, connection_id: &str, count: usize) -> Vec<String> {
    let prefix = unique("pg");
    let states = ["needs_mapping", "parked", "blocked_by_existing_time"];
    let mut cursors = Vec::with_capacity(count);
    for i in 0..count {
        let day = format!("2026-10-{:02}", 1 + i / 40);
        // Shaped like a real key: colons, and the day inside it too.
        let key = format!("ever-now:{prefix}:slot-{i:03}:{day}:account:w{i:03}");
        for (record_key, state) in [
            (key.clone(), states[i % 3]),
            (format!("{key}:pending"), "pending"),
        ] {
            sqlx::query(
                "INSERT INTO p_gauzy.record
                     (record_key, connection_id, source, seller_handle, slot_id, billing_day,
                      billing_tz, worker_kind, worker_ref, minutes, version, reason, state,
                      last_error)
                 VALUES ($1, $2, 'ever_now_slot', 'seller', $3, $4::TEXT::DATE, 'UTC', 'account',
                         $5, 30, 1, 'a sale', $6, 'waiting for a person')",
            )
            .bind(&record_key)
            .bind(connection_id)
            .bind(format!("slot-{i:03}"))
            .bind(&day)
            .bind(format!("w{i:03}"))
            .bind(state)
            .execute(pool)
            .await
            .expect("a record");
        }
        cursors.push(format!("{day}|{key}"));
    }
    cursors
}

/// The record keys a read listed.
fn listed(read: &Value) -> Vec<String> {
    read["attention"]
        .as_array()
        .unwrap()
        .iter()
        .map(|record| record["record_key"].as_str().unwrap().to_owned())
        .collect()
}

/// Gap 3 — the waiting list pages past fifty. 120 waiting records: the first page is records 0–49
/// with no `previous`; `next` gives 50–99 and crosses the boundary exactly (record 50 is first, 49
/// is not repeated); then 100–119 with no `next`; `previous` walks back to the same pages. Keyset:
/// a record written between two reads does not shift the next page. The counts stay whole. A stale
/// cursor is the first page; both directions at once is `422`. Signed out and a credential are
/// refused, a person outside the workspace is not found, and another seller's feed does not answer
/// with this one's records; a member reads (the read route's rule, the control).
#[tokio::test]
async fn the_waiting_list_pages_past_fifty_both_ways() {
    let Some(pool) = pool().await else { return };
    let fake = fake().await;
    let state = state(pool.clone(), Some(on(true)));
    let (owner, owner_token) = person(&pool, "page-owner").await;
    let (workspace_id, _) = workspace(&state, &owner_token).await;
    let connection_id = connect_workspace(&state, &owner_token, &fake).await;
    let cursors = waiting_records(&pool, &connection_id, 120).await;
    let key_of = |cursor: &str| cursor.split_once('|').unwrap().1.to_owned();
    let keys: Vec<String> = cursors.iter().map(|cursor| key_of(cursor)).collect();
    let owner_session = session(&owner_token);
    let read = |query: String| {
        let state = state.clone();
        let headers = owner_session.clone();
        async move {
            let (status, value, text) = call(
                &state,
                "GET",
                &format!("/v1/seller-workspace/gauzy{query}"),
                &headers,
                None,
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{query}: {text}");
            value
        }
    };

    let first = read(String::new()).await;
    assert_eq!(first["can_write"], true, "the owner may change the feed");
    assert_eq!(listed(&first), keys[..50], "the 50 oldest");
    assert_eq!(first["attention_page"]["limit"], 50);
    assert_eq!(first["attention_page"]["previous"], Value::Null);
    assert_eq!(first["attention_page"]["next"], json!(cursors[49]));
    let waiting = first["needs_mapping"].as_i64().unwrap()
        + first["parked"].as_i64().unwrap()
        + first["blocked_by_existing_time"].as_i64().unwrap();
    assert_eq!(waiting, 120, "the counts are whole, not the page's");

    let second = read(format!("?attention_after={}", enc(&cursors[49]))).await;
    assert_eq!(listed(&second), keys[50..100], "across the boundary");
    assert_eq!(second["attention_page"]["previous"], json!(cursors[50]));
    assert_eq!(second["attention_page"]["next"], json!(cursors[99]));

    let third = read(format!("?attention_after={}", enc(&cursors[99]))).await;
    assert_eq!(listed(&third), keys[100..], "the last 20");
    assert_eq!(third["attention_page"]["next"], Value::Null);
    assert_eq!(third["attention_page"]["previous"], json!(cursors[100]));

    // Back: before the third page's first record is the second page; before that, the first.
    let back = read(format!("?attention_before={}", enc(&cursors[100]))).await;
    assert_eq!(listed(&back), keys[50..100]);
    let start = read(format!("?attention_before={}", enc(&cursors[50]))).await;
    assert_eq!(listed(&start), keys[..50]);
    assert_eq!(start["attention_page"]["previous"], Value::Null);

    // Keyset: record 50 is written between two reads; the page after record 49 starts at 51.
    sqlx::query(
        "UPDATE p_gauzy.record SET state = 'written', gauzy_time_log_id = 'log-50'
          WHERE record_key = $1",
    )
    .bind(&keys[50])
    .execute(&pool)
    .await
    .unwrap();
    let shifted = read(format!("?attention_after={}", enc(&cursors[49]))).await;
    assert_eq!(listed(&shifted)[0], keys[51]);
    assert_eq!(listed(&shifted).len(), 50, "51–100: nothing skipped");

    // A cursor that is not one, or that points past everything, is the first page.
    for stale in [
        "?attention_after=not-a-cursor".to_owned(),
        format!("?attention_after={}", enc("2026-13-40|x")),
        format!("?attention_after={}", enc(&cursors[119])),
    ] {
        let page = read(stale.clone()).await;
        assert_eq!(listed(&page)[0], keys[0], "{stale}");
    }
    let (status, _, text) = call(
        &state,
        "GET",
        &format!(
            "/v1/seller-workspace/gauzy?attention_after={}&attention_before={}",
            enc(&cursors[10]),
            enc(&cursors[90])
        ),
        &owner_session,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");

    // Who may page it.
    let after = format!(
        "/v1/seller-workspace/gauzy?attention_after={}",
        enc(&cursors[49])
    );
    let (status, _, text) = call(&state, "GET", &after, &[], None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "signed out: {text}");
    let bearer = every_scope(&pool, &workspace_id, &owner.id).await;
    let (status, _, text) = call(&state, "GET", &after, &bearer, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a credential: {text}");
    let (_, stranger_token) = person(&pool, "page-stranger").await;
    let (status, _, text) = call(
        &state,
        "GET",
        &after,
        &naming(&stranger_token, &workspace_id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "a stranger: {text}");
    let (status, value, text) = call(
        &state,
        "GET",
        &format!("/v1/my/gauzy?attention_after={}", enc(&cursors[49])),
        &session(&stranger_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(
        value["connection"],
        Value::Null,
        "its own feed, not this one"
    );
    assert!(!text.contains(&keys[51]), "{text}");
    let (member, member_token) = person(&pool, "page-member").await;
    join(&pool, &workspace_id, &member.id, "member", &owner.id).await;
    let (status, value, text) = call(&state, "GET", &after, &session(&member_token), None).await;
    assert_eq!(status, StatusCode::OK, "a member reads: {text}");
    assert_eq!(listed(&value)[0], keys[51]);
    assert_eq!(
        value["can_write"], false,
        "a member reads, and is told it may not write"
    );
}

/// Why the settings page does not need `/v1/me` to say whether the signed-in account
/// is held by a workspace (`account.workspace_id`, spec 034 FR-005), so the settings page could send
/// such a seller to the workspace's feed. No account that can sign in is held:
///
/// - the schema makes holding and a mailbox exclusive (`account_email_xor_workspace`);
/// - a held account gets no session (FR-006), so it is never the account behind `/v1/me`.
///
/// So `/v1/me` stays `id`, `email`, `handle`. The control: the held account's own row DOES carry its
/// workspace, so the two refusals below are about holding, not about a column nobody fills. Owning
/// a workspace is not being held by one: the owner signs in as itself.
#[tokio::test]
async fn a_held_account_is_never_the_account_behind_me() {
    let Some(pool) = pool().await else { return };
    let state = state(pool.clone(), Some(on(true)));
    let (_, owner_token) = person(&pool, "me-owner").await;
    let (workspace_id, held_handle) = workspace(&state, &owner_token).await;
    let (status, value, text) = call(&state, "GET", "/v1/me", &session(&owner_token), None).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let mut fields: Vec<&str> = value
        .as_object()
        .map(|me| me.keys().map(String::as_str).collect())
        .unwrap_or_default();
    fields.sort_unstable();
    assert_eq!(fields, ["email", "handle", "id"], "{text}");

    // The account the workspace holds: its row carries the workspace (the control)…
    let mut conn = pool.acquire().await.unwrap();
    let held = ever_now_auth::account_by_handle(&mut conn, &held_handle)
        .await
        .unwrap()
        .expect("the held account");
    assert_eq!(held.workspace_id.as_deref(), Some(workspace_id.as_str()));
    // …and it can never be the account behind `/v1/me`: no session for it,
    let mut tx = conn.begin().await.unwrap();
    assert!(
        create_session(&mut tx, &held.id, OffsetDateTime::now_utc())
            .await
            .is_err(),
        "a held account cannot sign in (FR-006)"
    );
    tx.rollback().await.unwrap();
    // …and no held account with a mailbox of its own to sign in with.
    let mut tx = conn.begin().await.unwrap();
    let both = sqlx::query("INSERT INTO account (id, email, workspace_id) VALUES ($1, $2, $3)")
        .bind(ulid::Ulid::new().to_string())
        .bind(format!("{}@example.test", unique("held")))
        .bind(&workspace_id)
        .execute(&mut *tx)
        .await;
    let refused = both.expect_err("held and a mailbox are exclusive");
    assert!(
        refused.to_string().contains("account_email_xor_workspace"),
        "{refused}"
    );
    tx.rollback().await.unwrap();

    let (status, _, _) = call(&state, "GET", "/v1/me", &[], None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

// ── Reconnects and token rotation ───────────────────────────────────────────────────────────────────────────────

/// Connects the signed-in seller's own feed to `fake` and returns the connection's id.
async fn connect_mine(state: &AppState, token: &str, fake: &FakeGauzy) -> String {
    let (status, value, text) = call(
        state,
        "PUT",
        "/v1/my/gauzy",
        &session(token),
        Some(connect_body(fake)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    value["connection"]["id"].as_str().unwrap().to_owned()
}

/// Polls `check` every 50 ms until it holds, or fails the test with `what` after ten seconds.
async fn eventually<F, Fut>(what: &str, mut check: F)
where
    F: FnMut() -> Fut,
    Fut: core::future::Future<Output = bool>,
{
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !check().await {
        assert!(std::time::Instant::now() < deadline, "{what}");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

/// The credential the connection holds now, opened.
async fn sealed(pool: &PgPool, connection_id: &str) -> String {
    let mut conn = pool.acquire().await.unwrap();
    ever_now_plugin_gauzy::store::open_credential(&mut conn, &Keys::single(key()), connection_id)
        .await
        .expect("the stored credential opens")
        .expose()
        .to_owned()
}

/// A kept access token is bound to the Gauzy it was issued for. The seller reads A's employees
/// (A's token is now kept), disconnects, and connects B — the same connection id, another host. The
/// read of B's employees refreshes against B, and B never sees A's token. (The route also forgets
/// the kept token on connect; `connector.rs` holds the binding itself, without that.)
#[tokio::test]
async fn a_reconnect_to_another_gauzy_never_receives_the_old_token() {
    let Some(pool) = pool().await else { return };
    let first = named_fake().await;
    let second = named_fake().await;
    let state = state(pool.clone(), Some(on(true)));
    let (_, token) = person(&pool, "h1").await;
    let mine = session(&token);
    let id_a = connect_mine(&state, &token, &first).await;
    let (status, _, text) = call(&state, "GET", "/v1/my/gauzy/employees", &mine, None).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let kept = first.access_token().expect("A's access token");

    let (status, _, _) = call(&state, "POST", "/v1/my/gauzy/disconnect", &mine, None).await;
    assert_eq!(status, StatusCode::OK);
    let id_b = connect_mine(&state, &token, &second).await;
    assert_eq!(id_a, id_b, "a reconnect keeps the connection's id");
    second.clear_requests();
    let (status, value, text) = call(&state, "GET", "/v1/my/gauzy/employees", &mine, None).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(value["count"], 3);
    assert_eq!(second.refreshes(), 1, "B was asked for a token of its own");
    assert!(
        !second.bearers().contains(&kept),
        "A's access token reached B"
    );
    // The control: A's token really was presented somewhere — to A.
    assert!(first.bearers().contains(&kept));
}

/// The page gives up on the employee list (its deadline, a closed socket) while Gauzy is
/// answering the refresh. Gauzy rotated the moment it was asked; the read the caller abandoned runs
/// on and seals the rotated token, so the connection stays good: the next read works and nothing is
/// set aside. Without its own task, the rotated token is lost and the next read is refused.
#[tokio::test]
async fn a_read_the_caller_abandons_still_seals_the_rotated_token() {
    let Some(pool) = pool().await else { return };
    let fake = named_fake().await;
    let state = state(pool.clone(), Some(on(true)));
    let (_, token) = person(&pool, "h2").await;
    let mine = session(&token);
    let connection_id = connect_mine(&state, &token, &fake).await;
    fake.clear_requests();
    fake.slow(
        "/api/auth/refresh-token",
        std::time::Duration::from_millis(1_500),
    );

    // The caller walks away the moment the refresh has REACHED Gauzy (the fake logs a request on
    // arrival, then answers 1.5 s later), not after a fixed 300 ms: on a loaded CI runner the read
    // had not always got that far in 300 ms, so the caller left before any refresh existed and the
    // test failed on a refresh that was correctly never made.
    let gauzy = &fake;
    let gave_up = tokio::time::timeout(std::time::Duration::from_secs(30), async {
        tokio::select! {
            _ = call(&state, "GET", "/v1/my/gauzy/employees", &mine, None) => false,
            () = async {
                while gauzy.refreshes() < 1 {
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                }
            } => true,
        }
    })
    .await;
    assert_eq!(
        gave_up,
        Ok(true),
        "the caller stopped waiting mid-refresh (the read answered before Gauzy did, or never \
         reached it)"
    );
    eventually("the abandoned read never reached Gauzy", || async move {
        gauzy.refreshes() == 1
    })
    .await;
    let rotated = fake.refresh_token().expect("the token Gauzy rotated to");
    let (db, id, want) = (&pool, connection_id.as_str(), rotated.as_str());
    eventually(
        "the token Gauzy rotated to was never sealed: the abandoned read was cancelled",
        || async move { sealed(db, id).await == want },
    )
    .await;

    fake.slow("/api/auth/refresh-token", std::time::Duration::ZERO);
    fake.expire_access();
    let (status, _, text) = call(&state, "GET", "/v1/my/gauzy/employees", &mine, None).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let (_, read, _) = call(&state, "GET", "/v1/my/gauzy", &mine, None).await;
    assert_eq!(read["connection"]["status"], "active", "{read}");
}

/// At most `READS_AT_ONCE` employee reads run in one process: with every permit taken the read
/// is `409 gauzy_busy`, saying why, and Gauzy is not asked; with one left, it lists (the control).
/// And the planner lock is held only around the refresh: while Gauzy is slow to list, the writer
/// can take it.
#[tokio::test]
async fn employee_reads_are_capped_and_hold_the_lock_only_to_refresh() {
    let Some(pool) = pool().await else { return };
    let fake = named_fake().await;
    let settings = on(true);
    let reads = std::sync::Arc::clone(&settings.employee_reads);
    let tokens = std::sync::Arc::clone(&settings.tokens);
    let state = state(pool.clone(), Some(settings));
    let (_, token) = person(&pool, "m1").await;
    let mine = session(&token);
    let connection_id = connect_mine(&state, &token, &fake).await;
    fake.clear_requests();
    let at_once = u32::try_from(ever_now_plugin_gauzy::employees::READS_AT_ONCE).unwrap();

    let all = std::sync::Arc::clone(&reads)
        .acquire_many_owned(at_once)
        .await
        .unwrap();
    let (status, _, text) = call(&state, "GET", "/v1/my/gauzy/employees", &mine, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert!(
        text.contains("gauzy_busy") && text.contains("already reading"),
        "{text}"
    );
    assert!(fake.requests().is_empty(), "Gauzy was not asked");
    drop(all);
    // The control: one permit free is one read.
    let most = std::sync::Arc::clone(&reads)
        .acquire_many_owned(at_once - 1)
        .await
        .unwrap();
    let (status, _, text) = call(&state, "GET", "/v1/my/gauzy/employees", &mine, None).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    drop(most);
    assert_eq!(
        reads.available_permits(),
        ever_now_plugin_gauzy::employees::READS_AT_ONCE,
        "every permit came back"
    );

    // A slow listing, with no kept token: the read refreshes first, then lists.
    tokens.forget(&connection_id);
    fake.slow("/api/employee", std::time::Duration::from_millis(1_500));
    fake.clear_requests();
    let reading = tokio::spawn({
        let state = state.clone();
        let mine = mine.clone();
        async move { call(&state, "GET", "/v1/my/gauzy/employees", &mine, None).await }
    });
    let gauzy = &fake;
    eventually("the listing never reached Gauzy", || async move {
        gauzy
            .requests()
            .iter()
            .any(|request| request.target.starts_with("/api/employee"))
    })
    .await;
    assert_eq!(fake.refreshes(), 1, "the read refreshed before it listed");
    let mut conn = pool.acquire().await.unwrap();
    let mut writer = conn.begin().await.unwrap();
    assert!(
        ever_now_plugin_gauzy::writer::planner_lock(&mut writer, &connection_id)
            .await
            .unwrap(),
        "the read held the writer's lock while Gauzy was listing"
    );
    writer.rollback().await.unwrap();
    let (status, _, text) = reading.await.unwrap();
    assert_eq!(status, StatusCode::OK, "{text}");
}

/// A fake Gauzy whose organisation has `count` employees.
async fn crowded_fake(count: usize) -> FakeGauzy {
    let mut config = FakeConfig::with_employees(&[]);
    config.employees = (0..count)
        .map(|i| {
            (
                format!("00000000-0000-4000-8000-{i:012}"),
                format!("Person {i:04}"),
            )
        })
        .collect();
    FakeGauzy::start(config).await.expect("a fake Gauzy")
}

/// The list is read page by page until Gauzy's own `total`, even from a Gauzy whose pages are
/// smaller than asked for: 250 employees at 40 a page are all listed, each once, `complete`. Past the
/// client's bound (500), the answer says so: 640 counted, 500 listed, not `complete` — the console
/// then offers a typed id for anyone else.
#[tokio::test]
async fn the_employee_list_pages_through_gauzy_and_says_when_it_is_cut() {
    let Some(pool) = pool().await else { return };
    let state = state(pool.clone(), Some(on(true)));

    let paged = crowded_fake(250).await;
    paged.cap_employee_page(40);
    let (_, token) = person(&pool, "m2a").await;
    connect_mine(&state, &token, &paged).await;
    let (status, value, text) = call(
        &state,
        "GET",
        "/v1/my/gauzy/employees",
        &session(&token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(
        (&value["count"], &value["total"], &value["complete"]),
        (&json!(250), &json!(250), &json!(true))
    );
    let mut ids: Vec<&str> = value["employees"]
        .as_array()
        .unwrap()
        .iter()
        .map(|employee| employee["id"].as_str().unwrap())
        .collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 250, "each employee once");

    let crowded = crowded_fake(640).await;
    let (_, token) = person(&pool, "m2b").await;
    connect_mine(&state, &token, &crowded).await;
    let (status, value, text) = call(
        &state,
        "GET",
        "/v1/my/gauzy/employees",
        &session(&token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(
        (&value["count"], &value["total"], &value["complete"]),
        (&json!(500), &json!(640), &json!(false))
    );
}

/// Installs a trigger that refuses `action`'s audit row for one workspace, as a failing audit write
/// would; returns its name, for [`allow_audit`].
async fn refuse_audit(pool: &PgPool, workspace_id: &str, action: &str) -> String {
    let name = unique("n11_refuse_audit_").to_lowercase();
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "CREATE FUNCTION {name}() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN RAISE EXCEPTION 'the audit refused this row'; END $$"
    )))
    .execute(pool)
    .await
    .expect("a function");
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "CREATE TRIGGER {name} BEFORE INSERT ON workspace_audit FOR EACH ROW
         WHEN (NEW.workspace_id = '{workspace_id}' AND NEW.action = '{action}')
         EXECUTE FUNCTION {name}()"
    )))
    .execute(pool)
    .await
    .expect("a trigger");
    name
}

async fn allow_audit(pool: &PgPool, name: &str) {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "DROP TRIGGER {name} ON workspace_audit"
    )))
    .execute(pool)
    .await
    .expect("drop the trigger");
    sqlx::query(sqlx::AssertSqlSafe(format!("DROP FUNCTION {name}()")))
        .execute(pool)
        .await
        .expect("drop the function");
}

/// A mapping, and its removal, commit with their audit rows or not at all: with the audit
/// write refused, a removal leaves the mapping and a new mapping is not stored. The control: with
/// the audit allowed again, the same removal goes through.
#[tokio::test]
async fn a_mapping_change_and_its_audit_row_commit_together() {
    let Some(pool) = pool().await else { return };
    let fake = fake().await;
    let state = state(pool.clone(), Some(on(true)));
    let (_, owner_token) = person(&pool, "l1").await;
    let (workspace_id, handle) = workspace(&state, &owner_token).await;
    connect_workspace(&state, &owner_token, &fake).await;
    let owner = session(&owner_token);
    let (status, _, text) = call(
        &state,
        "PUT",
        "/v1/seller-workspace/gauzy/mappings",
        &owner,
        Some(json!({
            "worker_kind": "account", "worker_ref": handle,
            "employee_id": "00000000-0000-4000-8000-0000000000e1",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let mapped = |read: &Value| -> Vec<String> {
        read["mappings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|mapping| mapping["worker_ref"].as_str().unwrap().to_owned())
            .collect()
    };

    let unmap = refuse_audit(&pool, &workspace_id, "gauzy.unmap").await;
    let map = refuse_audit(&pool, &workspace_id, "gauzy.map").await;
    let (status, _, text) = call(
        &state,
        "POST",
        "/v1/seller-workspace/gauzy/mappings/remove",
        &owner,
        Some(json!({ "worker_kind": "account", "worker_ref": handle })),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{text}");
    let (status, _, text) = call(
        &state,
        "PUT",
        "/v1/seller-workspace/gauzy/mappings",
        &owner,
        Some(json!({
            "worker_kind": "member", "worker_ref": "grace",
            "employee_id": "00000000-0000-4000-8000-0000000000e1",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{text}");
    let (_, read, _) = call(&state, "GET", "/v1/seller-workspace/gauzy", &owner, None).await;
    assert_eq!(
        mapped(&read),
        vec![handle.clone()],
        "the removal and the new mapping were both rolled back: {read}"
    );
    allow_audit(&pool, &unmap).await;
    allow_audit(&pool, &map).await;

    // The control: the same removal, audited.
    let (status, _, text) = call(
        &state,
        "POST",
        "/v1/seller-workspace/gauzy/mappings/remove",
        &owner,
        Some(json!({ "worker_kind": "account", "worker_ref": handle })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let (_, read, _) = call(&state, "GET", "/v1/seller-workspace/gauzy", &owner, None).await;
    assert!(mapped(&read).is_empty(), "{read}");
}

/// Gauzy's own words do not reach the console from the employee read: a refusal is a fixed
/// sentence with its status. The control: the same words, from the same kind of refusal, do reach
/// the connect answer (which quotes Gauzy on purpose), so they really were in what Gauzy sent.
#[tokio::test]
async fn gauzys_words_stay_out_of_the_employee_read() {
    let Some(pool) = pool().await else { return };
    let state = state(pool.clone(), Some(on(true)));
    let said = r#"{"statusCode":403,"message":"tenant 7 is hosted on db-internal-3"}"#;

    let fake = named_fake().await;
    let (_, token) = person(&pool, "l3").await;
    connect_mine(&state, &token, &fake).await;
    fake.inject_on(
        "/api/employee",
        ever_now_gauzy_client::fake::Injected::Raw(403, said.to_owned()),
    );
    let (status, _, text) = call(
        &state,
        "GET",
        "/v1/my/gauzy/employees",
        &session(&token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{text}");
    assert!(
        text.contains("gauzy_refused") && text.contains("status 403"),
        "{text}"
    );
    assert!(!text.contains("db-internal-3"), "{text}");

    // The control.
    let other = named_fake().await;
    other.inject_on(
        "/api/employee",
        ever_now_gauzy_client::fake::Injected::Raw(403, said.to_owned()),
    );
    let (_, token) = person(&pool, "l3c").await;
    let (status, _, text) = call(
        &state,
        "PUT",
        "/v1/my/gauzy",
        &session(&token),
        Some(connect_body(&other)),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    assert!(text.contains("db-internal-3"), "{text}");
}

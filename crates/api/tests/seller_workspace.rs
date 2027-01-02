// SPDX-License-Identifier: Apache-2.0
//! Seller workspaces and the full listing API — spec 034's acceptance table, phase 1 (ruling D120).
//!
//! Every absence assertion carries its known-good control (constitution VII):
//!
//! - "the credential is refused on the buy side" means nothing without "and a session on the same
//!   route is not refused for that reason" — a route that refused everybody would pass.
//! - "workspace A gets 404 for B's account" means nothing without proving B's account exists and is
//!   reachable by an UNSCOPED lookup — the dirty resolver below — so the 404 is the scoping's doing.
//! - "a replay changes nothing" is checked as a row diff, with a control request that changes the
//!   kind, is refused, and still leaves the diff empty.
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

use std::sync::atomic::{AtomicU64, Ordering};

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use ever_now_api::{AppState, plugins, router};
use ever_now_auth::{
    Account, SeedKey, create_session, issue_login,
    staff::{begin_enrolment, confirm_enrolment},
    totp, verify_login,
};
use ever_now_db::{PgPool, apply as apply_migrations, connect};
use ever_now_realtime::Hub;
use serde_json::{Value, json};
use sqlx::{Acquire as _, Row as _};
use time::{Duration, OffsetDateTime};
use tower::ServiceExt as _;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — the workspace tenancy \
             and credential boundaries are safety properties and must not be skipped silently"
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

fn seed_key() -> SeedKey {
    use base64::Engine as _;
    SeedKey::from_base64(&base64::engine::general_purpose::STANDARD.encode([41_u8; 32]))
        .expect("a 32-byte key")
}

/// The launch posture with a second-factor key and a screen that passes, so a held submission is
/// never mistaken for one of this file's refusals.
async fn app_state() -> Option<AppState> {
    app_state_and_rail().await.map(|(state, _)| state)
}

/// [`app_state`], and the rail behind it, for a test that acts as the rail.
async fn app_state_and_rail() -> Option<(
    AppState,
    std::sync::Arc<ever_now_plugin_payments_fake::FakeRail>,
)> {
    // A fake rail, so the checkout lane is reachable and its refusal of a workspace credential is
    // the credential's refusal — not "this deployment has no checkout rail".
    let scope = ever_now_plugin_host::MoneyScope::from_parts(None, None).expect("scope");
    let rail = std::sync::Arc::new(ever_now_plugin_payments_fake::FakeRail::new());
    let mut state = AppState::new(Hub::new())
        .with_pool(pool().await?)
        .with_totp_key(Some(seed_key()))
        .with_checkout(ever_now_checkout::CheckoutDeps {
            backend: std::sync::Arc::new(ever_now_checkout::backend::FakeBackend::new(
                rail.clone(),
            )),
            scope,
            web_url: "http://web.test".to_owned(),
        });
    state.require_auth = true;
    let state = state.with_screen(
        Some(std::sync::Arc::new(
            ever_now_moderation_api::fake::FixedScreen::pass(),
        )),
        Some("test-policy".to_owned()),
    );
    Some((state, rail))
}

fn unique(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() % 1_000_000_000)
        .unwrap_or_default();
    format!("{label}{nanos}x{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// A handle the namespace admits: lowercase letter first, letters/digits/hyphens, ≤ 30.
fn handle(label: &str) -> String {
    let raw = unique(label).to_lowercase();
    raw.chars().take(28).collect()
}

struct Call<'a> {
    method: &'a str,
    path: String,
    headers: Vec<(&'a str, String)>,
    body: Option<Value>,
}

impl<'a> Call<'a> {
    fn new(method: &'a str, path: impl Into<String>) -> Self {
        Self {
            method,
            path: path.into(),
            headers: Vec::new(),
            body: None,
        }
    }
    fn session(mut self, token: &str) -> Self {
        self.headers.push(("x-ever-now-session", token.to_owned()));
        self
    }
    fn bearer(mut self, token: &str) -> Self {
        self.headers
            .push(("authorization", format!("Bearer {token}")));
        self
    }
    fn header(mut self, name: &'a str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }
    fn json(mut self, body: Value) -> Self {
        self.body = Some(body);
        self
    }
    async fn send(self, state: &AppState) -> (StatusCode, Value, String) {
        let mut builder = Request::builder().method(self.method).uri(&self.path);
        for (name, value) in &self.headers {
            builder = builder.header(*name, value);
        }
        let request = match self.body {
            Some(body) => builder
                .header("content-type", "application/json")
                .body(Body::from(body.to_string())),
            None => builder.body(Body::empty()),
        }
        .expect("a well-formed request");
        let response = router(state.clone())
            .oneshot(request)
            .await
            .expect("the router cannot fail");
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .expect("a body");
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let value = serde_json::from_str(&text).unwrap_or(Value::Null);
        (status, value, text)
    }
}

/// A person signed in with their own mailbox: the account and a live session token.
async fn person(state: &AppState, label: &str) -> (Account, String) {
    let pool = state.pool.as_ref().expect("a pool");
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    let issued = issue_login(
        &mut tx,
        &format!("{}@example.test", unique(label)),
        "http://web.test/login/verify",
        now,
    )
    .await
    .expect("a login");
    let account = verify_login(&mut tx, &issued.raw, now)
        .await
        .expect("a verification");
    let session = create_session(&mut tx, &account.id, now)
        .await
        .expect("a session");
    tx.commit().await.expect("commit");
    (account, session.raw)
}

/// Enrols the owner's second factor through the store (the routes have their own test below) and
/// returns the seed, so the test can compute live codes.
async fn enrol(state: &AppState, account: &Account) -> Vec<u8> {
    let pool = state.pool.as_ref().expect("a pool");
    let key = seed_key();
    let earlier = OffsetDateTime::now_utc() - Duration::minutes(2);
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    begin_enrolment(&mut tx, &key, account, "Ever Now test", false, earlier)
        .await
        .expect("enrol");
    tx.commit().await.expect("commit");
    let row =
        sqlx::query("SELECT secret_cipher, secret_nonce FROM account_totp WHERE account_id = $1")
            .bind(&account.id)
            .fetch_one(&mut *conn)
            .await
            .expect("a stored factor");
    let cipher: Vec<u8> = row.try_get("secret_cipher").expect("cipher");
    let nonce: Vec<u8> = row.try_get("secret_nonce").expect("nonce");
    let seed = key.open(&account.id, &cipher, &nonce).expect("open");
    let code = totp::code_at(
        &seed,
        totp::step_at(u64::try_from(earlier.unix_timestamp()).unwrap()),
    );
    let mut tx = conn.begin().await.expect("begin");
    confirm_enrolment(&mut tx, &key, &account.id, &code, true, earlier)
        .await
        .expect("confirm");
    tx.commit().await.expect("commit");
    seed.clone()
}

/// A current code. The replay defence accepts one code per 30-second step, and a test makes several
/// owner actions inside one step, so the fixture rewinds the recorded step — the state a later
/// minute would be in. Only this fixture does that; the routes never can.
async fn live_code(state: &AppState, account: &Account, seed: &[u8]) -> String {
    let pool = state.pool.as_ref().expect("a pool");
    sqlx::query("UPDATE account_totp SET last_used_step = NULL WHERE account_id = $1")
        .bind(&account.id)
        .execute(pool)
        .await
        .expect("rewind");
    totp::code_at(
        seed,
        totp::step_at(u64::try_from(OffsetDateTime::now_utc().unix_timestamp()).unwrap()),
    )
}

struct Fixture {
    workspace_id: String,
    owner: Account,
    owner_session: String,
    seed: Vec<u8>,
}

async fn workspace(state: &AppState, label: &str) -> Fixture {
    let (owner, owner_session) = person(state, label).await;
    let (status, value, text) = Call::new("POST", "/v1/my/workspaces")
        .session(&owner_session)
        .json(json!({ "name": format!("{label} workspace"), "accept_seller_terms": true }))
        .send(state)
        .await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    let workspace_id = value["workspace"]["id"].as_str().unwrap().to_owned();
    let seed = enrol(state, &owner).await;
    Fixture {
        workspace_id,
        owner,
        owner_session,
        seed,
    }
}

async fn mint(state: &AppState, fx: &Fixture, scopes: &[&str]) -> String {
    let code = live_code(state, &fx.owner, &fx.seed).await;
    let (status, value, text) = Call::new("POST", "/v1/seller-workspace/credentials")
        .session(&fx.owner_session)
        .header("ever-now-workspace", fx.workspace_id.clone())
        .header("ever-now-second-factor", code)
        .json(json!({ "name": "ever-ops-test", "scopes": scopes }))
        .send(state)
        .await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    assert_eq!(value["shown_once"], json!(true));
    let token = value["token"].as_str().unwrap().to_owned();
    assert!(token.starts_with("ever_now_ws_"), "{token}");
    token
}

/// Invites `who` as `role` (owner, with the factor) and has them accept, signed in as themselves.
async fn join(state: &AppState, fx: &Fixture, who: &Account, session: &str, role: &str) {
    let code = live_code(state, &fx.owner, &fx.seed).await;
    let (status, _, text) = Call::new("POST", "/v1/seller-workspace/members")
        .session(&fx.owner_session)
        .header("ever-now-second-factor", code)
        .json(json!({"email": who.email.clone().unwrap(), "role": role}))
        .send(state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let (status, _, text) = Call::new(
        "POST",
        format!("/v1/my/workspaces/{}/accept", fx.workspace_id),
    )
    .session(session)
    .send(state)
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
}

const ALL_SCOPES: &[&str] = &[
    "accounts.write",
    "listing.write",
    "availability.write",
    "webhooks.write",
    "events.read",
    "payouts.route",
    "payouts.read",
    "usage.write",
    "trial.decide",
];

async fn create_account(
    state: &AppState,
    token: &str,
    handle: &str,
    kind: &str,
    key: &str,
) -> (StatusCode, Value, String) {
    Call::new("POST", "/v1/seller-workspace/accounts")
        .bearer(token)
        .json(json!({
            "handle": handle, "kind": kind, "display_name": format!("Agent {handle}"),
            "idempotency_key": key,
        }))
        .send(state)
        .await
}

/// Every row this workspace owns, as one comparable string — what "a replay changes nothing" is
/// measured against.
async fn snapshot(state: &AppState, workspace_id: &str) -> String {
    let pool = state.pool.as_ref().expect("a pool");
    let accounts: Vec<(String, Option<String>, Option<String>)> =
        sqlx::query_as("SELECT id, handle, email FROM account WHERE workspace_id = $1 ORDER BY id")
            .bind(workspace_id)
            .fetch_all(pool)
            .await
            .expect("accounts");
    let requests: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT handle, idempotency_key, kind FROM workspace_account_request
          WHERE workspace_id = $1 ORDER BY handle",
    )
    .bind(workspace_id)
    .fetch_all(pool)
    .await
    .expect("requests");
    let cards: Vec<(String, Option<String>, String, i64)> = sqlx::query_as(
        "SELECT p.handle, p.display_name, p.kind, p.version FROM p_profiles.profile p
           JOIN account a ON a.handle = p.handle
          WHERE a.workspace_id = $1 ORDER BY p.handle",
    )
    .bind(workspace_id)
    .fetch_all(pool)
    .await
    .expect("cards");
    // Without the credential's own once-a-minute "used" line: it says a request came, not that it
    // changed anything, and on a slow machine a second minute begins inside the test.
    let audit: i64 = sqlx::query_scalar(
        "SELECT count(*)::BIGINT FROM workspace_audit WHERE workspace_id = $1 AND action <> $2",
    )
    .bind(workspace_id)
    .bind(ever_now_auth::workspace::ACTION_CREDENTIAL_USE)
    .fetch_one(pool)
    .await
    .expect("audit");
    format!("{accounts:?}|{requests:?}|{cards:?}|{audit}")
}

// ── A1: thirty accounts, twice ───────────────────────────────────────────────

#[tokio::test]
async fn a_credential_creates_thirty_accounts_and_the_replay_changes_nothing() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "thirty").await;
    let token = mint(&state, &fx, &["accounts.write", "listing.write"]).await;
    let mut created = Vec::new();
    for index in 0..30 {
        let h = handle(&format!("ws{index}"));
        let key = format!("create-{h}");
        let (status, value, text) = create_account(&state, &token, &h, "agent", &key).await;
        assert_eq!(status, StatusCode::CREATED, "{text}");
        assert_eq!(value["handle"], json!(h));
        assert_eq!(value["kind"], json!("agent"));
        created.push((h, key, value));
    }
    let before = snapshot(&state, &fx.workspace_id).await;
    // The replay comes in a later minute than the first run, as a real one does.
    sqlx::query("UPDATE workspace_credential SET last_used_at = NULL WHERE workspace_id = $1")
        .bind(&fx.workspace_id)
        .execute(state.pool.as_ref().expect("a pool"))
        .await
        .expect("an earlier use");
    for (h, key, first) in &created {
        let (status, value, text) = create_account(&state, &token, h, "agent", key).await;
        assert_eq!(status, StatusCode::OK, "a replay answers 200: {text}");
        assert_eq!(&value, first, "a replay answers the same account");
    }
    assert_eq!(
        snapshot(&state, &fx.workspace_id).await,
        before,
        "the second run of the same thirty requests changed a row"
    );

    // Control: the same handle with another kind is refused, and still changes nothing.
    let (h, key, _) = &created[0];
    let (status, _, text) = create_account(&state, &token, h, "human", key).await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert!(text.contains("seller_kind_mismatch"), "{text}");
    // And a key reused for another handle names the mismatch.
    let other = handle("wsother");
    let (status, _, text) = create_account(&state, &token, &other, "agent", key).await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert!(text.contains("idempotency_mismatch"), "{text}");
    assert_eq!(snapshot(&state, &fx.workspace_id).await, before);

    // None of the thirty has a mailbox, and the owner's console lists all of them.
    let pool = state.pool.as_ref().unwrap();
    let with_mail: i64 = sqlx::query_scalar(
        "SELECT count(*)::BIGINT FROM account WHERE workspace_id = $1 AND email IS NOT NULL",
    )
    .bind(&fx.workspace_id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(with_mail, 0);
    let (status, value, text) = Call::new("GET", "/v1/seller-workspace/accounts?limit=200")
        .session(&fx.owner_session)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(value["accounts"].as_array().unwrap().len(), 30);
}

#[tokio::test]
async fn a_taken_or_ill_formed_handle_is_refused_in_the_claim_paths_words() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "taken").await;
    let token = mint(&state, &fx, &["accounts.write"]).await;
    // A handle held by an account OUTSIDE the workspace.
    let (outsider, _) = person(&state, "outsider").await;
    let held = handle("held");
    let pool = state.pool.as_ref().unwrap();
    let mut conn = pool.acquire().await.unwrap();
    let mut tx = conn.begin().await.unwrap();
    ever_now_auth::claim_handle(&mut tx, &outsider.id, &held)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (status, _, text) = create_account(&state, &token, &held, "agent", "k-held").await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert!(text.contains("handle_taken"), "{text}");
    let (status, _, text) = create_account(&state, &token, "9bad", "agent", "k-bad").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    let (status, _, text) =
        create_account(&state, &token, &handle("kind"), "robot", "k-kind").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    // Control: a free, well-formed handle is created.
    let (status, _, text) =
        create_account(&state, &token, &handle("free"), "agent", "k-free").await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
}

// ── A2: no login, no session ─────────────────────────────────────────────────

#[tokio::test]
async fn a_workspace_account_cannot_sign_in_hold_a_session_or_a_key() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "nologin").await;
    let token = mint(&state, &fx, &["accounts.write"]).await;
    let (status, value, text) =
        create_account(&state, &token, &handle("nologin"), "agent", "k-nologin").await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    let account_id = value["id"].as_str().unwrap().to_owned();
    let pool = state.pool.as_ref().unwrap();
    let mut conn = pool.acquire().await.unwrap();
    let now = OffsetDateTime::now_utc();

    // Each refusal must be the WORKSPACE refusal, not an accident of some other rule — an
    // unactivated account is refused a key anyway, so the account is activated first and the
    // message is asserted.
    let owned_refusal = "a seller account a workspace owns cannot";
    let mut tx = conn.begin().await.unwrap();
    let refused = create_session(&mut tx, &account_id, now).await;
    assert!(
        refused
            .as_ref()
            .is_err_and(|e| e.to_string().contains(owned_refusal)),
        "a workspace account got a session: {refused:?}"
    );
    tx.rollback().await.unwrap();

    let mut tx = conn.begin().await.unwrap();
    sqlx::query("UPDATE account SET activated_at = now() WHERE id = $1")
        .bind(&account_id)
        .execute(&mut *tx)
        .await
        .unwrap();
    let caps = ever_now_auth::KeyCaps {
        per_bid_max_minor: 1_000,
        per_day_max_minor: 5_000,
        approval_threshold_minor: None,
        currency: "USD".to_owned(),
    };
    let refused =
        ever_now_auth::keys::issue_api_key(&mut tx, &account_id, "nope", &caps, now).await;
    assert!(
        refused
            .as_ref()
            .is_err_and(|e| e.to_string().contains(owned_refusal)),
        "a workspace account got an API key: {refused:?}"
    );
    tx.rollback().await.unwrap();

    let mut tx = conn.begin().await.unwrap();
    let refused = ever_now_auth::staff::create_admin_session(&mut tx, &account_id, now).await;
    assert!(
        refused
            .as_ref()
            .is_err_and(|e| e.to_string().contains(owned_refusal)),
        "a workspace account got a staff session: {refused:?}"
    );
    tx.rollback().await.unwrap();

    // Controls: the owner — a person — gets a session, and (activated) a key, on the same calls.
    let mut tx = conn.begin().await.unwrap();
    assert!(create_session(&mut tx, &fx.owner.id, now).await.is_ok());
    sqlx::query("UPDATE account SET activated_at = now() WHERE id = $1")
        .bind(&fx.owner.id)
        .execute(&mut *tx)
        .await
        .unwrap();
    assert!(
        ever_now_auth::keys::issue_api_key(&mut tx, &fx.owner.id, "ok", &caps, now)
            .await
            .is_ok()
    );
    tx.rollback().await.unwrap();
}

// ── A3: what the credential cannot reach ─────────────────────────────────────

#[tokio::test]
async fn the_credential_is_refused_on_every_route_it_must_not_reach() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "refused").await;
    let token = mint(&state, &fx, ALL_SCOPES).await;
    let (status, value, _) =
        create_account(&state, &token, &handle("refusedacct"), "agent", "k-ref").await;
    assert_eq!(status, StatusCode::CREATED);
    let seller = value["handle"].as_str().unwrap().to_owned();

    // Console-only inside the workspace surface.
    for (method, path, body) in [
        (
            "POST",
            "/v1/seller-workspace/credentials".to_owned(),
            json!({"name": "wider", "scopes": ["accounts.write"]}),
        ),
        (
            "GET",
            "/v1/seller-workspace/credentials".to_owned(),
            json!(null),
        ),
        (
            "POST",
            "/v1/seller-workspace/members".to_owned(),
            json!({"email": "x@example.test", "role": "admin"}),
        ),
        (
            "GET",
            "/v1/seller-workspace/members".to_owned(),
            json!(null),
        ),
        ("GET", "/v1/seller-workspace/audit".to_owned(), json!(null)),
        (
            "POST",
            "/v1/seller-workspace/credentials/anything/revoke".to_owned(),
            json!(null),
        ),
        (
            "POST",
            "/v1/seller-workspace/ownership".to_owned(),
            json!({"to_account_id": "anyone"}),
        ),
        (
            "POST",
            format!("/v1/seller-workspace/members/{}/remove", fx.owner.id),
            json!(null),
        ),
    ] {
        let mut call = Call::new(method, path.clone()).bearer(&token);
        if !body.is_null() {
            call = call.json(body);
        }
        let (status, _, text) = call.send(&state).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}: {text}");
        assert!(text.contains("console_only"), "{method} {path}: {text}");
    }

    // Everything outside the workspace surface: refused before any lookup.
    let outside = [
        ("GET", "/v1/my/overview".to_owned(), None),
        (
            "PUT",
            "/v1/my/profile".to_owned(),
            Some(json!({"display_name": "x"})),
        ),
        (
            "POST",
            "/v1/handles/claim".to_owned(),
            Some(json!({"handle": handle("grab")})),
        ),
        (
            "POST",
            format!("/v1/sellers/{seller}/bids"),
            Some(
                json!({"bidder": "x", "amount_minor": 1_000, "currency": "USD",
                        "idempotency_key": unique("bid")}),
            ),
        ),
        (
            "POST",
            "/v1/tags/rust/claims".to_owned(),
            Some(
                json!({"seller": seller, "amount_minor": 500, "currency": "USD",
                        "market": "agent", "idempotency_key": unique("claim")}),
            ),
        ),
        (
            "POST",
            "/v1/checkout/intents".to_owned(),
            Some(
                json!({"kind": "activation", "idempotency_key": unique("co"),
                        "accept": {"tos": "x", "privacy": "x"}}),
            ),
        ),
        ("GET", "/v1/my/keys".to_owned(), None),
        (
            "PUT",
            format!("/v1/sellers/{seller}/listing"),
            Some(json!({"block_minutes": 60, "floor_minor": 2_900, "currency": "USD"})),
        ),
    ];
    for (method, path, body) in &outside {
        let mut call = Call::new(method, path.clone()).bearer(&token);
        if let Some(body) = body {
            call = call.json(body.clone());
        }
        let (status, _, text) = call.send(&state).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}: {text}");
        assert!(
            text.contains("workspace_credential_not_accepted"),
            "{method} {path}: {text}"
        );
    }
    // Control: the SAME requests from a person's session are answered on their merits — whatever
    // that answer is, it is never the workspace-credential refusal, so the refusal above is the
    // credential's and not a route that refuses everybody.
    for (method, path, body) in &outside {
        let mut call = Call::new(method, path.clone()).session(&fx.owner_session);
        if let Some(body) = body {
            call = call.json(body.clone());
        }
        let (_, _, text) = call.send(&state).await;
        assert!(
            !text.contains("workspace_credential_not_accepted"),
            "{method} {path} refused a session as if it were a credential: {text}"
        );
    }

    // Controls: the owner's session reaches the console-only route and its own overview.
    let code = live_code(&state, &fx.owner, &fx.seed).await;
    let (status, _, text) = Call::new("POST", "/v1/seller-workspace/credentials")
        .session(&fx.owner_session)
        .header("ever-now-second-factor", code)
        .json(json!({"name": "second", "scopes": ["payouts.read"]}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    let (status, _, text) = Call::new("GET", "/v1/my/overview")
        .session(&fx.owner_session)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
}

#[tokio::test]
async fn a_scope_bounds_the_credential_and_a_role_bounds_the_person() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "scopes").await;
    let writer = mint(&state, &fx, &["accounts.write", "listing.write"]).await;
    let reader = mint(&state, &fx, &["payouts.read"]).await;
    let (_, value, _) = create_account(&state, &writer, &handle("scoped"), "agent", "k-s").await;
    let id = value["id"].as_str().unwrap().to_owned();
    // On sale needs somewhere to be paid: routed first, to a payee that can receive.
    let payee = usable_payee(&state, &fx).await;
    route_as_owner(&state, &fx, &id, &payee).await;
    let listing = json!({"block_minutes": 60, "floor_minor": 2_900, "currency": "USD"});

    let (status, _, text) = Call::new("PUT", format!("/v1/seller-workspace/accounts/{id}/listing"))
        .bearer(&reader)
        .json(listing.clone())
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(
        text.contains("missing_scope") && text.contains("listing.write"),
        "{text}"
    );
    let (status, _, text) =
        create_account(&state, &reader, &handle("noscope"), "agent", "k-n").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(text.contains("accounts.write"), "{text}");
    // Control: the writer's same call succeeds.
    let (status, _, text) = Call::new("PUT", format!("/v1/seller-workspace/accounts/{id}/listing"))
        .bearer(&writer)
        .json(listing.clone())
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");

    // People: a member reads, an admin writes.
    let (member, member_session) = person(&state, "member").await;
    let (admin, admin_session) = person(&state, "admin").await;
    for (who, session, role) in [
        (&member, &member_session, "member"),
        (&admin, &admin_session, "admin"),
    ] {
        join(&state, &fx, who, session, role).await;
    }
    let bump = json!({"block_minutes": 60, "floor_minor": 3_100, "currency": "USD"});
    let (status, _, text) = Call::new("PUT", format!("/v1/seller-workspace/accounts/{id}/listing"))
        .session(&member_session)
        .json(bump.clone())
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(text.contains("role_read_only"), "{text}");
    let (status, _, text) = Call::new("GET", format!("/v1/seller-workspace/accounts/{id}"))
        .session(&member_session)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "a member reads: {text}");
    let (status, _, text) = Call::new("PUT", format!("/v1/seller-workspace/accounts/{id}/listing"))
        .session(&admin_session)
        .json(bump)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "an admin writes: {text}");
    // An admin is not the owner: minting stays the owner's.
    let (status, _, text) = Call::new("POST", "/v1/seller-workspace/credentials")
        .session(&admin_session)
        .json(json!({"name": "admin-made", "scopes": ["payouts.read"]}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(text.contains("owner_only"), "{text}");
}

// ── A4: tenancy ──────────────────────────────────────────────────────────────

/// A DIRTY resolver: the lookup the API would make if it forgot the workspace. It exists only to be
/// the control — it must FIND workspace B's account from workspace A's side, so the `404`s below are
/// proven to be the workspace scoping's doing and not an account that was never there.
async fn dirty_lookup(state: &AppState, account_id: &str) -> Option<String> {
    sqlx::query_scalar("SELECT id FROM account WHERE id = $1")
        .bind(account_id)
        .fetch_optional(state.pool.as_ref().unwrap())
        .await
        .unwrap()
}

#[tokio::test]
async fn workspace_a_cannot_read_or_write_workspace_b() {
    let Some(state) = app_state().await else {
        return;
    };
    let a = workspace(&state, "tenanta").await;
    let b = workspace(&state, "tenantb").await;
    let token_a = mint(&state, &a, ALL_SCOPES).await;
    let token_b = mint(&state, &b, ALL_SCOPES).await;
    let (_, value, _) = create_account(&state, &token_b, &handle("bacct"), "agent", "k-b").await;
    let b_account = value["id"].as_str().unwrap().to_owned();

    let listing = json!({"block_minutes": 60, "floor_minor": 2_900, "currency": "USD"});
    for (method, path, body) in [
        (
            "GET",
            format!("/v1/seller-workspace/accounts/{b_account}"),
            None,
        ),
        (
            "PATCH",
            format!("/v1/seller-workspace/accounts/{b_account}"),
            Some(json!({"paused": true})),
        ),
        (
            "GET",
            format!("/v1/seller-workspace/accounts/{b_account}/profile"),
            None,
        ),
        (
            "PUT",
            format!("/v1/seller-workspace/accounts/{b_account}/profile"),
            Some(json!({"display_name": "hijacked"})),
        ),
        (
            "GET",
            format!("/v1/seller-workspace/accounts/{b_account}/listing"),
            None,
        ),
        (
            "PUT",
            format!("/v1/seller-workspace/accounts/{b_account}/listing"),
            Some(listing.clone()),
        ),
    ] {
        let mut call = Call::new(method, path.clone()).bearer(&token_a);
        if let Some(body) = body {
            call = call.json(body);
        }
        let (status, _, text) = call.send(&state).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path}: {text}");
    }
    // A's list does not contain B's account; B's own credential reads it (control).
    let (_, value, _) = Call::new("GET", "/v1/seller-workspace/accounts")
        .bearer(&token_a)
        .send(&state)
        .await;
    assert!(
        value["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["id"] != json!(b_account))
    );
    let (status, _, text) = Call::new("GET", format!("/v1/seller-workspace/accounts/{b_account}"))
        .bearer(&token_b)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    // The dirty control: an unscoped lookup finds it — the 404s above are the scoping.
    assert_eq!(
        dirty_lookup(&state, &b_account).await.as_deref(),
        Some(b_account.as_str())
    );
    // A person who is not a member of B cannot select B with the header.
    let (status, _, text) = Call::new("GET", "/v1/seller-workspace")
        .session(&a.owner_session)
        .header("ever-now-workspace", b.workspace_id.clone())
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{text}");
}

// ── A5: API price = console price; If-Match ──────────────────────────────────

#[tokio::test]
async fn api_and_console_prices_agree_and_a_stale_if_match_is_refused() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "prices").await;
    let token = mint(&state, &fx, &["accounts.write", "listing.write"]).await;
    let (_, value, _) = create_account(&state, &token, &handle("priced"), "agent", "k-p").await;
    let id = value["id"].as_str().unwrap().to_owned();
    // On sale needs somewhere to be paid: routed first, to a payee that can receive.
    let payee = usable_payee(&state, &fx).await;
    route_as_owner(&state, &fx, &id, &payee).await;
    let seller = value["handle"].as_str().unwrap().to_owned();
    let path = format!("/v1/seller-workspace/accounts/{id}/listing");

    let (status, first, text) = Call::new("PUT", path.clone())
        .bearer(&token)
        .json(json!({"block_minutes": 60, "floor_minor": 2_900, "currency": "USD"}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(first["source"], json!("workspace_api"));
    let v1 = first["version"].as_str().unwrap().to_owned();

    // The owner overrides in the console.
    let (status, second, text) = Call::new("PUT", path.clone())
        .session(&fx.owner_session)
        .json(json!({"block_minutes": 60, "floor_minor": 3_900, "currency": "USD"}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let v2 = second["version"].as_str().unwrap().to_owned();
    assert_ne!(v1, v2);

    // The pull returns the console's value, its source and the new version.
    let (_, pulled, _) = Call::new("GET", path.clone())
        .bearer(&token)
        .send(&state)
        .await;
    assert_eq!(pulled["floor_minor"], json!(3_900));
    assert_eq!(pulled["source"], json!("console"));
    assert_eq!(pulled["version"], json!(v2));

    // A stale If-Match is refused and writes nothing.
    let (status, _, text) = Call::new("PUT", path.clone())
        .bearer(&token)
        .header("if-match", format!("\"{v1}\""))
        .json(json!({"block_minutes": 60, "floor_minor": 1_900, "currency": "USD"}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::PRECONDITION_FAILED, "{text}");
    assert!(text.contains("version_mismatch"), "{text}");
    // The public market reads the same floor the console set.
    let (status, market, text) = Call::new("GET", format!("/v1/sellers/{seller}/market"))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(
        text.contains("3900") || market.to_string().contains("3900"),
        "the market shows another price: {text}"
    );
    // Control: the current If-Match is accepted.
    let (status, third, text) = Call::new("PUT", path.clone())
        .bearer(&token)
        .header("if-match", v2.clone())
        .json(json!({"block_minutes": 60, "floor_minor": 4_900, "currency": "USD"}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");

    // A PUT that changes nothing moves no version and writes no audit row.
    let audit_before = snapshot(&state, &fx.workspace_id).await;
    let (status, fourth, text) = Call::new("PUT", path.clone())
        .bearer(&token)
        .json(json!({"block_minutes": 60, "floor_minor": 4_900, "currency": "USD"}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(fourth["version"], third["version"]);
    assert_eq!(snapshot(&state, &fx.workspace_id).await, audit_before);
    // A body below the minimum sale is refused exactly as the console route refuses it.
    let (status, _, text) = Call::new("PUT", path)
        .bearer(&token)
        .json(json!({"block_minutes": 60, "floor_minor": 100, "currency": "USD"}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
}

#[tokio::test]
async fn deactivation_pauses_and_reactivation_restores_what_was_there() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "deact").await;
    let token = mint(&state, &fx, &["accounts.write", "listing.write"]).await;
    let (_, value, _) = create_account(&state, &token, &handle("deact"), "agent", "k-d").await;
    let id = value["id"].as_str().unwrap().to_owned();
    let account = format!("/v1/seller-workspace/accounts/{id}");
    // On sale needs somewhere to be paid: routed first, to a payee that can receive.
    let payee = usable_payee(&state, &fx).await;
    route_as_owner(&state, &fx, &id, &payee).await;
    let (status, _, text) = Call::new("PUT", format!("{account}/listing"))
        .bearer(&token)
        .json(json!({"block_minutes": 60, "floor_minor": 2_900, "currency": "USD"}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");

    let (_, after, _) = Call::new("PATCH", account.clone())
        .bearer(&token)
        .json(json!({"deactivated": true}))
        .send(&state)
        .await;
    assert_eq!(after["deactivated"], json!(true));
    assert_eq!(
        after["paused"],
        json!(true),
        "deactivation stops the selling"
    );
    let (_, after, _) = Call::new("PATCH", account.clone())
        .bearer(&token)
        .json(json!({"deactivated": false}))
        .send(&state)
        .await;
    assert_eq!(after["deactivated"], json!(false));
    assert_eq!(
        after["paused"],
        json!(false),
        "reactivation restores the sale"
    );

    // A listing the seller paused themselves stays paused through the round trip.
    Call::new("PATCH", account.clone())
        .bearer(&token)
        .json(json!({"paused": true}))
        .send(&state)
        .await;
    Call::new("PATCH", account.clone())
        .bearer(&token)
        .json(json!({"deactivated": true}))
        .send(&state)
        .await;
    let (_, after, _) = Call::new("PATCH", account.clone())
        .bearer(&token)
        .json(json!({"deactivated": false}))
        .send(&state)
        .await;
    assert_eq!(after["paused"], json!(true));
}

/// The workspace's own payee, onboarded by its owner AND able to receive: the rail's onboarding
/// finished, as far as this deployment has been told. The standing is written to the store the
/// way the rail's `account.updated` notification writes it, because that stored copy is what the
/// API reads when it decides whether an account may go on sale.
async fn usable_payee(state: &AppState, fx: &Fixture) -> String {
    let payee = onboard_own_payee(state, fx).await;
    let deps = state.checkout.as_ref().expect("a rail");
    let entity = deps.scope.platform_entity.clone();
    let mut conn = state.pool.as_ref().unwrap().acquire().await.unwrap();
    let held = deps
        .backend
        .workspace_payees(&mut conn, &entity, &fx.workspace_id)
        .await
        .expect("the workspace's payees");
    assert_eq!(held.len(), 1, "the fixture attaches one payee");
    for one in held {
        let standing = ever_now_payments_api::PayeeStanding {
            position: one.record.position.clone(),
            can_receive: true,
            onboarding_complete: true,
            blocked_reason: None,
            outstanding: Vec::new(),
        };
        deps.backend
            .update_payee(&mut conn, &entity, &standing, OffsetDateTime::now_utc())
            .await
            .expect("the standing is stored");
    }
    payee
}

/// Routes `account` to `payee` as the workspace's owner: what an account needs before it can be
/// put on sale.
async fn route_as_owner(state: &AppState, fx: &Fixture, account: &str, payee: &str) {
    let (status, _, text) = Call::new(
        "PUT",
        format!("/v1/seller-workspace/accounts/{account}/payee"),
    )
    .session(&fx.owner_session)
    .header("ever-now-workspace", fx.workspace_id.clone())
    .json(json!({ "payee_id": payee }))
    .send(state)
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
}

/// Whether the seller's listing is paused, read from the table; `None` before a listing exists.
async fn listing_paused(state: &AppState, handle: &str) -> Option<bool> {
    sqlx::query_scalar("SELECT paused FROM p_auction.listing WHERE seller = $1")
        .bind(handle)
        .fetch_optional(state.pool.as_ref().unwrap())
        .await
        .expect("the listing")
}

/// A workspace account goes ON sale only once it is routed to a payee that can receive. A sale
/// does not read the payee: the buyer would be charged for a sale nobody can be paid for yet.
/// Held on every way in through this API — a first listing, `paused: false` in a listing write,
/// a resume — for a credential and for the owner's session alike, each refusal writing nothing;
/// a payee that is attached and cannot receive yet is refused under its own code; and the same
/// ways in are open once the payee can receive.
#[tokio::test]
async fn an_account_with_no_payee_is_not_put_on_sale_where_there_is_a_rail() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "nopayee").await;
    let token = mint(&state, &fx, &["accounts.write", "listing.write"]).await;
    let h = handle("nopayee");
    let (_, value, _) = create_account(&state, &token, &h, "agent", "k-np").await;
    let id = value["id"].as_str().unwrap().to_owned();
    let account = format!("/v1/seller-workspace/accounts/{id}");
    let refused = |status: StatusCode, text: &str| {
        assert_eq!(status, StatusCode::CONFLICT, "{text}");
        assert!(
            text.contains("payee_required")
                && text.contains("route this account to a payee before putting it on sale"),
            "{text}"
        );
    };

    // A first listing that would be on sale: refused, and no listing exists afterwards.
    let audited = audit_count(&state, &fx.workspace_id).await;
    let (status, _, text) = Call::new("PUT", format!("{account}/listing"))
        .bearer(&token)
        .json(json!({"block_minutes": 60, "floor_minor": 2_900, "currency": "USD"}))
        .send(&state)
        .await;
    refused(status, &text);
    assert_eq!(listing_paused(&state, &h).await, None, "nothing was listed");
    assert_eq!(audit_count(&state, &fx.workspace_id).await, audited);

    // The same listing, paused: written. Public, with a price, and not for sale.
    let (status, _, text) = Call::new("PUT", format!("{account}/listing"))
        .bearer(&token)
        .json(json!({"block_minutes": 60, "floor_minor": 2_900, "currency": "USD", "paused": true}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(listing_paused(&state, &h).await, Some(true));
    let audited = audit_count(&state, &fx.workspace_id).await;

    // A resume, by the credential and by the owner's own session ("Resume selling").
    let (status, _, text) = Call::new("PATCH", account.clone())
        .bearer(&token)
        .json(json!({"paused": false}))
        .send(&state)
        .await;
    refused(status, &text);
    let (status, _, text) = Call::new("PATCH", account.clone())
        .session(&fx.owner_session)
        .header("ever-now-workspace", fx.workspace_id.clone())
        .json(json!({"paused": false}))
        .send(&state)
        .await;
    refused(status, &text);
    // `paused: false` in a listing write, with a new floor beside it: refused whole. The floor
    // is not moved either, because the refusal drops the write's transaction.
    let (status, _, text) = Call::new("PUT", format!("{account}/listing"))
        .bearer(&token)
        .json(
            json!({"block_minutes": 60, "floor_minor": 9_900, "currency": "USD", "paused": false}),
        )
        .send(&state)
        .await;
    refused(status, &text);
    let (_, listing, _) = Call::new("GET", format!("{account}/listing"))
        .bearer(&token)
        .send(&state)
        .await;
    assert_eq!(listing["floor_minor"], json!(2_900), "{listing}");
    assert_eq!(listing["paused"], json!(true), "{listing}");
    assert_eq!(
        audit_count(&state, &fx.workspace_id).await,
        audited,
        "no refusal wrote an audit row"
    );
    // The control for "refused whole": the same write without the resume is taken.
    let (status, _, text) = Call::new("PUT", format!("{account}/listing"))
        .bearer(&token)
        .json(json!({"block_minutes": 60, "floor_minor": 9_900, "currency": "USD"}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(
        listing_paused(&state, &h).await,
        Some(true),
        "and it stays paused"
    );

    // Routed to a payee that cannot receive YET (its onboarding is not finished): attached is
    // not payable. Refused under its own code, and still nothing is written.
    let payee = onboard_own_payee(&state, &fx).await;
    route_as_owner(&state, &fx, &id, &payee).await;
    let audited = audit_count(&state, &fx.workspace_id).await;
    let (status, _, text) = Call::new("PATCH", account.clone())
        .bearer(&token)
        .json(json!({"paused": false}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert!(text.contains("payee_cannot_receive"), "{text}");
    assert!(!text.contains("payee_required"), "{text}");
    assert_eq!(listing_paused(&state, &h).await, Some(true));
    assert_eq!(audit_count(&state, &fx.workspace_id).await, audited);

    // The payee can receive: the same resume is taken, and so is `paused: false` in a listing
    // write.
    assert_eq!(
        usable_payee(&state, &fx).await,
        payee,
        "the same payee, now payable"
    );
    let (status, after, text) = Call::new("PATCH", account.clone())
        .bearer(&token)
        .json(json!({"paused": false}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(after["paused"], json!(false));
    Call::new("PATCH", account.clone())
        .bearer(&token)
        .json(json!({"paused": true}))
        .send(&state)
        .await;
    let (status, _, text) = Call::new("PUT", format!("{account}/listing"))
        .bearer(&token)
        .json(
            json!({"block_minutes": 60, "floor_minor": 9_900, "currency": "USD", "paused": false}),
        )
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(listing_paused(&state, &h).await, Some(false));

    // And a routed account's FIRST listing may be on sale at once.
    let h2 = handle("nopayee2");
    let (_, value, _) = create_account(&state, &token, &h2, "agent", "k-np2").await;
    let id2 = value["id"].as_str().unwrap().to_owned();
    route_as_owner(&state, &fx, &id2, &payee).await;
    let (status, _, text) = Call::new(
        "PUT",
        format!("/v1/seller-workspace/accounts/{id2}/listing"),
    )
    .bearer(&token)
    .json(json!({"block_minutes": 60, "floor_minor": 2_900, "currency": "USD"}))
    .send(&state)
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(listing_paused(&state, &h2).await, Some(false));
}

/// An account that is ALREADY on sale with no payee — listed before the rule, or by a writer
/// that is not this API — is not touched: its listing can still be written, and a resume of what
/// is not paused changes nothing. But once it is off sale it comes back only with a payee: a
/// reactivation that would restore its sale is refused, and leaves it deactivated and paused.
#[tokio::test]
async fn an_unrouted_account_already_on_sale_is_left_alone_until_it_leaves_sale() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "legacy").await;
    let token = mint(&state, &fx, &["accounts.write", "listing.write"]).await;
    let h = handle("legacy");
    let (_, value, _) = create_account(&state, &token, &h, "agent", "k-lg").await;
    let id = value["id"].as_str().unwrap().to_owned();
    let account = format!("/v1/seller-workspace/accounts/{id}");
    Call::new("PUT", format!("{account}/listing"))
        .bearer(&token)
        .json(json!({"block_minutes": 60, "floor_minor": 2_900, "currency": "USD", "paused": true}))
        .send(&state)
        .await;
    // On sale with no payee, as an account listed before the rule is.
    sqlx::query("UPDATE p_auction.listing SET paused = FALSE WHERE seller = $1")
        .bind(&h)
        .execute(state.pool.as_ref().unwrap())
        .await
        .expect("put on sale around the API");

    // Not touched: a listing write and a resume of what is not paused are both taken.
    let (status, _, text) = Call::new("PUT", format!("{account}/listing"))
        .bearer(&token)
        .json(
            json!({"block_minutes": 60, "floor_minor": 3_900, "currency": "USD", "paused": false}),
        )
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let (status, after, text) = Call::new("PATCH", account.clone())
        .bearer(&token)
        .json(json!({"paused": false}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(after["paused"], json!(false));

    // Deactivated, it leaves sale. Reactivating would restore the sale: refused, nothing changed.
    let (_, after, _) = Call::new("PATCH", account.clone())
        .bearer(&token)
        .json(json!({"deactivated": true}))
        .send(&state)
        .await;
    assert_eq!(after["paused"], json!(true));
    let (status, _, text) = Call::new("PATCH", account.clone())
        .bearer(&token)
        .json(json!({"deactivated": false}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert!(text.contains("payee_required"), "{text}");
    let (_, still, _) = Call::new("GET", account.clone())
        .bearer(&token)
        .send(&state)
        .await;
    assert_eq!(still["deactivated"], json!(true), "{still}");
    assert_eq!(still["paused"], json!(true), "{still}");

    // Routed to a payee that can receive, the same reactivation restores the sale.
    let payee = usable_payee(&state, &fx).await;
    route_as_owner(&state, &fx, &id, &payee).await;
    let (status, after, text) = Call::new("PATCH", account.clone())
        .bearer(&token)
        .json(json!({"deactivated": false}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(after["deactivated"], json!(false));
    assert_eq!(after["paused"], json!(false));
}

/// The rule from the other side: an account that is ON SALE is not moved to a payee that cannot
/// receive, because that would leave on sale exactly what a resume refuses. Refused, the route
/// stands and the account keeps selling. Paused, the same account may be routed there (an owner
/// prepares it while the onboarding is under way) — and is then refused the resume.
#[tokio::test]
async fn an_account_on_sale_is_not_rerouted_to_a_payee_that_cannot_receive() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "reroute").await;
    let token = mint(
        &state,
        &fx,
        &["accounts.write", "listing.write", "payouts.route"],
    )
    .await;
    let h = handle("reroute");
    let (_, value, _) = create_account(&state, &token, &h, "agent", &h).await;
    let id = value["id"].as_str().unwrap().to_owned();
    let account = format!("/v1/seller-workspace/accounts/{id}");
    let receiving = usable_payee(&state, &fx).await;
    route_as_owner(&state, &fx, &id, &receiving).await;
    let (status, _, text) = Call::new("PUT", format!("{account}/listing"))
        .bearer(&token)
        .json(json!({"block_minutes": 60, "floor_minor": 2_900, "currency": "USD"}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(listing_paused(&state, &h).await, Some(false));

    // A second payee the workspace holds, whose onboarding is not finished: attached through
    // the rail's own store, as an attachment leaves it. Its standing says it cannot receive.
    let deps = state.checkout.as_ref().expect("a rail");
    let entity = deps.scope.platform_entity.clone();
    let (holder, _) = person(&state, "reroutepayee").await;
    let position =
        ever_now_payments_api::RailRef::new(deps.scope.rail.clone(), unique("fake_acct_pending"));
    {
        let mut conn = state.pool.as_ref().unwrap().acquire().await.unwrap();
        let now = OffsetDateTime::now_utc();
        deps.backend
            .remember_payee(&mut conn, &entity, &holder.id, &position)
            .await
            .expect("a payee");
        deps.backend
            .grant_payee(
                &mut conn,
                &entity,
                &position,
                &fx.workspace_id,
                ever_now_checkout::backend::GrantKind::SellerOfRecord,
                &fx.owner.id,
                now,
            )
            .await
            .expect("the grant");
    }
    let (_, listed, text) = Call::new("GET", "/v1/seller-workspace/payees")
        .bearer(&token)
        .send(&state)
        .await;
    let pending = listed["payees"]
        .as_array()
        .unwrap_or_else(|| panic!("{text}"))
        .iter()
        .find(|payee| payee["kyc"]["can_receive"] == json!(false))
        .unwrap_or_else(|| panic!("a payee that cannot receive: {text}"))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(pending, receiving);

    // On sale: refused, the route stands, the account keeps selling, nothing is audited.
    let audited = audit_count(&state, &fx.workspace_id).await;
    let (status, _, text) = route_to(&state, &token, &id, &pending).await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert!(text.contains("payee_cannot_receive"), "{text}");
    let (_, still, _) = Call::new("GET", account.clone())
        .bearer(&token)
        .send(&state)
        .await;
    assert_eq!(still["payee"], json!(receiving), "{still}");
    assert_eq!(still["paused"], json!(false), "{still}");
    assert_eq!(audit_count(&state, &fx.workspace_id).await, audited);

    // Paused, the same route is taken — and the way back onto sale is shut until it can be paid.
    Call::new("PATCH", account.clone())
        .bearer(&token)
        .json(json!({"paused": true}))
        .send(&state)
        .await;
    let (status, routed, text) = route_to(&state, &token, &id, &pending).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(routed["changed"], json!(true), "{routed}");
    let (status, _, text) = Call::new("PATCH", account.clone())
        .bearer(&token)
        .json(json!({"paused": false}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert!(text.contains("payee_cannot_receive"), "{text}");
    // The control: back to the payee that can receive, it is resumed.
    let (status, _, text) = route_to(&state, &token, &id, &receiving).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let (status, after, text) = Call::new("PATCH", account.clone())
        .bearer(&token)
        .json(json!({"paused": false}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(after["paused"], json!(false));
}

/// A resume and a deactivation in ONE request cancel out: nothing goes on sale, so the request
/// is not refused, even for an account with no payee at all. What it leaves is an account that
/// is deactivated and paused — and whose reactivation would put it on sale, which is asked then.
#[tokio::test]
async fn a_resume_and_a_deactivation_in_one_request_put_nothing_on_sale_and_are_not_refused() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "cancel").await;
    let token = mint(&state, &fx, &["accounts.write", "listing.write"]).await;
    let h = handle("cancel");
    let (_, value, _) = create_account(&state, &token, &h, "agent", &h).await;
    let id = value["id"].as_str().unwrap().to_owned();
    let account = format!("/v1/seller-workspace/accounts/{id}");
    Call::new("PUT", format!("{account}/listing"))
        .bearer(&token)
        .json(json!({"block_minutes": 60, "floor_minor": 2_900, "currency": "USD", "paused": true}))
        .send(&state)
        .await;
    // The control for "not refused": the resume alone IS refused for this account.
    let (status, _, text) = Call::new("PATCH", account.clone())
        .bearer(&token)
        .json(json!({"paused": false}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");

    let (status, after, text) = Call::new("PATCH", account.clone())
        .bearer(&token)
        .json(json!({"paused": false, "deactivated": true}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(after["deactivated"], json!(true), "{after}");
    assert_eq!(after["paused"], json!(true), "{after}");
    assert_eq!(
        listing_paused(&state, &h).await,
        Some(true),
        "committed paused"
    );

    // What the request recorded: the seller-level pause was lifted, and the deactivation is
    // what pauses the listing now. Both rows are true of the account: together they say why a
    // reactivation would put it on sale, which a log with only the second could not.
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT action, detail::TEXT FROM workspace_audit
          WHERE workspace_id = $1 AND target = $2
            AND action IN ('account.resume', 'account.deactivate')
          ORDER BY id",
    )
    .bind(&fx.workspace_id)
    .bind(&id)
    .fetch_all(state.pool.as_ref().unwrap())
    .await
    .unwrap();
    let actions: Vec<(String, Value)> = rows
        .into_iter()
        .map(|(action, detail)| (action, serde_json::from_str(&detail).expect("json")))
        .collect();
    assert_eq!(
        actions,
        vec![
            ("account.resume".to_owned(), json!({})),
            (
                "account.deactivate".to_owned(),
                json!({"paused_by_deactivation": true})
            ),
        ]
    );

    // And the sale that reactivating would restore is asked for then: refused, nothing changed.
    let (status, _, text) = Call::new("PATCH", account.clone())
        .bearer(&token)
        .json(json!({"deactivated": false}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert!(text.contains("payee_required"), "{text}");
    let (_, still, _) = Call::new("GET", account.clone())
        .bearer(&token)
        .send(&state)
        .await;
    assert_eq!(still["deactivated"], json!(true), "{still}");
    assert_eq!(still["paused"], json!(true), "{still}");
}

/// How a direct lane's body says it refused a bid or a purchase it understood.
const REJECTED: &str = "\"outcome\":\"rejected\"";

/// A signed-in buyer's session, for the direct lanes.
async fn buyer_session(state: &AppState) -> String {
    let (_, session) = person(state, "lanebuyer").await;
    session
}

/// What each lane that can take a sale answers for `seller`: the checkout, the direct bid and the
/// direct purchase, as `(status, text)`, in that order.
async fn every_lane(state: &AppState, seller: &str) -> [(StatusCode, String); 3] {
    let buyer = buyer_session(state).await;
    let (checkout, _, checkout_text) = Call::new("POST", "/v1/checkout/intents")
        .json(json!({
            "kind": "purchase", "seller": seller, "offer": "hours:10",
            "idempotency_key": unique("lane"), "email": "lane-buyer@example.test",
            "accept": {"tos": "x", "privacy": "x"},
        }))
        .send(state)
        .await;
    let (bid, _, bid_text) = Call::new("POST", format!("/v1/sellers/{seller}/bids"))
        .session(&buyer)
        .json(json!({
            "amount_minor": 9_900, "currency": "USD", "idempotency_key": unique("lanebid"),
        }))
        .send(state)
        .await;
    let (purchase, _, purchase_text) = Call::new("POST", format!("/v1/sellers/{seller}/purchases"))
        .session(&buyer)
        .json(json!({"offer": "hours:10", "idempotency_key": unique("lanebuy")}))
        .send(state)
        .await;
    [
        (checkout, checkout_text),
        (bid, bid_text),
        (purchase, purchase_text),
    ]
}

/// How many sales and prepared payments exist for `seller`: slots, bids that were not rejected,
/// and checkout rows.
async fn taken(state: &AppState, seller: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM p_auction.slot WHERE seller = $1)
              + (SELECT count(*) FROM p_auction.bid b JOIN p_auction.round r ON r.id = b.round_id
                  WHERE r.seller = $1 AND b.outcome <> 'rejected')
              + (SELECT count(*) FROM checkout_intent WHERE seller = $1)",
    )
    .bind(seller)
    .fetch_one(state.pool.as_ref().unwrap())
    .await
    .unwrap()
}

/// The rule, lane by lane. A workspace account with no payee that can receive is asked to go on
/// sale and is refused; so no lane that can take a sale takes one for it — not the checkout, not
/// the direct bid, not the direct purchase. Then the same account, routed to a payee that can
/// receive, is put on sale, and a lane takes a sale: the test would pass trivially if the lanes
/// refused everybody.
///
/// Run twice: in a process with the demo rail, where the checkout AND the direct lanes are open;
/// and in a process with NO rail, where the direct lanes are open and the worker would settle
/// them on its own rail. Without the rule both halves fail at the resume: the listing goes on
/// sale and the lanes take the sale.
#[tokio::test]
async fn no_lane_takes_a_sale_for_a_workspace_account_that_cannot_be_paid() {
    let Some(with_rail) = app_state().await else {
        return;
    };
    let mut no_rail = with_rail.clone();
    no_rail.checkout = None;

    for (posture, state) in [("demo rail", &with_rail), ("no rail", &no_rail)] {
        // The workspace and its listing are made where a payee could exist, so the only thing
        // that differs between the two runs is the process the resume and the sale are asked of.
        let fx = workspace(&with_rail, "lanes").await;
        let token = mint(&with_rail, &fx, &["accounts.write", "listing.write"]).await;
        let h = handle("lanes");
        let (_, value, _) = create_account(&with_rail, &token, &h, "agent", &h).await;
        let id = value["id"].as_str().unwrap().to_owned();
        let account = format!("/v1/seller-workspace/accounts/{id}");
        let fixed = json!({
            "block_minutes": 60, "floor_minor": 2_900, "currency": "USD",
            "mode": "fixed_price", "list_price_minor": 2_900,
            "offers": [{"hours": 10}], "paused": true,
        });
        let (status, _, text) = Call::new("PUT", format!("{account}/listing"))
            .bearer(&token)
            .json(fixed)
            .send(&with_rail)
            .await;
        assert_eq!(status, StatusCode::OK, "{posture}: {text}");

        // Asked to go on sale: refused, in this process.
        let (status, _, text) = Call::new("PATCH", account.clone())
            .bearer(&token)
            .json(json!({"paused": false}))
            .send(state)
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{posture}: {text}");
        assert!(text.contains("payee_required"), "{posture}: {text}");
        assert_eq!(listing_paused(state, &h).await, Some(true), "{posture}");

        // So no lane takes a sale. Each refuses; nothing is booked, held or prepared.
        for (lane, (status, text)) in ["checkout", "direct bid", "direct purchase"]
            .iter()
            .zip(every_lane(state, &h).await)
        {
            // A lane says no with a status, or with `200 {"outcome":"rejected"}`: the direct
            // lanes' own way of refusing a bid or a purchase they understood.
            assert!(
                !status.is_success() || text.contains(REJECTED),
                "{posture}, {lane}: {status} {text}"
            );
        }
        assert_eq!(taken(state, &h).await, 0, "{posture}: nothing was taken");
    }

    // The control, where a payee can exist: routed to one that can receive, the account goes on
    // sale and the direct purchase lane takes the sale the loop above was refused.
    let fx = workspace(&with_rail, "lanesok").await;
    let token = mint(&with_rail, &fx, &["accounts.write", "listing.write"]).await;
    let h = handle("lanesok");
    let (_, value, _) = create_account(&with_rail, &token, &h, "agent", &h).await;
    let id = value["id"].as_str().unwrap().to_owned();
    let payee = usable_payee(&with_rail, &fx).await;
    route_as_owner(&with_rail, &fx, &id, &payee).await;
    let (status, _, text) = Call::new("PUT", format!("/v1/seller-workspace/accounts/{id}/listing"))
        .bearer(&token)
        .json(json!({
            "block_minutes": 60, "floor_minor": 2_900, "currency": "USD",
            "mode": "fixed_price", "list_price_minor": 2_900, "offers": [{"hours": 10}],
        }))
        .send(&with_rail)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(listing_paused(&with_rail, &h).await, Some(false));
    let [_, _, (purchase, text)] = every_lane(&with_rail, &h).await;
    assert!(
        purchase.is_success() && !text.contains(REJECTED),
        "a sale is taken once it can be paid: {purchase} {text}"
    );
    assert!(taken(&with_rail, &h).await > 0);
}

// ── A9: the owner's second factor ────────────────────────────────────────────

#[tokio::test]
async fn owner_only_actions_require_a_code_once_enrolled() {
    let Some(state) = app_state().await else {
        return;
    };
    // An owner who has not enrolled.
    let (owner, session) = person(&state, "nofactor").await;
    let (status, value, text) = Call::new("POST", "/v1/my/workspaces")
        .session(&session)
        .json(json!({"name": "factorless", "accept_seller_terms": true}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    let _ = value;
    // A session suffices before enrolment, including on self-hosts without a key.
    let mut unconfigured = state.clone();
    unconfigured.totp_key = None;
    for (app, name) in [(&state, "optional"), (&unconfigured, "without-key")] {
        let (status, _, _) = Call::new("POST", "/v1/seller-workspace/credentials")
            .session(&session)
            .json(json!({"name": name, "scopes": ["events.read"]}))
            .send(app)
            .await;
        assert_eq!(status, StatusCode::CREATED);
    }
    // A staff grant is still protected before the first factor is confirmed.
    let pool = state.pool.as_ref().unwrap();
    sqlx::query(
        "INSERT INTO account_scope (account_id, scope, granted_by) VALUES ($1, 'ledger.read', $1)",
    )
    .bind(&owner.id)
    .execute(pool)
    .await
    .expect("grant staff scope");
    let (status, _, text) = Call::new("POST", "/v1/seller-workspace/credentials")
        .session(&session)
        .json(json!({"name": "staff", "scopes": ["events.read"]}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(text.contains("second_factor_required"));
    sqlx::query(
        "UPDATE account_scope SET revoked_at = now(), revoked_by = $1 WHERE account_id = $1",
    )
    .bind(&owner.id)
    .execute(pool)
    .await
    .expect("revoke staff scope");

    // A supplied code must still be verified.
    let mint_body = json!({"name": "early", "scopes": ["accounts.write"]});
    let (status, _, text) = Call::new("POST", "/v1/seller-workspace/credentials")
        .session(&session)
        .header("ever-now-second-factor", "123456")
        .json(mint_body.clone())
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(text.contains("second_factor_required"), "{text}");

    let seed = enrol(&state, &owner).await;
    let (status, _, text) = Call::new("POST", "/v1/seller-workspace/credentials")
        .session(&session)
        .json(mint_body.clone())
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "no header: {text}");
    assert!(text.contains("second_factor_required"), "{text}");
    let (status, _, text) = Call::new("POST", "/v1/seller-workspace/credentials")
        .session(&session)
        .header("ever-now-second-factor", "000000")
        .json(mint_body.clone())
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "wrong code: {text}");
    assert!(text.contains("second_factor_invalid"), "{text}");
    // The wrong code was COUNTED toward the lockout: the refusal committed its counter rather than
    // rolling it back with the request (D97 §1.3).
    let failed: i32 =
        sqlx::query_scalar("SELECT failed_attempts FROM account_totp WHERE account_id = $1")
            .bind(&owner.id)
            .fetch_one(state.pool.as_ref().unwrap())
            .await
            .unwrap();
    assert!(failed >= 1, "a wrong code went uncounted");
    // Control: the right code mints.
    let code = live_code(&state, &owner, &seed).await;
    let (status, _, text) = Call::new("POST", "/v1/seller-workspace/credentials")
        .session(&session)
        .header("ever-now-second-factor", code)
        .json(mint_body)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::CREATED, "{text}");

    // Losing the key after enrolment can never turn protection off.
    let (status, _, text) = Call::new("POST", "/v1/seller-workspace/credentials")
        .session(&session)
        .json(json!({"name": "no-key", "scopes": ["accounts.write"]}))
        .send(&unconfigured)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(text.contains("second_factor_unavailable"));

    // A deployment without EVER_NOW_TOTP_KEY refuses, naming the key.
    let mut keyless = state.clone();
    keyless.totp_key = None;
    let (status, _, text) = Call::new("POST", "/v1/seller-workspace/credentials")
        .session(&session)
        .header("ever-now-second-factor", "123456")
        .json(json!({"name": "keyless", "scopes": ["accounts.write"]}))
        .send(&keyless)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(text.contains("EVER_NOW_TOTP_KEY"), "{text}");
}

#[tokio::test]
async fn the_public_site_enrols_a_second_factor_through_its_routes() {
    let Some(state) = app_state().await else {
        return;
    };
    let (owner, session) = person(&state, "enrolroute").await;
    let (status, value, text) = Call::new("POST", "/v1/my/second-factor/enrol")
        .session(&session)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(value["recovery_codes"].as_array().unwrap().len(), 10);
    let pool = state.pool.as_ref().unwrap();
    let row =
        sqlx::query("SELECT secret_cipher, secret_nonce FROM account_totp WHERE account_id = $1")
            .bind(&owner.id)
            .fetch_one(pool)
            .await
            .unwrap();
    let seed = seed_key()
        .open(
            &owner.id,
            &row.get::<Vec<u8>, _>("secret_cipher"),
            &row.get::<Vec<u8>, _>("secret_nonce"),
        )
        .unwrap();
    let code = totp::code_at(
        &seed,
        totp::step_at(u64::try_from(OffsetDateTime::now_utc().unix_timestamp()).unwrap()),
    );
    let (status, _, text) = Call::new("POST", "/v1/my/second-factor/confirm")
        .session(&session)
        .json(json!({"code": "000000", "codes_acknowledged": true}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a wrong code: {text}");
    let (status, _, text) = Call::new("POST", "/v1/my/second-factor/confirm")
        .session(&session)
        .json(json!({"code": code, "codes_acknowledged": true}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    // Replacing a live factor without presenting it is refused.
    let (status, _, text) = Call::new("POST", "/v1/my/second-factor/enrol")
        .session(&session)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
}

/// How many rows `action` has on `workspace_id`'s audit log.
async fn factor_rows(state: &AppState, workspace_id: &str, action: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM workspace_audit WHERE workspace_id = $1 AND action = $2",
    )
    .bind(workspace_id)
    .bind(action)
    .fetch_one(state.pool.as_ref().unwrap())
    .await
    .unwrap()
}

/// What the overview says about the caller's second factor.
async fn factor_of(state: &AppState, session: &str, workspace_id: &str) -> Value {
    let (_, value, _) = Call::new("GET", "/v1/seller-workspace")
        .session(session)
        .header("ever-now-workspace", workspace_id.to_owned())
        .send(state)
        .await;
    value["caller"]["second_factor"].clone()
}

/// Spends (or tries to spend) one recovery code as the signed-in person.
async fn recover_with(state: &AppState, session: &str, code: &str) -> (StatusCode, Value, String) {
    Call::new("POST", "/v1/my/second-factor/recover")
        .session(session)
        .json(json!({ "code": code }))
        .send(state)
        .await
}

/// The seed stored for `account`, opened: what their authenticator holds.
async fn seed_of(state: &AppState, account: &Account) -> Vec<u8> {
    let row =
        sqlx::query("SELECT secret_cipher, secret_nonce FROM account_totp WHERE account_id = $1")
            .bind(&account.id)
            .fetch_one(state.pool.as_ref().unwrap())
            .await
            .unwrap();
    seed_key()
        .open(
            &account.id,
            &row.get::<Vec<u8>, _>("secret_cipher"),
            &row.get::<Vec<u8>, _>("secret_nonce"),
        )
        .unwrap()
}

/// Sets up a second factor THROUGH THE ROUTES, as a person does: the ten codes are the ones they
/// were shown, and the seed is the one their authenticator took. Returns both.
async fn sets_up_a_factor(
    state: &AppState,
    account: &Account,
    session: &str,
) -> (Vec<u8>, Vec<String>) {
    let (status, enrolled, text) = Call::new("POST", "/v1/my/second-factor/enrol")
        .session(session)
        .send(state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let codes: Vec<String> = enrolled["recovery_codes"]
        .as_array()
        .unwrap_or_else(|| panic!("{text}"))
        .iter()
        .map(|code| code.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(codes.len(), 10);
    let seed = seed_of(state, account).await;
    let code = live_code(state, account, &seed).await;
    let (status, _, text) = Call::new("POST", "/v1/my/second-factor/confirm")
        .session(session)
        .json(json!({"code": code, "codes_acknowledged": true}))
        .send(state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    (seed, codes)
}

/// A second live session of the same person: another browser, or somebody else's.
async fn another_session(state: &AppState, account: &Account) -> String {
    let mut conn = state.pool.as_ref().unwrap().acquire().await.unwrap();
    ever_now_auth::create_session(&mut conn, &account.id, OffsetDateTime::now_utc())
        .await
        .expect("a session")
        .raw
}

/// The mails waiting for `email` whose subject says a second factor was turned off.
async fn recovery_mails(state: &AppState, email: &str) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT body FROM mail_outbox
          WHERE to_email = $1 AND subject LIKE 'The second factor on your Ever Now account%'
          ORDER BY id",
    )
    .bind(email)
    .fetch_all(state.pool.as_ref().unwrap())
    .await
    .unwrap()
}

/// An owner who has lost the authenticator gets back in with ONE recovery code (spec 047 FR-010).
/// The code turns the factor off rather than standing in for it; it works once; the person is
/// mailed; each workspace they own says so in its audit log; and afterwards a fresh enrolment
/// needs no old code and retires what was left of the set.
#[tokio::test]
async fn an_owner_who_lost_the_authenticator_recovers_with_one_code() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().unwrap();
    let (owner, session) = person(&state, "recover").await;
    let email = owner.email.clone().expect("a person has an address");
    let (_, codes) = sets_up_a_factor(&state, &owner, &session).await;

    // Two workspaces of theirs, and one of somebody else's that must hear nothing of this.
    let mut mine = Vec::new();
    for name in ["recover one", "recover two"] {
        let (status, value, text) = Call::new("POST", "/v1/my/workspaces")
            .session(&session)
            .json(json!({ "name": name, "accept_seller_terms": true }))
            .send(&state)
            .await;
        assert_eq!(status, StatusCode::CREATED, "{text}");
        mine.push(value["workspace"]["id"].as_str().unwrap().to_owned());
    }
    let other = workspace(&state, "recoverother").await;
    assert_eq!(
        factor_of(&state, &session, &mine[0]).await,
        json!({"available": true, "staff": false, "enrolled": true, "recovery_codes_left": 10})
    );

    // A code that is nobody's: refused, counted, and nothing is reset, audited or mailed.
    let (status, _, text) = recover_with(&state, &session, "not-a-recovery-code").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(text.contains("recovery_code_invalid"), "{text}");
    assert_eq!(
        factor_of(&state, &session, &mine[0]).await["enrolled"],
        json!(true)
    );
    assert_eq!(
        factor_rows(&state, &mine[0], "second_factor.recover").await,
        0
    );
    assert!(recovery_mails(&state, &email).await.is_empty());
    let failed: i32 =
        sqlx::query_scalar("SELECT failed_attempts FROM account_totp WHERE account_id = $1")
            .bind(&owner.id)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(failed, 1, "a wrong recovery code counts toward the lockout");

    // The real one: the factor is off, and each of THEIR workspaces says so.
    let (status, value, text) = recover_with(&state, &session, &codes[3]).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(value["enrolled"], json!(false), "{value}");
    assert!(!text.contains(&codes[3]), "the code is not echoed: {text}");
    // No code of the old set can be spent on a factor that is off, so none is counted as left.
    assert_eq!(
        factor_of(&state, &session, &mine[0]).await,
        json!({"available": true, "staff": false, "enrolled": false, "recovery_codes_left": 0})
    );
    for workspace_id in &mine {
        assert_eq!(
            factor_rows(&state, workspace_id, "second_factor.recover").await,
            1,
            "{workspace_id}"
        );
    }
    assert_eq!(
        factor_rows(&state, &other.workspace_id, "second_factor.recover").await,
        0
    );
    let detail: String = sqlx::query_scalar(
        "SELECT detail::TEXT FROM workspace_audit
          WHERE workspace_id = $1 AND action = 'second_factor.recover'",
    )
    .bind(&mine[0])
    .fetch_one(pool)
    .await
    .unwrap();
    assert!(!detail.contains(&codes[3]), "{detail}");

    // The person is told, once, at their own address, and the mail carries no code.
    let mails = recovery_mails(&state, &email).await;
    assert_eq!(mails.len(), 1, "{mails:?}");
    assert!(
        mails[0].contains("turned off with a recovery code"),
        "{}",
        mails[0]
    );
    assert!(mails[0].contains("If this was not you"), "{}", mails[0]);
    for code in &codes {
        assert!(!mails[0].contains(code), "a code in the mail");
    }

    // A factor that is off has nothing to recover: a second code is refused and NOT spent, and
    // nobody is mailed or audited again.
    let (status, _, text) = recover_with(&state, &session, &codes[4]).await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert!(text.contains("second_factor_not_enrolled"), "{text}");
    let spent: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM account_recovery_code WHERE account_id = $1 AND used_at IS NOT NULL",
    )
    .bind(&owner.id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(spent, 1, "one code was spent, and only one");
    assert_eq!(recovery_mails(&state, &email).await.len(), 1);
    assert_eq!(
        factor_rows(&state, &mine[0], "second_factor.recover").await,
        1
    );

    // Setting up again needs no old code, is on the workspaces' logs, and retires the old set:
    // with the new factor live, a code of the old set is refused and a new one is not.
    let (_, fresh) = sets_up_a_factor(&state, &owner, &session).await;
    for workspace_id in &mine {
        assert_eq!(
            factor_rows(&state, workspace_id, "second_factor.enrol").await,
            1
        );
        assert_eq!(
            factor_rows(&state, workspace_id, "second_factor.confirm").await,
            1
        );
    }
    assert_eq!(
        factor_of(&state, &session, &mine[0]).await,
        json!({"available": true, "staff": false, "enrolled": true, "recovery_codes_left": 10})
    );
    let (status, _, text) = recover_with(&state, &session, &codes[4]).await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "a code of the old set: {text}"
    );
    let (status, _, text) = recover_with(&state, &session, &fresh[0]).await;
    assert_eq!(status, StatusCode::OK, "a code of the new set: {text}");
}

/// The attack a recovery exists to end. The phone is gone, with the authenticator on it and a
/// browser still signed in. The owner recovers. Neither thing the thief holds may then work: a
/// code of the lost authenticator must not confirm the old factor back into service, and the
/// thief's session must not be able to enrol a factor of its own.
#[tokio::test]
async fn a_recovery_retires_the_lost_authenticator_and_signs_every_other_session_out() {
    let Some(state) = app_state().await else {
        return;
    };
    let (owner, session) = person(&state, "retire").await;
    let (old_seed, codes) = sets_up_a_factor(&state, &owner, &session).await;
    let (status, value, text) = Call::new("POST", "/v1/my/workspaces")
        .session(&session)
        .json(json!({ "name": "retire", "accept_seller_terms": true }))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    let workspace_id = value["workspace"]["id"].as_str().unwrap().to_owned();
    // The thief's browser: a second live session of the same account.
    let thief = another_session(&state, &owner).await;
    let (status, _, _) = Call::new("GET", "/v1/my/workspaces")
        .session(&thief)
        .send(&state)
        .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the control: that session works before"
    );

    let (status, value, text) = recover_with(&state, &session, &codes[0]).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(value["sessions_signed_out"], json!(1), "{value}");

    // The thief's session is gone: it reads nothing, and it cannot set up a factor of its own.
    let (status, _, text) = Call::new("GET", "/v1/my/workspaces")
        .session(&thief)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{text}");
    let (status, _, text) = Call::new("POST", "/v1/my/second-factor/enrol")
        .session(&thief)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{text}");
    // The session that recovered is the one that stays.
    let (status, _, text) = Call::new("GET", "/v1/my/workspaces")
        .session(&session)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");

    // The lost authenticator: a code that is CORRECT for the old seed, right now, cannot confirm
    // it back into service — not even from the owner's own session. Computed here and not with
    // `live_code`: that fixture rewinds the row's replay step, which is the very thing a recovery
    // sets to retire the seed, and a test that undid it would be testing nothing.
    let code_of_the_lost_phone = || {
        totp::code_at(
            &old_seed,
            totp::step_at(u64::try_from(OffsetDateTime::now_utc().unix_timestamp()).unwrap()),
        )
    };
    let old_code = code_of_the_lost_phone();
    let (status, _, text) = Call::new("POST", "/v1/my/second-factor/confirm")
        .session(&session)
        .json(json!({"code": old_code, "codes_acknowledged": true}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(text.contains("turned off with a recovery code"), "{text}");
    assert_eq!(
        factor_of(&state, &session, &workspace_id).await["enrolled"],
        json!(false),
        "the old factor is not live again"
    );
    // Recovery turns protection off. A session works, but the retired code must be refused.
    let (status, _, _) = Call::new("POST", "/v1/seller-workspace/credentials")
        .session(&session)
        .header("ever-now-workspace", workspace_id.clone())
        .json(json!({ "name": "recovered", "scopes": ["events.read"] }))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let old_code = code_of_the_lost_phone();
    let (status, _, text) = Call::new("POST", "/v1/seller-workspace/credentials")
        .session(&session)
        .header("ever-now-workspace", workspace_id.clone())
        .header("ever-now-second-factor", old_code)
        .json(json!({ "name": "after-recovery", "scopes": ["events.read"] }))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(text.contains("second_factor_required"), "{text}");

    // The way out is a NEW factor, which needs no old code: a new seed, and its codes work.
    let (new_seed, _) = sets_up_a_factor(&state, &owner, &session).await;
    assert_ne!(new_seed, old_seed);
    let code = live_code(&state, &owner, &new_seed).await;
    let (status, _, text) = Call::new("POST", "/v1/seller-workspace/credentials")
        .session(&session)
        .header("ever-now-workspace", workspace_id.clone())
        .header("ever-now-second-factor", code)
        .json(json!({ "name": "after-recovery", "scopes": ["events.read"] }))
        .send(&state)
        .await;
    assert!(status.is_success(), "{status}: {text}");
}

/// The lockout is one budget across both lanes, and it is checked before the code is looked at:
/// wrong recovery codes lock the authenticator's own check, and while the lock stands a VALID
/// recovery code is refused and left unspent.
#[tokio::test]
async fn wrong_recovery_codes_share_the_authenticators_lockout_and_a_valid_one_waits_it_out() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().unwrap();
    let (owner, session) = person(&state, "recoverlock").await;
    let (seed, codes) = sets_up_a_factor(&state, &owner, &session).await;
    let (_, value, _) = Call::new("POST", "/v1/my/workspaces")
        .session(&session)
        .json(json!({ "name": "recoverlock", "accept_seller_terms": true }))
        .send(&state)
        .await;
    let workspace_id = value["workspace"]["id"].as_str().unwrap().to_owned();

    let mut last = StatusCode::OK;
    for attempt in 0..8 {
        let (status, _, _) = recover_with(&state, &session, &format!("wrong-{attempt}")).await;
        last = status;
        if status == StatusCode::TOO_MANY_REQUESTS {
            break;
        }
        assert_eq!(status, StatusCode::FORBIDDEN, "attempt {attempt}");
    }
    assert_eq!(
        last,
        StatusCode::TOO_MANY_REQUESTS,
        "the lockout was reached"
    );

    // Locked for the authenticator as well: a correct code is refused while it stands.
    let code = live_code(&state, &owner, &seed).await;
    let (status, _, text) = Call::new("POST", "/v1/seller-workspace/credentials")
        .session(&session)
        .header("ever-now-workspace", workspace_id.clone())
        .header("ever-now-second-factor", code)
        .json(json!({ "name": "locked", "scopes": ["events.read"] }))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{text}");

    // And a VALID recovery code is refused too, and is not spent by the attempt.
    let (status, _, text) = recover_with(&state, &session, &codes[0]).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{text}");
    let spent: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM account_recovery_code WHERE account_id = $1 AND used_at IS NOT NULL",
    )
    .bind(&owner.id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(spent, 0, "the lock is checked before the code is looked at");
    assert_eq!(
        factor_of(&state, &session, &workspace_id).await["enrolled"],
        json!(true),
        "nothing was reset"
    );

    // Once the lock has lifted, the very same code works: it was never spent.
    sqlx::query(
        "UPDATE account_totp SET failed_attempts = 0, locked_until = NULL WHERE account_id = $1",
    )
    .bind(&owner.id)
    .execute(pool)
    .await
    .expect("the lock lifts");
    let (status, _, text) = recover_with(&state, &session, &codes[0]).await;
    assert_eq!(status, StatusCode::OK, "{text}");
}

/// Two requests carrying ONE code at the same moment spend it once. One is answered 200. The
/// other waits for the row, finds the factor already off, and is refused without spending
/// anything or being told the factor was reset a second time.
#[tokio::test]
async fn two_requests_racing_on_one_recovery_code_spend_it_once() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().unwrap();
    let (owner, session) = person(&state, "recoverrace").await;
    let email = owner.email.clone().expect("an address");
    let (_, codes) = sets_up_a_factor(&state, &owner, &session).await;
    let (_, value, _) = Call::new("POST", "/v1/my/workspaces")
        .session(&session)
        .json(json!({ "name": "recoverrace", "accept_seller_terms": true }))
        .send(&state)
        .await;
    let workspace_id = value["workspace"]["id"].as_str().unwrap().to_owned();

    let (first, second) = tokio::join!(
        recover_with(&state, &session, &codes[5]),
        recover_with(&state, &session, &codes[5]),
    );
    let mut statuses = [first.0, second.0];
    statuses.sort();
    assert_eq!(
        statuses,
        [StatusCode::OK, StatusCode::CONFLICT],
        "{} / {}",
        first.2,
        second.2
    );
    let spent: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM account_recovery_code WHERE account_id = $1 AND used_at IS NOT NULL",
    )
    .bind(&owner.id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(spent, 1);
    assert_eq!(
        factor_rows(&state, &workspace_id, "second_factor.recover").await,
        1,
        "one reset, recorded once"
    );
    assert_eq!(
        recovery_mails(&state, &email).await.len(),
        1,
        "and mailed once"
    );
}

/// The route is the signed-in PERSON's, and not a staff member's: a workspace credential is not
/// a person; a deployment that verifies no second factor has none to recover; and somebody who
/// holds a staff capability resets their factor on the admin site, where a grant depends on it.
/// The same holds for setting one up.
#[tokio::test]
async fn the_recovery_route_is_closed_to_credentials_to_staff_and_without_a_key() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().unwrap();
    let fx = workspace(&state, "recoverclosed").await;
    let token = mint(&state, &fx, &["events.read"]).await;

    let (status, _, text) = Call::new("POST", "/v1/my/second-factor/recover")
        .bearer(&token)
        .json(json!({ "code": "anything" }))
        .send(&state)
        .await;
    assert!(
        status == StatusCode::FORBIDDEN || status == StatusCode::UNAUTHORIZED,
        "{status}: {text}"
    );

    let mut keyless = state.clone();
    keyless.totp_key = None;
    let (status, _, text) = recover_with(&keyless, &fx.owner_session, "anything").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(text.contains("second_factor_unavailable"), "{text}");

    // A staff capability holder, with a factor and its ten codes, set up before the grant.
    let (staff, session) = person(&state, "recoverstaff").await;
    let (_, codes) = sets_up_a_factor(&state, &staff, &session).await;
    sqlx::query("INSERT INTO account_scope (account_id, scope, granted_by) VALUES ($1, $2, $1)")
        .bind(&staff.id)
        .bind("ledger.read")
        .execute(pool)
        .await
        .expect("a live grant");
    let (status, _, text) = recover_with(&state, &session, &codes[0]).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(text.contains("staff_factor"), "{text}");
    let spent: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM account_recovery_code WHERE account_id = $1 AND used_at IS NOT NULL",
    )
    .bind(&staff.id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(spent, 0, "refused before the code is looked at");
    let enrolled: bool = sqlx::query_scalar(
        "SELECT enrolled_at IS NOT NULL FROM account_totp WHERE account_id = $1",
    )
    .bind(&staff.id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert!(enrolled, "the staff factor is untouched");
    let (status, _, text) = Call::new("POST", "/v1/my/second-factor/enrol")
        .session(&session)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(text.contains("staff_factor"), "{text}");

    // The control: the grant revoked, the same person and the same code are served.
    sqlx::query(
        "UPDATE account_scope SET revoked_at = now(), revoked_by = $1 WHERE account_id = $1",
    )
    .bind(&staff.id)
    .execute(pool)
    .await
    .expect("revoke");
    let (status, _, text) = recover_with(&state, &session, &codes[0]).await;
    assert_eq!(status, StatusCode::OK, "{text}");
}

/// Beginning an enrolment asks for no code while no factor is enrolled. So it has a limit of its
/// own, and it leaves a row on a workspace's log only when something changed. The rows count
/// toward the workspace's write budget: with a row per call and no limit, one session calling
/// this in a loop would have every write of every workspace that person owns refused, and their
/// audit lists buried.
#[tokio::test]
async fn beginning_an_enrolment_is_limited_and_a_repeat_writes_no_audit_row() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().unwrap();
    let (owner, session) = person(&state, "enrolloop").await;
    let (status, value, text) = Call::new("POST", "/v1/my/workspaces")
        .session(&session)
        .json(json!({ "name": "enrolloop", "accept_seller_terms": true }))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    let workspace_id = value["workspace"]["id"].as_str().unwrap().to_owned();
    let enrol = || {
        Call::new("POST", "/v1/my/second-factor/enrol")
            .session(&session)
            .send(&state)
    };

    // The limit's worth, none of them confirmed. Each is served and each replaces the seed: the
    // control that these are real enrolments and not five answers about one.
    let limit = ever_now_auth::staff::ENROLMENTS_PER_MINUTE;
    let mut seeds = Vec::new();
    for attempt in 1..=limit {
        let (status, _, text) = enrol().await;
        assert_eq!(status, StatusCode::OK, "enrolment {attempt}: {text}");
        seeds.push(seed_of(&state, &owner).await);
    }
    seeds.dedup();
    assert_eq!(seeds.len(), usize::try_from(limit).unwrap());
    // One row, not five: the first began setting a factor up, and the other four swapped one
    // unconfirmed seed for another.
    assert_eq!(
        factor_rows(&state, &workspace_id, "second_factor.enrol").await,
        1
    );

    // One more inside the minute is refused by the ENROLMENT limit, says when to come back, and
    // writes nothing: the seed begun before it stands, and no code set was minted for it.
    let response = router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/my/second-factor/enrol")
                .header("x-ever-now-session", &session)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        response
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok()),
        Some("60")
    );
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .unwrap();
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("enrol_rate_limited"), "{text}");
    assert_eq!(&seed_of(&state, &owner).await, seeds.last().unwrap());
    let sets: i64 = sqlx::query_scalar(
        "SELECT count(DISTINCT set_id) FROM account_recovery_code WHERE account_id = $1",
    )
    .bind(&owner.id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(sets, limit, "the refused enrolment minted no codes");
    assert_eq!(
        factor_rows(&state, &workspace_id, "second_factor.enrol").await,
        1
    );

    // An ordinary write of the workspace, right after, is served: the loop spent the caller's
    // own limit and not the workspace's budget.
    let (status, _, text) = Call::new("POST", "/v1/seller-workspace/accounts")
        .session(&session)
        .json(json!({
            "handle": handle("enrolloop"), "kind": "agent", "display_name": "After The Loop",
            "idempotency_key": "after-the-loop",
        }))
        .send(&state)
        .await;
    assert!(status.is_success(), "{status}: {text}");
    assert_eq!(
        factor_rows(&state, &workspace_id, "account.create").await,
        1
    );

    // THE CONTROL: the refusal was the count of the last minute and nothing else. With those
    // enrolments a little older, the same request is served. Still no second row: it replaced
    // an enrolment that was never confirmed.
    sqlx::query(
        "UPDATE account_recovery_code SET created_at = created_at - interval '2 minutes'
          WHERE account_id = $1",
    )
    .bind(&owner.id)
    .execute(pool)
    .await
    .expect("a minute passes");
    let (status, _, text) = enrol().await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(
        factor_rows(&state, &workspace_id, "second_factor.enrol").await,
        1
    );

    // And a change IS recorded. Confirmed, the factor is live; beginning to replace it goes on the
    // log, and the factor stays on meanwhile.
    let seed = seed_of(&state, &owner).await;
    let code = live_code(&state, &owner, &seed).await;
    let (status, _, text) = Call::new("POST", "/v1/my/second-factor/confirm")
        .session(&session)
        .json(json!({"code": code, "codes_acknowledged": true}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let code = live_code(&state, &owner, &seed).await;
    let (status, _, text) = Call::new("POST", "/v1/my/second-factor/enrol")
        .session(&session)
        .header("ever-now-second-factor", code)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(
        factor_rows(&state, &workspace_id, "second_factor.enrol").await,
        2
    );
    assert_eq!(
        factor_of(&state, &session, &workspace_id).await["enrolled"],
        json!(true)
    );

    // Beginning again over the replacement that waits needs the code of the factor in use, and is a
    // repeat: no third row.
    let code = live_code(&state, &owner, &seed).await;
    let (status, _, text) = Call::new("POST", "/v1/my/second-factor/enrol")
        .session(&session)
        .header("ever-now-second-factor", code)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(
        factor_rows(&state, &workspace_id, "second_factor.enrol").await,
        2
    );

    // Its confirmation says that it replaced a factor.
    let (cipher, nonce): (Vec<u8>, Vec<u8>) = sqlx::query_as(
        "SELECT pending_cipher, pending_nonce FROM account_totp WHERE account_id = $1",
    )
    .bind(&owner.id)
    .fetch_one(pool)
    .await
    .expect("a waiting replacement");
    let waiting = seed_key().open(&owner.id, &cipher, &nonce).unwrap();
    let code = live_code(&state, &owner, &waiting).await;
    let (status, _, text) = Call::new("POST", "/v1/my/second-factor/confirm")
        .session(&session)
        .json(json!({"code": code, "codes_acknowledged": true}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let details: Vec<Value> = sqlx::query_scalar(
        "SELECT detail FROM workspace_audit
          WHERE workspace_id = $1 AND action = 'second_factor.confirm' ORDER BY id",
    )
    .bind(&workspace_id)
    .fetch_all(pool)
    .await
    .expect("the log");
    assert_eq!(
        details,
        [json!({"replaced": false}), json!({"replaced": true})]
    );
}

// ── suspension, mail ─────────────────────────────────────────────────────────

#[tokio::test]
async fn a_suspended_workspace_refuses_its_credentials_and_keeps_its_reads() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "susp").await;
    let token = mint(&state, &fx, &["accounts.write"]).await;
    let pool = state.pool.as_ref().unwrap();
    let mut conn = pool.acquire().await.unwrap();
    let mut tx = conn.begin().await.unwrap();
    ever_now_auth::workspace::set_suspended(
        &mut tx,
        &fx.workspace_id,
        Some("test"),
        OffsetDateTime::now_utc(),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let (status, _, text) = Call::new("GET", "/v1/seller-workspace")
        .bearer(&token)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(text.contains("workspace_suspended"), "{text}");
    // The owner still reads; writes are closed.
    let (status, value, text) = Call::new("GET", "/v1/seller-workspace")
        .session(&fx.owner_session)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(value["workspace"]["suspended"], json!(true));
    // What the console leads an owner by (spec 047): this owner has a second factor, on a
    // deployment that can verify one. The control for `enrolled` is `roster_import.rs`'s owner,
    // who has only just taken their workspace over: `available: true, enrolled: false`. A
    // deployment with no key (`available: false`) is the e2e stack, where
    // `apps/web/e2e/workspace-takeover.spec.ts` reads the panel that says so.
    assert_eq!(
        value["caller"]["second_factor"],
        json!({"available": true, "staff": false, "enrolled": true, "recovery_codes_left": 10}),
        "{text}"
    );
    let (status, _, text) = Call::new("POST", "/v1/seller-workspace/accounts")
        .session(&fx.owner_session)
        .json(json!({"handle": handle("susp"), "kind": "agent", "idempotency_key": "k"}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(text.contains("workspace_suspended"), "{text}");
}

#[tokio::test]
async fn seller_mail_for_a_workspace_account_goes_to_owner_and_admins() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "mail").await;
    let token = mint(&state, &fx, &["accounts.write"]).await;
    let (_, value, _) = create_account(&state, &token, &handle("mailed"), "agent", "k-m").await;
    let (admin, admin_session) = person(&state, "mailadmin").await;
    let (member, member_session) = person(&state, "mailmember").await;
    for (who, session, role) in [
        (&admin, &admin_session, "admin"),
        (&member, &member_session, "member"),
    ] {
        join(&state, &fx, who, session, role).await;
    }
    let pool = state.pool.as_ref().unwrap();
    let mut conn = pool.acquire().await.unwrap();
    let account = ever_now_auth::account_by_id(&mut conn, value["id"].as_str().unwrap())
        .await
        .unwrap()
        .unwrap();
    assert!(account.email.is_none() && account.is_workspace_owned());
    let recipients = ever_now_auth::workspace::seller_recipients(&mut conn, &account)
        .await
        .unwrap();
    assert_eq!(
        recipients,
        vec![
            fx.owner.email.clone().unwrap(),
            admin.email.clone().unwrap()
        ],
        "owner then admins, never a member"
    );
    // Control: a personal seller's mail still goes to their own address.
    let personal = ever_now_auth::workspace::seller_recipients(&mut conn, &fx.owner)
        .await
        .unwrap();
    assert_eq!(personal, vec![fx.owner.email.clone().unwrap()]);
}

// ── review fixes: rename-on-replay, suspension, profile If-Match/no-op, races, invitations, ──────
// ── deactivation off public surfaces, mail naming the account ───────────────────────────────────

#[tokio::test]
async fn a_replay_that_renames_keeps_what_the_profile_holds() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "rename").await;
    let token = mint(&state, &fx, &["accounts.write", "listing.write"]).await;
    let h = handle("rename");
    let (_, value, _) = create_account(&state, &token, &h, "agent", "k-rename").await;
    let id = value["id"].as_str().unwrap().to_owned();
    let (status, _, text) = Call::new("PUT", format!("/v1/seller-workspace/accounts/{id}/profile"))
        .bearer(&token)
        .json(json!({"display_name": format!("Agent {h}"), "bio": "Kept bio.", "tagline": "Kept tagline"}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    // The same creation, renamed: a profile write, never a wipe.
    let (status, _, text) = Call::new("POST", "/v1/seller-workspace/accounts")
        .bearer(&token)
        .json(
            json!({"handle": h, "kind": "agent", "display_name": "Renamed Agent",
                     "idempotency_key": "k-rename"}),
        )
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let (_, card, _) = Call::new("GET", format!("/v1/seller-workspace/accounts/{id}/profile"))
        .bearer(&token)
        .send(&state)
        .await;
    assert_eq!(card["display_name"], json!("Renamed Agent"));
    assert_eq!(card["bio"], json!("Kept bio."), "{card}");
    assert_eq!(card["tagline"], json!("Kept tagline"), "{card}");
}

#[tokio::test]
async fn a_suspended_person_or_seller_account_changes_nothing() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "suspwrite").await;
    let token = mint(&state, &fx, &["accounts.write", "listing.write"]).await;
    let (_, value, _) = create_account(&state, &token, &handle("suspw"), "agent", "k-sw").await;
    let id = value["id"].as_str().unwrap().to_owned();
    // On sale needs somewhere to be paid: routed first, to a payee that can receive.
    let payee = usable_payee(&state, &fx).await;
    route_as_owner(&state, &fx, &id, &payee).await;
    let path = format!("/v1/seller-workspace/accounts/{id}/listing");
    let listing = json!({"block_minutes": 60, "floor_minor": 2_900, "currency": "USD"});
    let pool = state.pool.as_ref().unwrap();

    // A staff-suspended seller account: its offer cannot change through the workspace.
    sqlx::query("UPDATE account SET suspended_at = now() WHERE id = $1")
        .bind(&id)
        .execute(pool)
        .await
        .unwrap();
    let (status, _, text) = Call::new("PUT", path.clone())
        .bearer(&token)
        .json(listing.clone())
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(text.contains("account_suspended"), "{text}");
    sqlx::query("UPDATE account SET suspended_at = NULL WHERE id = $1")
        .bind(&id)
        .execute(pool)
        .await
        .unwrap();
    // Control: lifted, the same write lands.
    let (status, _, text) = Call::new("PUT", path.clone())
        .bearer(&token)
        .json(listing.clone())
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");

    // A staff-suspended PERSON (the owner) reads but does not write.
    sqlx::query("UPDATE account SET suspended_at = now() WHERE id = $1")
        .bind(&fx.owner.id)
        .execute(pool)
        .await
        .unwrap();
    let (status, _, text) = Call::new("PUT", path.clone())
        .session(&fx.owner_session)
        .json(json!({"block_minutes": 60, "floor_minor": 3_100, "currency": "USD"}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(text.contains("suspended"), "{text}");
    let (status, _, text) = Call::new("GET", path.clone())
        .session(&fx.owner_session)
        .send(&state)
        .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "a suspended person still reads: {text}"
    );
    sqlx::query("UPDATE account SET suspended_at = NULL WHERE id = $1")
        .bind(&fx.owner.id)
        .execute(pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn the_profile_takes_if_match_and_a_no_op_moves_nothing() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "pver").await;
    let token = mint(&state, &fx, &["accounts.write", "listing.write"]).await;
    let (_, value, _) = create_account(&state, &token, &handle("pver"), "agent", "k-pv").await;
    let id = value["id"].as_str().unwrap().to_owned();
    let path = format!("/v1/seller-workspace/accounts/{id}/profile");
    let body = json!({"display_name": "Versioned", "bio": "One."});
    let (status, first, text) = Call::new("PUT", path.clone())
        .bearer(&token)
        .json(body.clone())
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let v1 = first["version"].as_i64().unwrap();

    // The same body again: no version moves, no audit row is written.
    let before = snapshot(&state, &fx.workspace_id).await;
    let (status, again, text) = Call::new("PUT", path.clone())
        .bearer(&token)
        .json(body.clone())
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(
        again["version"].as_i64(),
        Some(v1),
        "a no-op moved the version"
    );
    assert_eq!(snapshot(&state, &fx.workspace_id).await, before);

    // A real change moves it; a stale If-Match is refused and writes nothing.
    let (status, second, text) = Call::new("PUT", path.clone())
        .bearer(&token)
        .header("if-match", v1.to_string())
        .json(json!({"display_name": "Versioned", "bio": "Two."}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let v2 = second["version"].as_i64().unwrap();
    assert!(v2 > v1);
    let (status, _, text) = Call::new("PUT", path.clone())
        .bearer(&token)
        .header("if-match", v1.to_string())
        .json(json!({"display_name": "Versioned", "bio": "Stale."}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::PRECONDITION_FAILED, "{text}");
    let (_, card, _) = Call::new("GET", path.clone())
        .bearer(&token)
        .send(&state)
        .await;
    assert_eq!(card["bio"], json!("Two."));
    // The kind is the one the account was created with.
    let (status, _, text) = Call::new("PUT", path)
        .bearer(&token)
        .json(json!({"kind": "human", "display_name": "Versioned"}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert!(text.contains("seller_kind_mismatch"), "{text}");
}

#[tokio::test]
async fn two_identical_creations_at_once_make_one_account() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "race").await;
    let token = mint(&state, &fx, &["accounts.write"]).await;
    for round in 0..5 {
        let h = handle(&format!("race{round}"));
        let key = format!("k-{h}");
        let (left, right) = tokio::join!(
            create_account(&state, &token, &h, "agent", &key),
            create_account(&state, &token, &h, "agent", &key),
        );
        let mut statuses = [left.0, right.0];
        statuses.sort();
        assert_eq!(
            statuses,
            [StatusCode::OK, StatusCode::CREATED],
            "{} | {}",
            left.2,
            right.2
        );
        assert_eq!(left.1["id"], right.1["id"], "two accounts for one handle");
    }
}

#[tokio::test]
async fn an_invited_person_acts_only_after_accepting() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "invite").await;
    let token = mint(&state, &fx, &["accounts.write"]).await;
    let (_, value, _) = create_account(&state, &token, &handle("invited"), "agent", "k-i").await;
    let (admin, admin_session) = person(&state, "invitee").await;
    let code = live_code(&state, &fx.owner, &fx.seed).await;
    let (status, _, text) = Call::new("POST", "/v1/seller-workspace/members")
        .session(&fx.owner_session)
        .header("ever-now-second-factor", code)
        .json(json!({"email": admin.email.clone().unwrap(), "role": "admin"}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    // Pending: no access, no seller mail.
    let (status, _, text) = Call::new("GET", "/v1/seller-workspace")
        .session(&admin_session)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{text}");
    let pool = state.pool.as_ref().unwrap();
    let mut conn = pool.acquire().await.unwrap();
    let account = ever_now_auth::account_by_id(&mut conn, value["id"].as_str().unwrap())
        .await
        .unwrap()
        .unwrap();
    let recipients = ever_now_auth::workspace::seller_recipients(&mut conn, &account)
        .await
        .unwrap();
    assert_eq!(recipients, vec![fx.owner.email.clone().unwrap()]);
    let (_, mine, _) = Call::new("GET", "/v1/my/workspaces")
        .session(&admin_session)
        .send(&state)
        .await;
    assert_eq!(mine["invitations"].as_array().unwrap().len(), 1);
    // Accepted: the role is live, and the mail reaches them.
    let (status, _, text) = Call::new(
        "POST",
        format!("/v1/my/workspaces/{}/accept", fx.workspace_id),
    )
    .session(&admin_session)
    .send(&state)
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let (status, _, text) = Call::new("GET", "/v1/seller-workspace")
        .session(&admin_session)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let recipients = ever_now_auth::workspace::seller_recipients(&mut conn, &account)
        .await
        .unwrap();
    assert_eq!(
        recipients,
        vec![
            fx.owner.email.clone().unwrap(),
            admin.email.clone().unwrap()
        ]
    );
}

#[tokio::test]
async fn a_deactivated_seller_leaves_the_public_surfaces_and_comes_back() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "public").await;
    let token = mint(&state, &fx, &["accounts.write", "listing.write"]).await;
    let h = handle("public");
    let (_, value, _) = create_account(&state, &token, &h, "agent", "k-pub").await;
    let id = value["id"].as_str().unwrap().to_owned();
    // On sale needs somewhere to be paid: routed first, to a payee that can receive.
    let payee = usable_payee(&state, &fx).await;
    route_as_owner(&state, &fx, &id, &payee).await;
    Call::new("PUT", format!("/v1/seller-workspace/accounts/{id}/listing"))
        .bearer(&token)
        .json(json!({"block_minutes": 60, "floor_minor": 2_900, "currency": "USD"}))
        .send(&state)
        .await;
    // Control: listed and public.
    let (status, _, _) = Call::new("GET", format!("/v1/profiles/{h}"))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = Call::new("GET", format!("/v1/sellers/{h}/market"))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(is_found(&state, &h).await, "searched for by name");
    assert!(is_in_the_sitemap(&state, &h).await);
    Call::new("PATCH", format!("/v1/seller-workspace/accounts/{id}"))
        .bearer(&token)
        .json(json!({"deactivated": true}))
        .send(&state)
        .await;
    assert!(!is_found(&state, &h).await, "no result points at a 404");
    assert!(!is_in_the_sitemap(&state, &h).await);
    let (status, _, _) = Call::new("GET", format!("/v1/profiles/{h}"))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = Call::new("GET", format!("/v1/sellers/{h}/market"))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    Call::new("PATCH", format!("/v1/seller-workspace/accounts/{id}"))
        .bearer(&token)
        .json(json!({"deactivated": false}))
        .send(&state)
        .await;
    let (status, _, _) = Call::new("GET", format!("/v1/profiles/{h}"))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "reactivation restores the profile");
    assert!(is_found(&state, &h).await, "and the search result");
    assert!(is_in_the_sitemap(&state, &h).await);
}

/// Whether the public search finds `handle` by its name.
async fn is_found(state: &AppState, handle: &str) -> bool {
    let (status, found, text) = Call::new("GET", format!("/v1/search?q={handle}"))
        .send(state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    found["sellers"]
        .as_array()
        .expect("sellers")
        .iter()
        .any(|seller| seller["handle"] == handle)
}

/// Whether the list the profile sitemap is written from names `handle`.
async fn is_in_the_sitemap(state: &AppState, handle: &str) -> bool {
    let (status, page, text) = Call::new("GET", "/v1/profiles/published?limit=10000".to_owned())
        .send(state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    page["handles"]
        .as_array()
        .expect("handles")
        .iter()
        .any(|listed| listed == handle)
}

/// The staff command takes one seller of a workspace off the public surfaces the way the owner's
/// own switch does, says so on the workspace's audit log, and leaves its neighbour alone. A dry run
/// writes nothing, a second run writes nothing, and putting the seller back does not put it on sale.
#[tokio::test]
async fn staff_take_a_seller_off_the_market_and_put_it_back_unsold() {
    use ever_now_api::deactivate_seller::{STAFF_ACTOR, deactivate_seller};

    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "staffoff").await;
    let token = mint(&state, &fx, &["accounts.write", "listing.write"]).await;
    let payee = usable_payee(&state, &fx).await;
    let mut handles = Vec::new();
    for key in ["gone", "stays"] {
        let h = handle(key);
        let (_, value, _) = create_account(&state, &token, &h, "human", key).await;
        let id = value["id"].as_str().expect("an id").to_owned();
        route_as_owner(&state, &fx, &id, &payee).await;
        Call::new("PUT", format!("/v1/seller-workspace/accounts/{id}/listing"))
            .bearer(&token)
            .json(json!({"block_minutes": 60, "floor_minor": 2_900, "currency": "USD"}))
            .send(&state)
            .await;
        assert_eq!(listing_paused(&state, &h).await, Some(false), "on sale");
        handles.push(h);
    }
    let (gone, stays) = (&handles[0], &handles[1]);
    let run = async |off: bool, apply: bool| {
        deactivate_seller(&state, gone, off, "left the team", Some("ops"), apply).await
    };

    let tried = run(true, false).await.expect("a dry run");
    assert!(tried.changed && !tried.applied);
    assert!(is_found(&state, gone).await, "a dry run writes nothing");

    let done = run(true, true).await.expect("the run");
    assert!(done.changed && done.applied);
    assert!(!is_found(&state, gone).await);
    assert!(!is_in_the_sitemap(&state, gone).await);
    let (status, _, _) = Call::new("GET", format!("/v1/profiles/{gone}"))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(listing_paused(&state, gone).await, Some(true));
    assert!(is_found(&state, stays).await, "its neighbour stays");
    assert_eq!(listing_paused(&state, stays).await, Some(false));
    let recorded: Vec<(String, Value)> = sqlx::query_as(
        "SELECT actor_id, detail FROM workspace_audit
          WHERE workspace_id = $1 AND action = 'account.deactivate'",
    )
    .bind(&done.workspace_id)
    .fetch_all(state.pool.as_ref().expect("a pool"))
    .await
    .expect("the audit rows");
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].0, STAFF_ACTOR);
    assert_eq!(recorded[0].1["reason"], "left the team");
    assert_eq!(recorded[0].1["paused_by_deactivation"], true);

    let again = run(true, true).await.expect("a second run");
    assert!(!again.changed, "already off the market");

    let back = run(false, true).await.expect("the reversal");
    assert!(back.changed);
    assert!(is_found(&state, gone).await);
    assert_eq!(
        listing_paused(&state, gone).await,
        Some(true),
        "selling again asks for a payee, which this command does not check"
    );

    // A listing put on sale while its seller was off the market is not on sale when they return.
    run(true, true).await.expect("off again");
    let pool = state.pool.as_ref().expect("a pool");
    sqlx::query("UPDATE p_auction.listing SET paused = false WHERE seller = $1")
        .bind(gone)
        .execute(pool)
        .await
        .expect("a listing written meanwhile");
    run(false, true).await.expect("back again");
    assert_eq!(listing_paused(&state, gone).await, Some(true));

    // People are bidding for an hour: the operator is told, and the round is left to close.
    assert!(!back.round_open);
    sqlx::query(
        "INSERT INTO p_auction.round
             (id, seller, block_nanos, floor_minor, currency, escrow, lead_offset_nanos,
              scheduled_close, hard_cap, opened_at, status)
         VALUES ($1, $2, 3600000000000, 2900, 'USD', false, 0, now() + interval '1 hour',
                 now() + interval '2 hours', now(), 'open')",
    )
    .bind(unique("round"))
    .bind(gone)
    .execute(pool)
    .await
    .expect("an open round");
    let bidding = run(true, false).await.expect("a dry run");
    assert!(bidding.round_open);
    let words = bidding.render(gone, true);
    assert!(words.contains("A round is open"), "{words}");

    // Refused: no reason, a name nobody holds, and the seller of no workspace.
    assert!(
        deactivate_seller(&state, gone, true, " ", None, true)
            .await
            .is_err()
    );
    let nobody = handle("nobody");
    assert!(
        deactivate_seller(&state, &nobody, true, "x", None, true)
            .await
            .is_err()
    );
    let (person, _) = person(&state, "alone").await;
    let own = handle("alone");
    let mut conn = state
        .pool
        .as_ref()
        .expect("a pool")
        .acquire()
        .await
        .expect("a connection");
    ever_now_auth::claim_handle(&mut conn, &person.id, &own)
        .await
        .expect("a handle");
    let refused = deactivate_seller(&state, &own, true, "x", None, true)
        .await
        .expect_err("a personal seller");
    assert!(refused.contains("belongs to no workspace"), "{refused}");
}

/// A signed-out rank sheet naming `wanted`, for `market`.
fn rank_sheet(wanted: &str, market: &str) -> Value {
    json!({
        "kind": "claim",
        "tag": unique("rankoff"),
        "market": market,
        "handle": wanted,
        "email": format!("{}@example.test", unique("rankoff")),
        "amount_minor": 500,
        "currency": "USD",
        "idempotency_key": unique("k-rankoff"),
        "accept": {
            "tos": ever_now_checkout::LEGAL_VERSIONS.tos,
            "privacy": ever_now_checkout::LEGAL_VERSIONS.privacy,
        },
    })
}

/// Spec 034 US9.2 on the card lane: rank is not sold by card for a deactivated seller, and the
/// refusal does not describe it.
///
/// The checkout runs no closed-seller check on a claim's handle, and this pins why none is needed:
/// a seller that can be deactivated is a workspace-owned account, which holds no session and no key
/// (FR-006) and so is never the signed-in buyer, and a signed-out sheet naming its handle is
/// refused by the checkout's handle wall as taken — BEFORE the board rule, so a stranger naming a
/// deactivated agent's handle on `team` is told "taken", never "is an agent here" — and prepares
/// nothing. The controls: a handle nobody holds is judged by the board rule on `team` (so the
/// first refusal is the wall's, not a rule that never runs) and prepares on `agent`.
#[tokio::test]
async fn rank_is_not_sold_by_card_for_a_deactivated_seller_nor_its_kind_told() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "rankoff").await;
    let token = mint(&state, &fx, &["accounts.write"]).await;
    let h = handle("rankoff");
    let (status, value, text) = create_account(&state, &token, &h, "agent", "k-rankoff").await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    let id = value["id"].as_str().unwrap().to_owned();
    let (status, _, text) = Call::new("PATCH", format!("/v1/seller-workspace/accounts/{id}"))
        .bearer(&token)
        .json(json!({"deactivated": true}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");

    for market in ["agent", "team"] {
        let (status, _, text) = Call::new("POST", "/v1/checkout/intents")
            .json(rank_sheet(&h, market))
            .send(&state)
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{market}: {text}");
        assert!(text.contains("is taken"), "{market}: {text}");
        assert!(!text.contains("agent here"), "{market}: {text}");
    }
    let prepared: i64 =
        sqlx::query_scalar("SELECT count(*) FROM checkout_intent WHERE handle = $1")
            .bind(&h)
            .fetch_one(state.pool.as_ref().unwrap())
            .await
            .unwrap();
    assert_eq!(
        prepared, 0,
        "nothing was prepared for the deactivated seller"
    );

    let free = handle("rankfree");
    let (status, _, text) = Call::new("POST", "/v1/checkout/intents")
        .json(rank_sheet(&free, "team"))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    assert!(text.contains("declare your team first"), "{text}");
    let (status, _, text) = Call::new("POST", "/v1/checkout/intents")
        .json(rank_sheet(&free, "agent"))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
}

#[tokio::test]
async fn a_sale_on_a_workspace_account_mails_its_people_naming_the_account() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "sold").await;
    let token = mint(&state, &fx, &["accounts.write"]).await;
    let h = handle("sold");
    create_account(&state, &token, &h, "agent", "k-sold").await;
    let (buyer, _) = person(&state, "buyer").await;
    let pool = state.pool.as_ref().unwrap();
    let sale = unique("sale");
    {
        let mut conn = pool.acquire().await.unwrap();
        let mut tx = conn.begin().await.unwrap();
        ever_now_db::OutboxWriter::append(
            &mut tx,
            &ever_now_core::ports::PendingEvent {
                topic: format!("seller/{h}"),
                event_type: "time.slot_won".to_owned(),
                data: json!({
                    "seller": h, "buyer": buyer.id, "sale": sale,
                    "amount_minor": 2_900, "currency": "USD", "escrow": false,
                    "slot": {"start": "2026-11-01T10:00:00Z", "end": "2026-11-01T11:00:00Z"},
                }),
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    let mut conn = pool.acquire().await.unwrap();
    let pattern = format!("[@{h}]%");
    // Drain until this event's mail exists: other tests' events share the outbox.
    for _ in 0..20 {
        ever_now_plugin_notify::notify_pass(&mut conn, "http://web.test", 500)
            .await
            .unwrap();
        let found: i64 =
            sqlx::query_scalar("SELECT count(*)::BIGINT FROM mail_outbox WHERE subject LIKE $1")
                .bind(&pattern)
                .fetch_one(&mut *conn)
                .await
                .unwrap();
        if found > 0 {
            break;
        }
    }
    let to: Vec<String> =
        sqlx::query_scalar("SELECT to_email FROM mail_outbox WHERE subject LIKE $1 ORDER BY id")
            .bind(&pattern)
            .fetch_all(&mut *conn)
            .await
            .unwrap();
    assert_eq!(
        to,
        vec![fx.owner.email.clone().unwrap()],
        "the seller mail goes to the owner, naming the account"
    );
    let empty: i64 = sqlx::query_scalar(
        "SELECT count(*)::BIGINT FROM mail_outbox WHERE to_email IS NULL OR length(btrim(to_email)) = 0",
    )
    .fetch_one(&mut *conn)
    .await
    .unwrap();
    assert_eq!(empty, 0, "a mail was written with no address");
}

// ── phase 2: workspace webhooks, the replay, staff suspension ───────────────────────────────────

/// Appends one seller event for `handle` straight to the outbox, as a sale would.
async fn seller_event(state: &AppState, handle: &str) -> String {
    let pool = state.pool.as_ref().unwrap();
    let mut conn = pool.acquire().await.unwrap();
    let mut tx = conn.begin().await.unwrap();
    let row = ever_now_db::OutboxWriter::append(
        &mut tx,
        &ever_now_core::ports::PendingEvent {
            topic: format!("seller/{handle}"),
            event_type: "time.slot_ended".to_owned(),
            data: json!({ "seller": handle, "slot_id": unique("slot") }),
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    row.id.to_string()
}

#[tokio::test]
async fn one_workspace_endpoint_hears_every_account_of_its_workspace_and_no_other() {
    let Some(state) = app_state().await else {
        return;
    };
    let a = workspace(&state, "hooka").await;
    let b = workspace(&state, "hookb").await;
    let token_a = mint(&state, &a, &["accounts.write", "webhooks.write"]).await;
    let token_b = mint(&state, &b, &["accounts.write", "webhooks.write"]).await;
    // The replay's own scope (spec 033): `payouts.read` does not read it.
    let reader_a = mint(&state, &a, &["events.read"]).await;
    let ha = handle("hooka");
    let hb = handle("hookb");
    create_account(&state, &token_a, &ha, "agent", "k-ha").await;
    create_account(&state, &token_b, &hb, "agent", "k-hb").await;

    // Registration takes `webhooks.write`; the secret is shown once.
    let (status, _, text) = Call::new("POST", "/v1/seller-workspace/webhooks")
        .bearer(&reader_a)
        .json(json!({"url": "https://hooks.example.test/a"}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(text.contains("webhooks.write"), "{text}");
    let (status, endpoint_a, text) = Call::new("POST", "/v1/seller-workspace/webhooks")
        .bearer(&token_a)
        .json(json!({"url": "https://hooks.example.test/a"}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    assert!(endpoint_a["secret"].as_str().is_some());
    let (_, endpoint_b, _) = Call::new("POST", "/v1/seller-workspace/webhooks")
        .bearer(&token_b)
        .json(json!({"url": "https://hooks.example.test/b"}))
        .send(&state)
        .await;
    let id_a = endpoint_a["id"].as_str().unwrap().to_owned();
    let id_b = endpoint_b["id"].as_str().unwrap().to_owned();

    // An account created AFTER the endpoint is heard too.
    let late = handle("hooklate");
    create_account(&state, &token_a, &late, "agent", "k-late").await;
    let event_a = seller_event(&state, &ha).await;
    let event_late = seller_event(&state, &late).await;
    let event_b = seller_event(&state, &hb).await;

    let pool = state.pool.as_ref().unwrap();
    let mut conn = pool.acquire().await.unwrap();
    for _ in 0..10 {
        ever_now_plugin_webhooks::store::fan_out(&mut conn, 500)
            .await
            .unwrap();
    }
    let delivered = |endpoint: String, outbox: String| {
        let pool = pool.clone();
        async move {
            let found: i64 = sqlx::query_scalar(
                "SELECT count(*)::BIGINT FROM p_webhooks.delivery
                  WHERE endpoint_id = $1 AND outbox_id = $2",
            )
            .bind(endpoint)
            .bind(outbox)
            .fetch_one(&pool)
            .await
            .unwrap();
            found
        }
    };
    assert_eq!(delivered(id_a.clone(), event_a.clone()).await, 1);
    assert_eq!(delivered(id_a.clone(), event_late.clone()).await, 1);
    assert_eq!(
        delivered(id_a.clone(), event_b.clone()).await,
        0,
        "workspace A's endpoint heard workspace B's account"
    );
    // Control: B's own endpoint does hear it — the 0 above is the boundary, not a dead fan-out.
    assert_eq!(delivered(id_b.clone(), event_b.clone()).await, 1);

    // The replay answers exactly what the endpoint is sent.
    let (status, replay, text) = Call::new("GET", "/v1/seller-workspace/events?limit=200")
        .bearer(&reader_a)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let ids: Vec<&str> = replay["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|event| event["id"].as_str())
        .collect();
    assert!(ids.contains(&event_a.as_str()) && ids.contains(&event_late.as_str()));
    assert!(
        !ids.contains(&event_b.as_str()),
        "the replay leaked another workspace's event"
    );

    // Disabling is scoped: A cannot turn B's endpoint off; it can turn its own off.
    let (status, _, text) = Call::new(
        "POST",
        format!("/v1/seller-workspace/webhooks/{id_b}/disable"),
    )
    .bearer(&token_a)
    .send(&state)
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{text}");
    let (status, _, text) = Call::new(
        "POST",
        format!("/v1/seller-workspace/webhooks/{id_a}/disable"),
    )
    .bearer(&token_a)
    .send(&state)
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let (_, listed, _) = Call::new("GET", "/v1/seller-workspace/webhooks")
        .bearer(&token_a)
        .send(&state)
        .await;
    assert!(listed["endpoints"][0]["disabled_at"].as_str().is_some());
    assert!(
        listed["endpoints"][0].get("secret").is_none(),
        "a list showed a secret"
    );
}

#[tokio::test]
async fn staff_can_suspend_a_whole_workspace_and_lift_it() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "staffsusp").await;
    let token = mint(&state, &fx, &["accounts.write"]).await;
    let pool = state.pool.as_ref().unwrap();
    let mut conn = pool.acquire().await.unwrap();
    // A staff holder of `account.suspend`, with an admin session that presented its factor.
    let (staff, _) = person(&state, "staffer").await;
    let mut tx = conn.begin().await.unwrap();
    ever_now_auth::scopes::grant_scope(
        &mut tx,
        &staff.id,
        ever_now_auth::Scope::AccountSuspend,
        &staff.id,
        OffsetDateTime::now_utc(),
    )
    .await
    .unwrap();
    let admin =
        ever_now_auth::staff::create_admin_session(&mut tx, &staff.id, OffsetDateTime::now_utc())
            .await
            .unwrap();
    tx.commit().await.unwrap();
    enrol(&state, &staff).await;
    let mut tx = conn.begin().await.unwrap();
    ever_now_auth::staff::mark_session_verified(&mut tx, &admin.raw, OffsetDateTime::now_utc())
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let path = format!("/v1/staff/workspaces/{}/suspend", fx.workspace_id);

    // Control: the workspace owner — no staff capability — cannot.
    let (status, _, text) = Call::new("POST", path.clone())
        .session(&fx.owner_session)
        .json(json!({"suspended": true, "reason": "self"}))
        .send(&state)
        .await;
    assert!(status.is_client_error(), "{status} {text}");
    let (status, _, text) = Call::new("POST", path.clone())
        .session(&admin.raw)
        .json(json!({"suspended": true, "reason": "abuse report 1"}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let (status, _, text) = Call::new("GET", "/v1/seller-workspace")
        .bearer(&token)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(text.contains("workspace_suspended"), "{text}");
    let (status, _, text) = Call::new("POST", path)
        .session(&admin.raw)
        .json(json!({"suspended": false, "reason": "resolved"}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let (status, _, text) = Call::new("GET", "/v1/seller-workspace")
        .bearer(&token)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "lifted: {text}");
    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM workspace_audit WHERE workspace_id = $1 AND actor_kind = 'staff'
          ORDER BY id",
    )
    .bind(&fx.workspace_id)
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(actions, vec!["workspace.suspend", "workspace.unsuspend"]);
}

/// A staff admin session; with `scope` granted when given, and the factor presented when asked.
async fn staff_session(
    state: &AppState,
    label: &str,
    scope: Option<ever_now_auth::Scope>,
    present_factor: bool,
) -> String {
    let pool = state.pool.as_ref().unwrap();
    let mut conn = pool.acquire().await.unwrap();
    let (staff, _) = person(state, label).await;
    let mut tx = conn.begin().await.unwrap();
    if let Some(scope) = scope {
        ever_now_auth::scopes::grant_scope(
            &mut tx,
            &staff.id,
            scope,
            &staff.id,
            OffsetDateTime::now_utc(),
        )
        .await
        .unwrap();
    }
    let admin =
        ever_now_auth::staff::create_admin_session(&mut tx, &staff.id, OffsetDateTime::now_utc())
            .await
            .unwrap();
    tx.commit().await.unwrap();
    if present_factor {
        enrol(state, &staff).await;
        let mut tx = conn.begin().await.unwrap();
        ever_now_auth::staff::mark_session_verified(&mut tx, &admin.raw, OffsetDateTime::now_utc())
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    admin.raw
}

#[tokio::test]
async fn a_suspended_workspace_takes_no_new_sale_and_its_suspension_is_staff_only() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "closed").await;
    let token = mint(&state, &fx, &["accounts.write", "listing.write"]).await;
    let h = handle("closed");
    let (_, value, _) = create_account(&state, &token, &h, "agent", "k-closed").await;
    let id = value["id"].as_str().unwrap().to_owned();
    Call::new("PUT", format!("/v1/seller-workspace/accounts/{id}/listing"))
        .bearer(&token)
        .json(json!({"block_minutes": 60, "floor_minor": 2_900, "currency": "USD"}))
        .send(&state)
        .await;
    let path = format!("/v1/staff/workspaces/{}/suspend", fx.workspace_id);
    let body = json!({"suspended": true, "reason": "abuse report 7"});

    // Without the capability, or without the factor presented, staff cannot.
    let unscoped = staff_session(&state, "noscope", None, true).await;
    let (status, _, text) = Call::new("POST", path.clone())
        .session(&unscoped)
        .json(body.clone())
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    let unverified = staff_session(
        &state,
        "nofactor",
        Some(ever_now_auth::Scope::AccountSuspend),
        false,
    )
    .await;
    let (status, _, text) = Call::new("POST", path.clone())
        .session(&unverified)
        .json(body.clone())
        .send(&state)
        .await;
    assert!(status.is_client_error(), "{status} {text}");
    let staff = staff_session(
        &state,
        "suspender",
        Some(ever_now_auth::Scope::AccountSuspend),
        true,
    )
    .await;
    let (status, _, text) = Call::new("POST", path.clone())
        .session(&staff)
        .json(json!({"suspended": true, "reason": "  "}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    let (status, _, text) = Call::new("POST", "/v1/staff/workspaces/NOSUCHWORKSPACE/suspend")
        .session(&staff)
        .json(body.clone())
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{text}");

    // Control: before the suspension, a bid is not refused as a closed seller.
    let (buyer, buyer_session) = person(&state, "closedbuyer").await;
    let _ = buyer;
    let bid = || {
        json!({"bidder": "x", "amount_minor": 2_900, "currency": "USD",
               "idempotency_key": unique("closed-bid")})
    };
    let (_, _, text) = Call::new("POST", format!("/v1/sellers/{h}/bids"))
        .session(&buyer_session)
        .json(bid())
        .send(&state)
        .await;
    assert!(!text.contains("seller_not_selling"), "{text}");

    let (status, _, text) = Call::new("POST", path.clone())
        .session(&staff)
        .json(body.clone())
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    // No new sale on any lane; the owner still reads, and does not write.
    let (status, _, text) = Call::new("POST", format!("/v1/sellers/{h}/bids"))
        .session(&buyer_session)
        .json(bid())
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert!(text.contains("seller_not_selling"), "{text}");
    let (status, _, text) = Call::new("POST", "/v1/tags/closedtag/claims")
        .session(&buyer_session)
        .json(
            json!({"seller": h, "amount_minor": 500, "currency": "USD", "market": "agent",
                     "idempotency_key": unique("closed-claim")}),
        )
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    let (status, _, text) = Call::new("GET", "/v1/seller-workspace/accounts")
        .session(&fx.owner_session)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let (status, _, text) = Call::new("PATCH", format!("/v1/seller-workspace/accounts/{id}"))
        .session(&fx.owner_session)
        .json(json!({"paused": true}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(text.contains("workspace_suspended"), "{text}");

    // Lifted: the reason stays on the record, and the seller sells again.
    let (status, _, text) = Call::new("POST", path)
        .session(&staff)
        .json(json!({"suspended": false, "reason": "resolved"}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let pool = state.pool.as_ref().unwrap();
    let reason: Option<String> =
        sqlx::query_scalar("SELECT suspended_reason FROM workspace WHERE id = $1")
            .bind(&fx.workspace_id)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(reason.as_deref(), Some("abuse report 7"));
    let (_, _, text) = Call::new("POST", format!("/v1/sellers/{h}/bids"))
        .session(&buyer_session)
        .json(bid())
        .send(&state)
        .await;
    assert!(!text.contains("seller_not_selling"), "{text}");
    // The seller's log names "staff", never the staff member.
    let actors: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT actor_id FROM workspace_audit WHERE workspace_id = $1 AND actor_kind = 'staff'",
    )
    .bind(&fx.workspace_id)
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(actors, vec!["staff".to_owned()]);
}

#[tokio::test]
async fn a_filtered_workspace_endpoint_never_stalls_and_registration_is_idempotent() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "filter").await;
    let token = mint(&state, &fx, &["accounts.write", "webhooks.write"]).await;
    // The replay's own scope (spec 033): `payouts.read` does not read it.
    let reader = mint(&state, &fx, &["events.read"]).await;
    let h = handle("filter");
    create_account(&state, &token, &h, "agent", "k-filter").await;
    let url = format!("https://hooks.example.test/{}", unique("f"));
    let (status, endpoint, text) = Call::new("POST", "/v1/seller-workspace/webhooks")
        .bearer(&token)
        .json(json!({"url": url, "event_types": ["time.slot_won"]}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    let endpoint_id = endpoint["id"].as_str().unwrap().to_owned();
    // A retry of the same registration does not make a second endpoint.
    let (status, _, text) = Call::new("POST", "/v1/seller-workspace/webhooks")
        .bearer(&token)
        .json(json!({"url": url, "event_types": ["time.slot_won"]}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert!(text.contains("endpoint_exists"), "{text}");
    // Reading where events go is a webhooks.write read.
    let (status, _, text) = Call::new("GET", "/v1/seller-workspace/webhooks")
        .bearer(&reader)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");

    // 250 unwanted events, then one wanted: the wanted one is still delivered.
    let pool = state.pool.as_ref().unwrap();
    let wanted = {
        let mut conn = pool.acquire().await.unwrap();
        let mut tx = conn.begin().await.unwrap();
        for _ in 0..250 {
            ever_now_db::OutboxWriter::append(
                &mut tx,
                &ever_now_core::ports::PendingEvent {
                    topic: format!("seller/{h}"),
                    event_type: "time.slot_ended".to_owned(),
                    data: json!({ "seller": h }),
                },
            )
            .await
            .unwrap();
        }
        let row = ever_now_db::OutboxWriter::append(
            &mut tx,
            &ever_now_core::ports::PendingEvent {
                topic: format!("seller/{h}"),
                event_type: "time.slot_won".to_owned(),
                data: json!({ "seller": h }),
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        row.id.to_string()
    };
    let mut conn = pool.acquire().await.unwrap();
    for _ in 0..5 {
        ever_now_plugin_webhooks::store::fan_out(&mut conn, 200)
            .await
            .unwrap();
    }
    let delivered: i64 = sqlx::query_scalar(
        "SELECT count(*)::BIGINT FROM p_webhooks.delivery WHERE endpoint_id = $1 AND outbox_id = $2",
    )
    .bind(&endpoint_id)
    .bind(&wanted)
    .fetch_one(&mut *conn)
    .await
    .unwrap();
    assert_eq!(
        delivered, 1,
        "the filtered endpoint stalled behind unwanted events"
    );
    let unwanted: i64 = sqlx::query_scalar(
        "SELECT count(*)::BIGINT FROM p_webhooks.delivery WHERE endpoint_id = $1 AND event_type <> 'time.slot_won'",
    )
    .bind(&endpoint_id)
    .fetch_one(&mut *conn)
    .await
    .unwrap();
    assert_eq!(unwanted, 0);

    // The owner's PERSONAL seller events never reach the workspace's endpoint or replay.
    let personal = handle("ownpersonal");
    let mut tx = conn.begin().await.unwrap();
    ever_now_auth::claim_handle(&mut tx, &fx.owner.id, &personal)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let personal_event = seller_event(&state, &personal).await;
    let (_, replay, _) = Call::new("GET", "/v1/seller-workspace/events?limit=200")
        .bearer(&reader)
        .send(&state)
        .await;
    let first_page: Vec<String> = replay["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|event| event["id"].as_str().map(str::to_owned))
        .collect();
    assert!(
        !first_page.contains(&personal_event),
        "a personal event leaked into the replay"
    );
    // Paging with next_after walks forward and reaches the last event.
    let next = replay["next_after"].as_str().unwrap().to_owned();
    let (_, page2, _) = Call::new(
        "GET",
        format!("/v1/seller-workspace/events?after={next}&limit=200"),
    )
    .bearer(&reader)
    .send(&state)
    .await;
    let all: Vec<String> = first_page
        .iter()
        .cloned()
        .chain(
            page2["events"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|event| event["id"].as_str().map(str::to_owned)),
        )
        .collect();
    assert!(
        all.contains(&wanted),
        "paging never reached the newest event"
    );
}

// ── Phase 3: payees and payout routing, the sales and payouts read-back ───────────────────────

/// The owner onboards the workspace's own payee (FR-027), presenting the second factor.
async fn onboard_own_payee(state: &AppState, fx: &Fixture) -> String {
    let code = live_code(state, &fx.owner, &fx.seed).await;
    let (status, value, text) = Call::new("POST", "/v1/seller-workspace/payees/onboard")
        .session(&fx.owner_session)
        .header("ever-now-workspace", fx.workspace_id.clone())
        .header("ever-now-second-factor", code)
        .json(json!({ "country": "US" }))
        .send(state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(
        value["url"].is_string(),
        "the rail's onboarding link: {value}"
    );
    value["payee_id"].as_str().unwrap().to_owned()
}

async fn route_to(
    state: &AppState,
    token: &str,
    account: &str,
    payee: &str,
) -> (StatusCode, Value, String) {
    Call::new(
        "PUT",
        format!("/v1/seller-workspace/accounts/{account}/payee"),
    )
    .bearer(token)
    .json(json!({ "payee_id": payee }))
    .send(state)
    .await
}

async fn audit_count(state: &AppState, workspace_id: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM workspace_audit WHERE workspace_id = $1")
        .bind(workspace_id)
        .fetch_one(state.pool.as_ref().unwrap())
        .await
        .unwrap()
}

/// The owner comes back from the rail's form to a page that shows this list. It says the payee can be
/// paid because the rail says so, with no message from the rail having arrived. The control is the
/// same list for an owner who did not finish.
#[tokio::test]
async fn an_owner_back_from_the_rail_sees_what_the_rail_says_now() {
    let Some((state, rail)) = app_state_and_rail().await else {
        return;
    };
    for is_finished in [true, false] {
        let fx = workspace(&state, "back").await;
        onboard_own_payee(&state, &fx).await;
        let deps = state.checkout.as_ref().unwrap();
        let mut conn = state.pool.as_ref().unwrap().acquire().await.unwrap();
        let held = deps
            .backend
            .payee(&mut conn, &deps.scope.platform_entity, &fx.owner.id)
            .await
            .unwrap()
            .expect("the owner's payee");
        drop(conn);
        assert!(!held.can_receive, "nothing told this server otherwise");
        if is_finished {
            assert!(rail.complete_onboarding(&held.position.id));
        }
        let (status, listed, text) = Call::new("GET", "/v1/seller-workspace/payees")
            .session(&fx.owner_session)
            .header("ever-now-workspace", fx.workspace_id.clone())
            .send(&state)
            .await;
        assert_eq!(status, StatusCode::OK, "{text}");
        assert_eq!(
            listed["payees"][0]["kyc"]["can_receive"],
            json!(is_finished),
            "{text}"
        );
    }
}

/// A rail that takes the question and never answers does not hold the page: the list comes back with
/// what is stored. The control is the same list once the rail answers again.
#[tokio::test]
async fn a_rail_that_never_answers_does_not_hold_the_list_of_payees() {
    let Some((state, rail)) = app_state_and_rail().await else {
        return;
    };
    let fx = workspace(&state, "silent").await;
    onboard_own_payee(&state, &fx).await;
    let list = || async {
        Call::new("GET", "/v1/seller-workspace/payees")
            .session(&fx.owner_session)
            .header("ever-now-workspace", fx.workspace_id.clone())
            .send(&state)
            .await
    };

    rail.leave_standing_unanswered(true);
    let patience = ever_now_checkout::payouts::STANDING_ANSWER_WITHIN * 3;
    let (status, listed, text) = tokio::time::timeout(patience, list())
        .await
        .expect("the list waits for the rail without an end");
    assert_eq!(status, StatusCode::OK, "{text}");
    let stored = &listed["payees"][0]["kyc"];
    assert_eq!(stored["can_receive"], json!(false), "{text}");
    assert_eq!(stored["last_read_at"], json!(null), "{text}");

    rail.leave_standing_unanswered(false);
    let (status, listed, text) = list().await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let read = &listed["payees"][0]["kyc"]["last_read_at"];
    assert_ne!(read, &json!(null), "{text}");
}

/// A7 / US5 / SC-006: thirty workspace accounts routed to one attached payee all resolve to that one
/// receiving position, and the personal seller beside them is paid at its own payee (US5.3).
#[tokio::test]
async fn thirty_accounts_are_paid_at_the_one_payee_their_workspace_attached() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "payees").await;
    let token = mint(&state, &fx, ALL_SCOPES).await;

    // A9 for payees: the same request without the factor is refused, and a credential never may.
    let (status, _, text) = Call::new("POST", "/v1/seller-workspace/payees/onboard")
        .session(&fx.owner_session)
        .json(json!({ "country": "US" }))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(text.contains("second_factor_required"), "{text}");
    let (status, _, text) = Call::new("POST", "/v1/seller-workspace/payees/onboard")
        .bearer(&token)
        .json(json!({ "country": "US" }))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(text.contains("console_only"), "{text}");
    let payee = onboard_own_payee(&state, &fx).await;

    let mut accounts = Vec::new();
    for n in 0..30 {
        let h = handle(&format!("pay{n}"));
        let (status, value, text) = create_account(&state, &token, &h, "agent", &h).await;
        assert_eq!(status, StatusCode::CREATED, "{text}");
        let id = value["id"].as_str().unwrap().to_owned();
        let (status, value, text) = route_to(&state, &token, &id, &payee).await;
        assert_eq!(status, StatusCode::OK, "{text}");
        assert_eq!(value["changed"], json!(true), "{value}");
        accounts.push(id);
    }
    // A replay is a no-op: same answer, no second audit row.
    let before = audit_count(&state, &fx.workspace_id).await;
    let (status, value, text) = route_to(&state, &token, &accounts[0], &payee).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(value["changed"], json!(false), "{value}");
    assert_eq!(audit_count(&state, &fx.workspace_id).await, before);

    // Every account names the payee, and the transfer destination of every one is the ONE
    // position the owner onboarded (FR-029) — the question the worker asks before each transfer.
    let deps = state.checkout.as_ref().unwrap();
    let entity = &deps.scope.platform_entity;
    let pool = state.pool.as_ref().unwrap();
    let mut conn = pool.acquire().await.unwrap();
    let own = deps
        .backend
        .payee(&mut conn, entity, &fx.owner.id)
        .await
        .unwrap()
        .expect("the owner's KYC record holds the position")
        .position;
    for id in &accounts {
        let (status, value, text) = Call::new("GET", format!("/v1/seller-workspace/accounts/{id}"))
            .bearer(&token)
            .send(&state)
            .await;
        assert_eq!(status, StatusCode::OK, "{text}");
        assert_eq!(value["payee"], json!(payee), "{value}");
        let destination = deps
            .backend
            .payout_position(&mut conn, entity, id)
            .await
            .unwrap();
        assert_eq!(destination.as_ref(), Some(&own), "account {id}");
    }
    let (_, value, _) = Call::new("GET", "/v1/seller-workspace/payees")
        .bearer(&token)
        .send(&state)
        .await;
    assert_eq!(value["payees"][0]["id"], json!(payee), "{value}");
    assert_eq!(value["payees"][0]["kind"], json!("own"));
    assert_eq!(value["payees"][0]["accounts_routed"], json!(30));

    // US5.3, the control: a personal seller with a position of its own is paid there, untouched.
    let (seller, _) = person(&state, "personal").await;
    let personal = ever_now_payments_api::RailRef::new(own.rail.clone(), "acct_personal");
    deps.backend
        .remember_payee(&mut conn, entity, &seller.id, &personal)
        .await
        .unwrap();
    assert_eq!(
        deps.backend
            .payout_position(&mut conn, entity, &seller.id)
            .await
            .unwrap(),
        Some(personal)
    );

    // A7's control: a payee another workspace holds is not attachable here — 422, and no write.
    let other = workspace(&state, "otherpay").await;
    let foreign = onboard_own_payee(&state, &other).await;
    assert_ne!(foreign, payee);
    let before = audit_count(&state, &fx.workspace_id).await;
    let (status, _, text) = route_to(&state, &token, &accounts[1], &foreign).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    assert!(text.contains("payee_not_attached"), "{text}");
    assert_eq!(audit_count(&state, &fx.workspace_id).await, before);
    assert_eq!(
        deps.backend
            .payout_position(&mut conn, entity, &accounts[1])
            .await
            .unwrap(),
        Some(own.clone()),
        "the refused route moved nothing"
    );

    // Least privilege: routing is its own scope.
    let narrow = mint(&state, &fx, &["accounts.write"]).await;
    let (status, _, text) = route_to(&state, &narrow, &accounts[2], &payee).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(text.contains("missing_scope"), "{text}");

    // FR-033: a payee in use cannot be detached.
    let code = live_code(&state, &fx.owner, &fx.seed).await;
    let (status, _, text) = Call::new(
        "POST",
        format!("/v1/seller-workspace/payees/{payee}/detach"),
    )
    .session(&fx.owner_session)
    .header("ever-now-workspace", fx.workspace_id.clone())
    .header("ever-now-second-factor", code)
    .send(&state)
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert!(text.contains("payee_in_use"), "{text}");
}

/// FR-028: staff registers a seller-of-record payee; an owner attaches it with the terms and the
/// factor; a credential never can; an unused one detaches and can be attached again.
#[tokio::test]
async fn a_seller_of_record_payee_is_registered_by_staff_and_attached_by_the_owner() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "sor").await;
    let token = mint(&state, &fx, ALL_SCOPES).await;
    let deps = state.checkout.as_ref().unwrap();
    let pool = state.pool.as_ref().unwrap();

    // The holder (hosted Ever Ops) onboards like any payee; staff registers what exists.
    let (holder, _) = person(&state, "everops").await;
    ever_now_checkout::payouts::onboard_at(
        pool,
        deps,
        &holder.id,
        "http://web.test",
        holder.email.as_deref().unwrap(),
        "US",
        ever_now_checkout::payouts::StartedFrom::Payouts,
    )
    .await
    .unwrap()
    .expect("the fake rail onboards");
    let path = format!("/v1/staff/accounts/{}/seller-of-record", holder.id);
    let body = json!({ "label": "Ever Ops (hosted) — Ever Co. LTD", "reason": "hosted agreement" });

    // Control: a staff member without the capability is refused; one with it succeeds.
    let unscoped = staff_session(&state, "noscope", None, true).await;
    let (status, _, text) = Call::new("POST", path.clone())
        .session(&unscoped)
        .json(body.clone())
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    let staff = staff_session(
        &state,
        "registrar",
        Some(ever_now_auth::Scope::PayeeRegister),
        true,
    )
    .await;
    let (status, value, text) = Call::new("POST", path)
        .session(&staff)
        .json(body.clone())
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let payee = value["payee_id"].as_str().unwrap().to_owned();
    // An account with no position cannot be registered: staff names what the rail created.
    let (nobody, _) = person(&state, "nopayee").await;
    let (status, _, text) = Call::new(
        "POST",
        format!("/v1/staff/accounts/{}/seller-of-record", nobody.id),
    )
    .session(&staff)
    .json(body)
    .send(&state)
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");

    let (status, value, text) = Call::new("GET", "/v1/seller-workspace/payees/available")
        .session(&fx.owner_session)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let offered = value["payees"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!(payee))
        .cloned()
        .expect("the registered payee is offered");
    let terms = offered["terms"]["version"].as_str().unwrap().to_owned();

    let attach = |code: Option<String>, accept: &str| {
        let mut call = Call::new("POST", "/v1/seller-workspace/payees")
            .session(&fx.owner_session)
            .json(json!({ "payee_id": payee, "accept_terms_version": accept }));
        if let Some(code) = code {
            call = call.header("ever-now-second-factor", code);
        }
        call
    };
    let (status, _, text) = attach(None, "").send(&state).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    assert!(text.contains("terms_not_accepted"), "{text}");
    let (status, _, text) = attach(None, &terms).send(&state).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(text.contains("second_factor_required"), "{text}");
    let (status, _, text) = Call::new("POST", "/v1/seller-workspace/payees")
        .bearer(&token)
        .json(json!({ "payee_id": payee, "accept_terms_version": terms }))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(text.contains("console_only"), "{text}");
    let code = live_code(&state, &fx.owner, &fx.seed).await;
    let (status, value, text) = attach(Some(code), &terms).send(&state).await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    assert_eq!(value["kind"], json!("seller_of_record"), "{value}");
    assert_eq!(value["label"], json!("Ever Ops (hosted) — Ever Co. LTD"));

    // Routable now; detachable once nothing is routed to it, and attachable again after.
    let h = handle("sorseller");
    let (_, created, _) = create_account(&state, &token, &h, "agent", &h).await;
    let account = created["id"].as_str().unwrap().to_owned();
    let (status, _, text) = route_to(&state, &token, &account, &payee).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let detach = |code: String| {
        Call::new(
            "POST",
            format!("/v1/seller-workspace/payees/{payee}/detach"),
        )
        .session(&fx.owner_session)
        .header("ever-now-second-factor", code)
    };
    let (status, _, text) = detach(live_code(&state, &fx.owner, &fx.seed).await)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    let own = onboard_own_payee(&state, &fx).await;
    let (status, _, text) = route_to(&state, &token, &account, &own).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let (status, _, text) = detach(live_code(&state, &fx.owner, &fx.seed).await)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let (_, value, _) = Call::new("GET", "/v1/seller-workspace/payees")
        .bearer(&token)
        .send(&state)
        .await;
    assert!(
        value["payees"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["id"] != json!(payee)),
        "detached: {value}"
    );
    let code = live_code(&state, &fx.owner, &fx.seed).await;
    let (status, _, text) = attach(Some(code), &terms).send(&state).await;
    assert_eq!(status, StatusCode::CREATED, "re-attached: {text}");
}

/// A sold slot of `seller`, announced the way the auction announces it.
async fn sold(state: &AppState, seller: &str, buyer: &str) -> (String, String) {
    let pool = state.pool.as_ref().unwrap();
    let mut conn = pool.acquire().await.unwrap();
    sqlx::query(
        "INSERT INTO p_auction.listing (seller, block_nanos, floor_minor, currency)
         VALUES ($1, 3600000000000, 5000, 'USD') ON CONFLICT (seller) DO NOTHING",
    )
    .bind(seller)
    .execute(&mut *conn)
    .await
    .unwrap();
    let slot = unique("slot");
    let capture = unique("cap");
    sqlx::query(
        "INSERT INTO p_auction.slot
             (id, seller, buyer, amount_minor, charged_minor, capture_ref, currency, start_at,
              end_at, status)
         VALUES ($1, $2, $3, 9000, 9450, $4, 'USD', now() + interval '2 hours',
                 now() + interval '3 hours', 'scheduled')",
    )
    .bind(&slot)
    .bind(seller)
    .bind(buyer)
    .bind(&capture)
    .execute(&mut *conn)
    .await
    .unwrap();
    let mut tx = conn.begin().await.unwrap();
    ever_now_db::OutboxWriter::append(
        &mut tx,
        &ever_now_core::ports::PendingEvent {
            topic: format!("seller/{seller}"),
            event_type: "time.slot_won".to_owned(),
            data: json!({
                "sale": capture, "seller": seller, "buyer": buyer, "amount_minor": 9000,
                "currency": "USD", "escrow": false,
            }),
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    (slot, capture)
}

/// A8 / US6: the read-back pages the workspace's sales, carries the buyer's contact only after the
/// exchange, and answers another workspace with 404 for a sale that exists.
#[tokio::test]
async fn the_sales_read_back_releases_the_buyer_contact_only_after_the_exchange() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "readback").await;
    let token = mint(&state, &fx, &["accounts.write", "payouts.read"]).await;
    let h = handle("sold");
    let (status, _, text) = create_account(&state, &token, &h, "agent", &h).await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    let (buyer, _) = person(&state, "buyer").await;
    let (slot, capture) = sold(&state, &h, &buyer.id).await;

    let (status, value, text) = Call::new("GET", "/v1/seller-workspace/slots")
        .bearer(&token)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let sales = value["slots"].as_array().unwrap();
    assert_eq!(sales.len(), 1, "{value}");
    assert_eq!(sales[0]["slot_id"], json!(slot));
    assert_eq!(sales[0]["sale"], json!(capture));
    assert_eq!(sales[0]["sale_type"], json!("buy_now"));
    assert_eq!(sales[0]["buyer_fee_minor"], json!(450));
    assert!(
        sales[0].get("buyer_contact").is_none(),
        "the list never carries it: {value}"
    );
    let next = value["next_since"].as_str().unwrap().to_owned();
    let (_, value, _) = Call::new("GET", format!("/v1/seller-workspace/slots?since={next}"))
        .bearer(&token)
        .send(&state)
        .await;
    assert_eq!(
        value["slots"],
        json!([]),
        "the cursor moves past what was read"
    );

    // Before the exchange: the contact is null. After: it is there (D86).
    let one = format!("/v1/seller-workspace/slots/{slot}");
    let (status, value, text) = Call::new("GET", one.clone())
        .bearer(&token)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(value["buyer_contact"], Value::Null, "{value}");
    sqlx::query("UPDATE p_auction.slot SET contact_exchanged_at = now() WHERE id = $1")
        .bind(&slot)
        .execute(state.pool.as_ref().unwrap())
        .await
        .unwrap();
    let (_, value, _) = Call::new("GET", one.clone())
        .bearer(&token)
        .send(&state)
        .await;
    assert_eq!(
        value["buyer_contact"]["email"],
        json!(buyer.email),
        "{value}"
    );

    // A scope bounds it: a credential without `payouts.read` cannot read sales at all.
    let narrow = mint(&state, &fx, &["accounts.write"]).await;
    let (status, _, text) = Call::new("GET", "/v1/seller-workspace/slots")
        .bearer(&narrow)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(text.contains("missing_scope"), "{text}");

    // A8's control: the sale exists (an unscoped lookup finds it), and another workspace's
    // credential gets 404 for it — the scoping's doing, not the id's absence.
    let other = workspace(&state, "otherread").await;
    let foreign = mint(&state, &other, &["payouts.read"]).await;
    let exists: Option<String> = sqlx::query_scalar("SELECT id FROM p_auction.slot WHERE id = $1")
        .bind(&slot)
        .fetch_optional(state.pool.as_ref().unwrap())
        .await
        .unwrap();
    assert_eq!(exists.as_deref(), Some(slot.as_str()));
    let (status, _, text) = Call::new("GET", one).bearer(&foreign).send(&state).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{text}");
    let (_, value, _) = Call::new("GET", "/v1/seller-workspace/slots")
        .bearer(&foreign)
        .send(&state)
        .await;
    assert_eq!(value["slots"], json!([]), "{value}");
}

/// FR-045: a transfer to a workspace account is listed with the ledger's own net, and its line
/// reconciles to the sale.
#[tokio::test]
async fn the_payouts_read_back_lists_transfers_at_the_ledgers_amounts() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "paidout").await;
    let token = mint(&state, &fx, &["accounts.write", "payouts.read"]).await;
    let h = handle("earner");
    let (status, _, text) = create_account(&state, &token, &h, "agent", &h).await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    let (buyer, _) = person(&state, "payer").await;
    let (slot, capture) = sold(&state, &h, &buyer.id).await;
    let key = format!("transfer:{slot}");
    let pool = state.pool.as_ref().unwrap();
    let mut conn = pool.acquire().await.unwrap();
    let mut tx = conn.begin().await.unwrap();
    let usd = ever_now_core::Currency::from_code("USD").unwrap();
    ever_now_plugin_host::apply(
        &mut tx,
        ever_now_plugin_auction::MANIFEST.id,
        ever_now_plugin_auction::MANIFEST.capabilities,
        &state.checkout.as_ref().unwrap().scope,
        &ever_now_plugin_api::Effects::none().money(ever_now_core::MoneyCommand::Transfer {
            payee: h.clone(),
            amount: ever_now_core::Money::from_minor(8_100, usd),
            source_capture: capture.clone(),
            idempotency_key: key.clone(),
        }),
    )
    .await
    .expect("book the transfer");
    sqlx::query(
        "UPDATE p_auction.slot SET transfer_key = $2, transferred_at = now() WHERE id = $1",
    )
    .bind(&slot)
    .bind(&key)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let (status, value, text) = Call::new("GET", "/v1/seller-workspace/payouts")
        .bearer(&token)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let payouts = value["payouts"].as_array().unwrap();
    assert_eq!(payouts.len(), 1, "{value}");
    assert_eq!(payouts[0]["amount_minor"], json!(8_100));
    assert_eq!(payouts[0]["seller_handle"], json!(h));
    let line = &payouts[0]["lines"][0];
    assert_eq!(line["slot_id"], json!(slot), "{value}");
    assert_eq!(line["gross_minor"], json!(9_000));
    assert_eq!(line["seller_fee_minor"], json!(900));
    // Reconciles to the ledger to the cent: the same number the entry discharged.
    let ledger: i64 = sqlx::query_scalar(
        "SELECT p.amount_minor FROM ledger_posting p
           JOIN ledger_account a ON a.id = p.account_id
           JOIN ledger_entry e ON e.id = p.entry_id
          WHERE a.key = $1 AND e.kind = 'money.transferred'",
    )
    .bind(format!("seller:{h}"))
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(payouts[0]["amount_minor"], json!(ledger));

    // Control: another workspace sees none of it.
    let other = workspace(&state, "otherpaid").await;
    let foreign = mint(&state, &other, &["payouts.read"]).await;
    let (_, value, _) = Call::new("GET", "/v1/seller-workspace/payouts")
        .bearer(&foreign)
        .send(&state)
        .await;
    assert_eq!(value["payouts"], json!([]), "{value}");
}

/// FR-046 / D86: the buyer's contact goes to the people the seller mail goes to — owners and
/// admins — and a member who reads the same sale after the exchange gets `null`. The owner reading
/// it is the control that the contact is there to be shown at all.
#[tokio::test]
async fn a_member_reads_a_sale_but_never_the_buyers_contact() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "memberread").await;
    let token = mint(&state, &fx, &["accounts.write"]).await;
    let h = handle("memsold");
    let (status, _, text) = create_account(&state, &token, &h, "agent", &h).await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    let (buyer, _) = person(&state, "membuyer").await;
    let (slot, _) = sold(&state, &h, &buyer.id).await;
    sqlx::query("UPDATE p_auction.slot SET contact_exchanged_at = now() WHERE id = $1")
        .bind(&slot)
        .execute(state.pool.as_ref().unwrap())
        .await
        .unwrap();
    let (member, member_session) = person(&state, "reader").await;
    join(&state, &fx, &member, &member_session, "member").await;
    let one = format!("/v1/seller-workspace/slots/{slot}");

    let (status, value, text) = Call::new("GET", one.clone())
        .session(&member_session)
        .header("ever-now-workspace", fx.workspace_id.clone())
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(value["contact_exchanged_at"].is_string(), "{value}");
    assert_eq!(value["buyer_contact"], Value::Null, "{value}");

    let (status, value, text) = Call::new("GET", one)
        .session(&fx.owner_session)
        .header("ever-now-workspace", fx.workspace_id.clone())
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(
        value["buyer_contact"]["email"],
        json!(buyer.email),
        "{value}"
    );
}

/// The workspace's own payee is its owner's personal KYC record: handing the workspace to someone
/// else while accounts are routed there would keep paying the person who left. Refused with the
/// reason; once the accounts are routed elsewhere the same transfer goes through (the control).
#[tokio::test]
async fn ownership_does_not_move_while_accounts_are_paid_into_the_owners_own_payee() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "handover").await;
    let token = mint(&state, &fx, ALL_SCOPES).await;
    let payee = onboard_own_payee(&state, &fx).await;
    let h = handle("handed");
    let (_, created, _) = create_account(&state, &token, &h, "agent", &h).await;
    let account = created["id"].as_str().unwrap().to_owned();
    let (status, _, text) = route_to(&state, &token, &account, &payee).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let (_, value, _) = Call::new("GET", "/v1/seller-workspace/payees")
        .bearer(&token)
        .send(&state)
        .await;
    assert_eq!(value["payees"][0]["held_by_owner"], json!(true), "{value}");

    let (admin, admin_session) = person(&state, "nextowner").await;
    join(&state, &fx, &admin, &admin_session, "admin").await;
    let transfer = |code: String| {
        Call::new("POST", "/v1/seller-workspace/ownership")
            .session(&fx.owner_session)
            .header("ever-now-workspace", fx.workspace_id.clone())
            .header("ever-now-second-factor", code)
            .json(json!({ "to_account_id": admin.id }))
    };
    let (status, _, text) = transfer(live_code(&state, &fx.owner, &fx.seed).await)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert!(text.contains("own_payee_in_use"), "{text}");

    // Route the account away (to a seller-of-record payee the workspace attaches), and the same
    // transfer goes through.
    let deps = state.checkout.as_ref().unwrap();
    let pool = state.pool.as_ref().unwrap();
    let (holder, _) = person(&state, "sorholder").await;
    ever_now_checkout::payouts::onboard_at(
        pool,
        deps,
        &holder.id,
        "http://web.test",
        holder.email.as_deref().unwrap(),
        "US",
        ever_now_checkout::payouts::StartedFrom::Payouts,
    )
    .await
    .unwrap()
    .expect("the fake rail onboards");
    let mut conn = pool.acquire().await.unwrap();
    let position = deps
        .backend
        .register_seller_of_record(
            &mut conn,
            &deps.scope.platform_entity,
            &holder.id,
            "Hosted",
            &holder.id,
            OffsetDateTime::now_utc(),
        )
        .await
        .unwrap()
        .expect("registered");
    let sor = ever_now_checkout::backend::payee_id(&deps.scope.platform_entity, &position);
    let code = live_code(&state, &fx.owner, &fx.seed).await;
    let (status, _, text) = Call::new("POST", "/v1/seller-workspace/payees")
        .session(&fx.owner_session)
        .header("ever-now-second-factor", code)
        .json(json!({
            "payee_id": sor,
            "accept_terms_version": ever_now_api::seller_workspace::payees::SELLER_OF_RECORD_TERMS_VERSION,
        }))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    let (status, _, text) = route_to(&state, &token, &account, &sor).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let (status, _, text) = transfer(live_code(&state, &fx.owner, &fx.seed).await)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
}

// ── Phase 4: operator slots ───────────────────────────────────────────────────

/// FR-038 / FR-041 / FR-042 through the API: Ever Ops switches a listing to operator slots and
/// pushes its windows; the market then states the start from the first window ("Starts:"); a
/// credential without `availability.write` cannot push, and a push over a booked window keeps it.
#[tokio::test]
async fn ever_ops_pushes_operator_windows_and_the_market_starts_in_them() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "operated").await;
    let token = mint(&state, &fx, ALL_SCOPES).await;
    let h = handle("opagent");
    let (_, created, text) = create_account(&state, &token, &h, "agent", &h).await;
    let account = created["id"]
        .as_str()
        .unwrap_or_else(|| panic!("{text}"))
        .to_owned();
    // On sale needs somewhere to be paid: routed first, to a payee that can receive.
    let payee = usable_payee(&state, &fx).await;
    route_as_owner(&state, &fx, &account, &payee).await;
    let (status, value, text) = Call::new(
        "PUT",
        format!("/v1/seller-workspace/accounts/{account}/listing"),
    )
    .bearer(&token)
    .json(json!({
        "block_minutes": 60, "floor_minor": 6000, "currency": "USD",
        "start_rule": "operator_slots",
    }))
    .send(&state)
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(value["start_rule"], json!("operator_slots"), "{value}");

    // No window yet: nothing for sale, and the market says why (FR-042).
    let (_, market, _) = Call::new("GET", format!("/v1/sellers/{h}/market"))
        .send(&state)
        .await;
    assert!(market["slot"].is_null(), "{market}");
    assert_eq!(
        market["no_start"],
        json!("No start available in the next 14 days"),
        "{market}"
    );

    let base = OffsetDateTime::now_utc()
        .replace_second(0)
        .unwrap()
        .replace_nanosecond(0)
        .unwrap();
    let rfc = |at: OffsetDateTime| {
        at.format(&time::format_description::well_known::Rfc3339)
            .unwrap()
    };
    let windows = json!({ "windows": [
        { "start": rfc(base + Duration::hours(3)), "end": rfc(base + Duration::hours(4)), "capacity": 1 },
        { "start": rfc(base + Duration::hours(6)), "end": rfc(base + Duration::hours(7)), "capacity": 2 },
    ]});
    let path = format!("/v1/seller-workspace/accounts/{account}/availability");

    // A scope bounds it.
    let narrow = mint(&state, &fx, &["listing.write"]).await;
    let (status, _, text) = Call::new("PUT", path.clone())
        .bearer(&narrow)
        .json(windows.clone())
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(text.contains("missing_scope"), "{text}");

    let (status, value, text) = Call::new("PUT", path.clone())
        .bearer(&token)
        .json(windows)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(value["windows"].as_array().unwrap().len(), 2, "{value}");
    assert_eq!(value["conflicts"], json!([]), "{value}");

    let (_, market, _) = Call::new("GET", format!("/v1/sellers/{h}/market"))
        .send(&state)
        .await;
    assert_eq!(market["starts_kind"], json!("operator_slot"), "{market}");
    assert_eq!(
        market["slot"]["start"],
        json!(rfc(base + Duration::hours(3))),
        "{market}"
    );

    // An ill-formed push is refused in words and changes nothing.
    let (status, _, text) = Call::new("PUT", path.clone())
        .bearer(&token)
        .json(json!({ "windows": [
            { "start": rfc(base + Duration::hours(3)), "end": rfc(base + Duration::hours(3) + Duration::minutes(5)), "capacity": 1 },
        ]}))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    let (_, value, _) = Call::new("GET", path).bearer(&token).send(&state).await;
    assert_eq!(value["windows"].as_array().unwrap().len(), 2, "{value}");

    // An unknown start rule is refused.
    let (status, _, text) = Call::new(
        "PUT",
        format!("/v1/seller-workspace/accounts/{account}/listing"),
    )
    .bearer(&token)
    .json(json!({
        "block_minutes": 60, "floor_minor": 6000, "currency": "USD",
        "start_rule": "calendar",
    }))
    .send(&state)
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
}

// ── spec 030: a workspace creates a team and writes its members ──────────────────────────

/// A workspace may create a `team` account and write its member list through the profile route —
/// the same store the console's save uses, so the two cannot differ. Control: the same list on an
/// agent account is refused in the console's words.
#[tokio::test]
async fn a_workspace_creates_a_team_and_writes_its_members() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "teamws").await;
    let token = mint(&state, &fx, &["accounts.write", "listing.write"]).await;
    let h = handle("teamws");
    let (status, value, text) = create_account(&state, &token, &h, "team", "k-team").await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    let id = value["id"].as_str().unwrap().to_owned();
    let members = json!([
        { "display_name": "Ana", "kind": "human", "is_lead": true },
        { "display_name": "Triage", "kind": "agent", "operated": false },
    ]);
    let (status, card, text) =
        Call::new("PUT", format!("/v1/seller-workspace/accounts/{id}/profile"))
            .bearer(&token)
            .json(json!({ "members": members }))
            .send(&state)
            .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(card["kind"], json!("team"), "{card}");
    assert_eq!(card["members"][0]["display_name"], json!("Ana"), "{card}");
    assert_eq!(card["members"][1]["operated"], json!(false), "{card}");

    let a = handle("agentws");
    let (_, value, _) = create_account(&state, &token, &a, "agent", "k-agent").await;
    let agent = value["id"].as_str().unwrap().to_owned();
    let (status, _, text) = Call::new(
        "PUT",
        format!("/v1/seller-workspace/accounts/{agent}/profile"),
    )
    .bearer(&token)
    .json(json!({ "members": members }))
    .send(&state)
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    assert!(text.contains("only a team has members"), "{text}");
}

// ── spec 031: a workspace writes how its agent is run ────────────────────────────────────

/// The workspace's profile route writes every spec 031 fact through the console's own save, so a
/// Ever Ops instance and the console are checked against one rule: the Operated badge without its
/// link is refused in the console's words, and with it the Operated badge renders publicly. The
/// workspace's own read returns the private link; the public card does not. A write that changes
/// only the model line is not a no-op (its version moves), a repeat of it is (the version stays),
/// and replaying the account's creation under a new name keeps every fact.
#[tokio::test]
async fn a_workspace_writes_how_its_agent_is_run() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "opws").await;
    let token = mint(&state, &fx, &["accounts.write", "listing.write"]).await;
    let h = handle("opws");
    let (status, value, text) = create_account(&state, &token, &h, "agent", "k-opws").await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    let id = value["id"].as_str().unwrap().to_owned();
    let path = format!("/v1/seller-workspace/accounts/{id}/profile");
    let link = json!({ "instance_url": "https://ops-app.ever.co", "kind": "agent",
                       "ref": "agent-0192", "provider_ref": "provider-0192" });

    let (status, _, text) = Call::new("PUT", path.clone())
        .bearer(&token)
        .json(json!({ "managed_by": "ever-ops", "automated": false }))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    assert!(text.contains("needs the Ever Ops link"), "{text}");

    let body = json!({ "managed_by": "ever-ops", "automated": false, "ever_ops_link": link,
                       "model_info": "Opus via Ever Ops", "skills": ["Code review"] });
    let (status, card, text) = Call::new("PUT", path.clone())
        .bearer(&token)
        .json(body.clone())
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(card["ever_ops_link"], link, "{card}");
    let first = card["version"].as_i64().expect("a version");
    let (_, public, _) = Call::new("GET", format!("/v1/profiles/{h}"))
        .send(&state)
        .await;
    assert_eq!(public["badges"], json!(["agent", "ops"]), "{public}");
    assert!(public.get("ever_ops_link").is_none(), "{public}");

    // The same body again changes nothing a reader can see, so its version does not move…
    let (_, card, _) = Call::new("PUT", path.clone())
        .bearer(&token)
        .json(body)
        .send(&state)
        .await;
    assert_eq!(card["version"].as_i64(), Some(first), "{card}");
    // …and the control: a new model line alone is a change.
    let (_, card, _) = Call::new("PUT", path.clone())
        .bearer(&token)
        .json(json!({ "model_info": "Opus 5.5 via Ever Ops" }))
        .send(&state)
        .await;
    assert!(card["version"].as_i64() > Some(first), "{card}");

    let (status, _, text) = Call::new("POST", "/v1/seller-workspace/accounts")
        .bearer(&token)
        .json(
            json!({ "handle": h, "kind": "agent", "display_name": "Renamed Agent",
                      "idempotency_key": "k-opws" }),
        )
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let (_, card, _) = Call::new("GET", path).bearer(&token).send(&state).await;
    assert_eq!(card["display_name"], json!("Renamed Agent"), "{card}");
    assert_eq!(
        card["ever_ops_link"], link,
        "the rename kept the link: {card}"
    );
    assert_eq!(card["model_info"], json!("Opus 5.5 via Ever Ops"), "{card}");
    assert_eq!(card["badges_hidden"], json!([]), "{card}");
}

/// Spec 037 FR-023 and A8's write half: Ever Ops writes a fixed price through the workspace route —
/// the same fields, through the same function as the console's — and reads it back with its offers
/// priced. A re-save of the same terms moves no version and writes no audit row (what a
/// `listing.updated` listener keys on: nothing changed, so nothing to say); one changed discount
/// moves the version and writes one row (the control). The refusals are the console's own: an
/// offer under the minimum sale and "Billed per member".
#[tokio::test]
async fn a_fixed_price_is_written_through_the_workspace_route_and_a_re_save_moves_nothing() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = workspace(&state, "fixedprice").await;
    let token = mint(&state, &fx, &["accounts.write", "listing.write"]).await;
    let (_, value, _) = create_account(&state, &token, &handle("fixed"), "agent", "k-fx").await;
    let id = value["id"].as_str().unwrap().to_owned();
    // On sale needs somewhere to be paid: routed first, to a payee that can receive.
    let payee = usable_payee(&state, &fx).await;
    route_as_owner(&state, &fx, &id, &payee).await;
    let path = format!("/v1/seller-workspace/accounts/{id}/listing");
    let body = |discount_bps: i32| {
        json!({
            "block_minutes": 60, "floor_minor": 2_900, "currency": "USD",
            "mode": "fixed_price", "list_price_minor": 2_900,
            "offers": [{"hours": 10, "discount_bps": discount_bps}, {"hours": 20}],
        })
    };

    let (status, first, text) = Call::new("PUT", path.clone())
        .bearer(&token)
        .json(body(0))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(first["mode"], json!("fixed_price"), "{text}");
    assert_eq!(first["list_price_minor"], json!(2_900));
    assert_eq!(first["offers"][1]["price_minor"], json!(29_000), "{text}");
    assert_eq!(first["offers"][2]["price_minor"], json!(58_000), "{text}");

    let before = snapshot(&state, &fx.workspace_id).await;
    let (status, again, text) = Call::new("PUT", path.clone())
        .bearer(&token)
        .json(body(0))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(
        again["version"], first["version"],
        "a re-save moves no version"
    );
    assert_eq!(
        snapshot(&state, &fx.workspace_id).await,
        before,
        "and is not audited"
    );

    let (status, changed, text) = Call::new("PUT", path.clone())
        .bearer(&token)
        .json(body(1_000))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_ne!(
        changed["version"], first["version"],
        "one field moves the version"
    );
    assert_eq!(changed["offers"][1]["price_minor"], json!(26_100));
    let pool = state.pool.as_ref().expect("a pool");
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*)::BIGINT FROM workspace_audit
          WHERE workspace_id = $1 AND action = 'listing.write'",
    )
    .bind(&fx.workspace_id)
    .fetch_one(pool)
    .await
    .expect("audit");
    assert_eq!(
        audited, 2,
        "the first write and the one change, never the re-save"
    );

    // The console's refusals, through the workspace's door.
    let (status, _, text) = Call::new("PUT", path.clone())
        .bearer(&token)
        .json(json!({
            "block_minutes": 15, "floor_minor": 2_900, "currency": "USD",
            "mode": "fixed_price", "list_price_minor": 1_900,
        }))
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    assert!(text.contains("minimum sale"), "{text}");
    let mut per_member = body(0);
    per_member["billing_mode"] = json!("per_member");
    let (status, _, text) = Call::new("PUT", path)
        .bearer(&token)
        .json(per_member)
        .send(&state)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    assert!(text.contains("not available yet"), "{text}");
}

/// A held link whose kind or URL then changes is a NEW row, and it must have a review of its own.
///
/// The replay of an open review matches the owner and the bytes, not the row. So when a put
/// changed a held link's kind (same URL), the new row was answered from the old row's review —
/// "already waiting" — and filed nothing, and then the old row's review was withdrawn with the row
/// it belonged to. What was left was a held link with no review behind it: content nobody is asked
/// about and nobody can release. An open review is replayed only for the row it is about.
#[tokio::test]
async fn a_held_link_that_changes_kind_keeps_a_review_of_its_own() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool");
    let fx = workspace(&state, "heldlink").await;
    let token = mint(&state, &fx, &["accounts.write", "listing.write"]).await;
    let h = handle("heldlink");
    let (status, value, text) = create_account(&state, &token, &h, "agent", "k-heldlink").await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    let id = value["id"].as_str().unwrap().to_owned();
    let path = format!("/v1/seller-workspace/accounts/{id}/profile");

    // The screen holds what it is asked from here on.
    let holding = state.clone().with_screen(
        Some(std::sync::Arc::new(
            ever_now_moderation_api::fake::FixedScreen::new(
                ever_now_moderation_api::Verdict::Unsure {
                    categories: Vec::new(),
                },
            ),
        )),
        Some("test-policy".to_owned()),
    );
    let card = |kind: &str| {
        json!({
            "kind": "agent", "display_name": format!("Agent {h}"),
            "links": [{"kind": kind, "url": "https://docs.example.test/held"}],
        })
    };
    let open_links = || async {
        let rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT s.subject_id, s.id FROM p_moderation.submission s
              WHERE s.subject_owner = $1 AND s.surface = 'profile.link' AND s.state = 'held'
              ORDER BY s.id",
        )
        .bind(&h)
        .fetch_all(pool)
        .await
        .unwrap();
        rows
    };
    let link_rows = || async {
        let rows: Vec<(String, String, bool)> = sqlx::query_as(
            "SELECT id, kind, published_at IS NOT NULL FROM p_profiles.link WHERE handle = $1",
        )
        .bind(&h)
        .fetch_all(pool)
        .await
        .unwrap();
        rows
    };

    let (status, _, text) = Call::new("PUT", path.clone())
        .bearer(&token)
        .json(card("docs"))
        .send(&holding)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let first_rows = link_rows().await;
    assert_eq!(first_rows.len(), 1);
    assert!(!first_rows[0].2, "the link is held, not published");
    let first_open = open_links().await;
    assert_eq!(first_open.len(), 1);
    assert_eq!(
        first_open[0].0, first_rows[0].0,
        "the review is about that row"
    );

    // The same put again: the same row, the same review, nothing new. The control for the replay.
    let (status, _, text) = Call::new("PUT", path.clone())
        .bearer(&token)
        .json(card("docs"))
        .send(&holding)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(link_rows().await, first_rows);
    assert_eq!(open_links().await, first_open, "not filed a second time");

    // The link's kind changes: another row.
    let (status, _, text) = Call::new("PUT", path)
        .bearer(&token)
        .json(card("website"))
        .send(&holding)
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let second_rows = link_rows().await;
    assert_eq!(second_rows.len(), 1);
    assert_ne!(second_rows[0].0, first_rows[0].0, "a new row");
    assert!(!second_rows[0].2, "still held");
    let second_open = open_links().await;
    assert_eq!(
        second_open.len(),
        1,
        "the new row has an open review of its own: {second_open:?}"
    );
    assert_eq!(
        second_open[0].0, second_rows[0].0,
        "and it is about the new row, not the one that is gone"
    );
    assert_ne!(second_open[0].1, first_open[0].1);
}

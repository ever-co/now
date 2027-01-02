// SPDX-License-Identifier: Apache-2.0
//! Trial applications over HTTP — spec 040 phase A (ruling D124).
//!
//! The rules themselves are the plugin's tests (`crates/plugins/trials/tests`). What is held here is
//! what the composition root adds: who may apply, read and decide, the listing's offer, the operator
//! window an approval holds, and the same rules on the console's route and on the workspace's.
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
    Account, claim_handle, create_session, issue_login, verify_login,
    workspace::{self, Role, Scope},
};
use ever_now_core::{Currency, Money};
use ever_now_db::{PgPool, apply as apply_migrations, connect};
use ever_now_plugin_auction::{operator::StartRule, store as listings};
use ever_now_realtime::Hub;
use serde_json::{Value, json};
use sqlx::Acquire as _;
use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};
use tower::ServiceExt as _;

async fn state() -> Option<AppState> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 6).await.expect("unreachable database");
    for set in plugins::migration_sets() {
        apply_migrations(&pool, &set).await.expect("migrations");
    }
    let mut state = AppState::new(Hub::new())
        .with_pool(pool)
        .with_trial_policy(ever_now_plugin_trials::TrialPolicy::defaults());
    state.require_auth = true;
    Some(state)
}

fn pool(state: &AppState) -> &PgPool {
    state.pool.as_ref().expect("a pool")
}

/// A name no other test has used: lowercase, letters and digits, within a handle's 30 characters.
fn unique(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() % 1_000_000_000)
        .unwrap_or_default();
    format!("{label}{nanos}x{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// The mailbox of somebody at a company nobody else in this database has.
fn work_email(name: &str) -> String {
    format!("{name}@{}.example", unique("acme"))
}

async fn send(
    state: &AppState,
    method: &str,
    path: &str,
    credential: Option<(&str, &str)>,
    body: Option<Value>,
) -> (StatusCode, Value, String) {
    let mut builder = Request::builder().method(method).uri(path);
    if let Some((name, value)) = credential {
        builder = builder.header(name, value);
    }
    let request = match body {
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

/// The machine-readable code of a refusal.
fn code_of(text: &str) -> String {
    let problem: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    problem["code"].as_str().unwrap_or_default().to_owned()
}

/// Somebody signed in with `email`.
struct Person {
    account: Account,
    session: String,
}

impl Person {
    async fn get(&self, state: &AppState, path: &str) -> (StatusCode, Value, String) {
        let session = Some(("x-ever-now-session", self.session.as_str()));
        send(state, "GET", path, session, None).await
    }

    async fn post(&self, state: &AppState, path: &str, body: Value) -> (StatusCode, Value, String) {
        let session = Some(("x-ever-now-session", self.session.as_str()));
        send(state, "POST", path, session, Some(body)).await
    }

    async fn put(&self, state: &AppState, path: &str, body: Value) -> (StatusCode, Value, String) {
        let session = Some(("x-ever-now-session", self.session.as_str()));
        send(state, "PUT", path, session, Some(body)).await
    }
}

async fn person(state: &AppState, email: &str) -> Person {
    let now = OffsetDateTime::now_utc();
    let mut conn = pool(state).acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    let issued = issue_login(&mut tx, email, "http://web.test/login/verify", now)
        .await
        .expect("a login");
    let account = verify_login(&mut tx, &issued.raw, now)
        .await
        .expect("a verification");
    let session = create_session(&mut tx, &account.id, now)
        .await
        .expect("a session");
    tx.commit().await.expect("commit");
    Person {
        account,
        session: session.raw,
    }
}

/// A listing of one-hour blocks that offers a four-hour trial.
async fn offer(state: &AppState, seller: &str, rule: StartRule) {
    let mut conn = pool(state).acquire().await.expect("a connection");
    listings::upsert_listing(
        &mut conn,
        seller,
        Duration::hours(1),
        Money::from_minor(6_000, Currency::Usd),
        Duration::ZERO,
        false,
    )
    .await
    .expect("a listing");
    listings::set_start_rule(&mut conn, seller, rule)
        .await
        .expect("a start rule");
    listings::set_trial(&mut conn, seller, Some(4))
        .await
        .expect("a trial");
}

/// A seller who signs in as themselves and offers a trial after their queue.
async fn solo(state: &AppState) -> (Person, String) {
    let seller = person(state, &work_email("seller")).await;
    let handle = unique("solo");
    let mut conn = pool(state).acquire().await.expect("a connection");
    claim_handle(&mut conn, &seller.account.id, &handle)
        .await
        .expect("a handle");
    drop(conn);
    offer(state, &handle, StartRule::Queue).await;
    (seller, handle)
}

fn answers(wants: &str) -> Value {
    json!({
        "company": "Acme",
        "repo_urls": ["https://code.example.test/app"],
        "tools": ["rust"],
        "what_they_want_to_do": wants,
    })
}

async fn applied(state: &AppState, who: &Person, seller: &str) -> Value {
    let path = format!("/v1/sellers/{seller}/trial-applications");
    let (status, value, text) = who.post(state, &path, answers("Port our worker.")).await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    value
}

fn id(application: &Value) -> &str {
    application["id"].as_str().expect("an id")
}

async fn events(state: &AppState, seller: &str) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT event_type FROM ever_now_outbox
          WHERE topic = $1 AND event_type LIKE 'trial.%' ORDER BY id",
    )
    .bind(format!("seller/{seller}"))
    .fetch_all(pool(state))
    .await
    .expect("the outbox")
}

// ── the offer ────────────────────────────────────────────────────────────────

#[tokio::test]
async fn a_listing_offers_a_trial_only_when_the_seller_says_so() {
    let Some(state) = state().await else { return };
    let seller = person(&state, &work_email("seller")).await;
    let handle = unique("offer");
    let mut conn = pool(&state).acquire().await.unwrap();
    claim_handle(&mut conn, &seller.account.id, &handle)
        .await
        .unwrap();
    drop(conn);
    let listing = format!("/v1/sellers/{handle}/listing");
    let trial = format!("/v1/sellers/{handle}/trial");
    let body = |extra: Value| {
        let mut body = json!({ "block_minutes": 60, "floor_minor": 6000, "currency": "USD" });
        for (key, value) in extra.as_object().unwrap() {
            body[key] = value.clone();
        }
        body
    };

    let (status, _, text) = seller.put(&state, &listing, body(json!({}))).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let (status, _, text) = send(&state, "GET", &trial, None, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{text}");
    assert_eq!(code_of(&text), "no_trial", "{text}");
    let market = format!("/v1/sellers/{handle}/market");
    let (_, without, _) = send(&state, "GET", &market, None, None).await;
    assert_eq!(without.get("trial"), None, "{without}");

    for refused in [
        json!({ "trial_offered": true }),
        json!({ "trial_hours": 2 }),
        json!({ "trial_offered": true, "trial_hours": 0 }),
        json!({ "trial_offered": true, "trial_hours": 5 }),
    ] {
        let (status, _, text) = seller.put(&state, &listing, body(refused.clone())).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{refused}: {text}"
        );
    }

    let offered = json!({ "trial_offered": true, "trial_hours": 2 });
    let (status, _, text) = seller.put(&state, &listing, body(offered)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let (status, terms, text) = send(&state, "GET", &trial, None, None).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(terms["hours"], 2);
    assert_eq!(
        terms["fee"],
        json!({ "amount_minor": 900, "currency": "USD" })
    );
    assert_eq!(terms["fee_refundable"], false);
    assert_eq!(terms["decide_within_days"], 14);
    assert_eq!(terms["pay_within_hours"], 48);
    assert_eq!(terms["start_basis"], "queue");
    assert!(terms["starts_at"].is_string(), "{terms}");
    // The public market and the seller's own dashboard state the same offer.
    let shown = json!({ "offered": true, "hours": 2, "fee_minor": 900, "currency": "USD" });
    let (_, public, _) = send(&state, "GET", &market, None, None).await;
    assert_eq!(public["trial"], shown, "{public}");
    let (status, own, text) = seller.get(&state, "/v1/my/overview").await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(own["listing"]["trial"], shown);

    // A client that has never heard of trials saves the price and leaves the offer alone.
    let (status, _, text) = seller
        .put(&state, &listing, body(json!({ "floor_minor": 7000 })))
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let (_, terms, _) = send(&state, "GET", &trial, None, None).await;
    assert_eq!(terms["hours"], 2, "{terms}");

    let (status, _, text) = seller
        .put(&state, &listing, body(json!({ "trial_offered": false })))
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let (status, _, _) = send(&state, "GET", &trial, None, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

// ── applying ─────────────────────────────────────────────────────────────────

#[tokio::test]
async fn a_person_applies_once_and_only_they_and_the_seller_read_it() {
    let Some(state) = state().await else { return };
    let (seller, handle) = solo(&state).await;
    let email = work_email("ana");
    let ana = person(&state, &email).await;
    let path = format!("/v1/sellers/{handle}/trial-applications");

    let anonymous = Some(answers("Port our worker."));
    let (status, _, text) = send(&state, "POST", &path, None, anonymous).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{text}");

    let first = applied(&state, &ana, &handle).await;
    assert_eq!(first["status"], "applied");
    assert_eq!(first["work_email"], json!(email), "the signed-in address");
    assert_eq!(first["hours"], 4);
    assert_eq!(first["fee"], Value::Null);
    let (status, again, text) = ana.post(&state, &path, answers("Port our worker.")).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(again["id"], first["id"]);
    assert_eq!(events(&state, &handle).await, vec!["trial.applied"]);
    let (status, _, text) = ana.post(&state, &path, answers("Something else.")).await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert_eq!(code_of(&text), "already_applied", "{text}");

    let (status, mine, text) = ana.get(&state, "/v1/my/trial-applications").await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(mine["applications"][0]["id"], first["id"]);
    let (status, theirs, text) = seller.get(&state, &path).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(theirs["applications"][0]["id"], first["id"]);
    // D86: neither reader is shown an account id.
    for body in [mine.to_string(), theirs.to_string(), first.to_string()] {
        assert!(!body.contains(&ana.account.id), "{body}");
    }

    let stranger = person(&state, &work_email("bo")).await;
    let (status, _, text) = stranger.get(&state, &path).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    let (_, none, _) = stranger.get(&state, "/v1/my/trial-applications").await;
    assert_eq!(none["applications"], json!([]));
    let decision = format!("{path}/{}/decision", id(&first));
    for who in [&stranger, &ana] {
        let (status, _, text) = who
            .post(&state, &decision, json!({ "decision": "approve" }))
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    }
}

/// The dashboard says what waits: an application to answer for the seller, a fee to pay for the
/// applicant, and neither once its time is over.
#[tokio::test]
async fn the_dashboards_count_what_waits_on_each_side() {
    let Some(state) = state().await else { return };
    let (seller, handle) = solo(&state).await;
    let ana = person(&state, &work_email("ana")).await;
    let waiting = async |who: &Person| {
        let (status, overview, text) = who.get(&state, "/v1/my/overview").await;
        assert_eq!(status, StatusCode::OK, "{text}");
        overview["trials"].clone()
    };
    let counts = |to_decide: u8, to_pay: u8| json!({ "to_decide": to_decide, "to_pay": to_pay });
    assert_eq!(waiting(&seller).await, counts(0, 0));

    let first = applied(&state, &ana, &handle).await;
    assert_eq!(waiting(&seller).await, counts(1, 0));
    assert_eq!(waiting(&ana).await, counts(0, 0), "theirs is not hers");

    let decision = format!(
        "/v1/sellers/{handle}/trial-applications/{}/decision",
        id(&first)
    );
    let yes = json!({ "decision": "approve" });
    let (status, _, text) = seller.post(&state, &decision, yes).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(waiting(&seller).await, counts(0, 0));
    assert_eq!(waiting(&ana).await, counts(0, 1));

    sqlx::query(
        "UPDATE p_trials.application SET pay_by = now() - interval '1 second' WHERE id = $1",
    )
    .bind(id(&first))
    .execute(pool(&state))
    .await
    .expect("the time to pay runs out");
    assert_eq!(waiting(&ana).await, counts(0, 0));
}

#[tokio::test]
async fn an_application_the_seller_cannot_use_is_refused_in_words() {
    let Some(state) = state().await else { return };
    let (seller, handle) = solo(&state).await;
    let ana = person(&state, &work_email("ana")).await;
    let path = format!("/v1/sellers/{handle}/trial-applications");

    let mut script = answers("Port our worker.");
    script["website"] = json!("javascript:alert(1)");
    let mut stranger = answers("Port our worker.");
    stranger["requested_members"] = json!(["nobody"]);
    for (body, code) in [
        (answers("   "), "invalid_application"),
        (answers(&"x".repeat(2_001)), "invalid_application"),
        (script, "invalid_application"),
        (stranger, "unknown_member"),
    ] {
        let (status, _, text) = ana.post(&state, &path, body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
        assert_eq!(code_of(&text), code, "{text}");
    }

    let (status, _, text) = seller.post(&state, &path, answers("Myself.")).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert_eq!(code_of(&text), "own_trial", "{text}");

    let mut conn = pool(&state).acquire().await.unwrap();
    listings::set_paused(&mut conn, &handle, true)
        .await
        .unwrap();
    let (status, _, text) = ana.post(&state, &path, answers("Port our worker.")).await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert_eq!(code_of(&text), "seller_not_selling", "{text}");
    listings::set_paused(&mut conn, &handle, false)
        .await
        .unwrap();
    listings::set_trial(&mut conn, &handle, None).await.unwrap();
    let (status, _, text) = ana.post(&state, &path, answers("Port our worker.")).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{text}");

    assert_eq!(
        events(&state, &handle).await,
        Vec::<String>::new(),
        "a refused application is no application"
    );
    // The control: the same answers are taken once the seller offers a trial again.
    listings::set_trial(&mut conn, &handle, Some(4))
        .await
        .unwrap();
    drop(conn);
    applied(&state, &ana, &handle).await;
}

// ── deciding ─────────────────────────────────────────────────────────────────

#[tokio::test]
async fn a_seller_approves_one_person_of_a_company_and_is_answered_the_same_twice() {
    let Some(state) = state().await else { return };
    let (seller, handle) = solo(&state).await;
    let domain = format!("{}.example", unique("acme"));
    let ana = person(&state, &format!("ana@{domain}")).await;
    let bo = person(&state, &format!("bo@{domain}")).await;
    let first = applied(&state, &ana, &handle).await;
    let second = applied(&state, &bo, &handle).await;
    let decide = |application: &Value| {
        format!(
            "/v1/sellers/{handle}/trial-applications/{}/decision",
            id(application)
        )
    };

    for body in [
        json!({ "decision": "maybe" }),
        json!({ "decision": "approve", "reason": "Welcome." }),
        json!({ "decision": "decline", "override_free_mail": true }),
        json!({ "decision": "decline", "reason": "x".repeat(501) }),
        // There is no start to pick after a queue.
        json!({ "decision": "approve", "scheduled_start": "2030-01-01T10:00:00Z" }),
    ] {
        let (status, _, text) = seller.post(&state, &decide(&first), body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    }

    let yes = json!({ "decision": "approve" });
    let (status, approved, text) = seller.post(&state, &decide(&first), yes.clone()).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(approved["status"], "approved");
    assert_eq!(
        approved["fee"],
        json!({ "amount_minor": 900, "currency": "USD" })
    );
    assert_eq!(approved["start_basis"], "queue");
    assert_eq!(approved["decided_by"], "console");
    assert!(approved["pay_by"].is_string(), "{approved}");
    let (status, again, text) = seller.post(&state, &decide(&first), yes.clone()).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(again, approved);

    let (status, _, text) = seller.post(&state, &decide(&second), yes).await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert_eq!(code_of(&text), "company_has_trial", "{text}");
    assert!(text.contains(&domain), "{text}");

    let no = json!({ "decision": "decline", "reason": "Your colleague has one." });
    let (status, _, text) = seller.post(&state, &decide(&first), no.clone()).await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert_eq!(code_of(&text), "already_decided", "{text}");
    let (status, declined, text) = seller.post(&state, &decide(&second), no).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(declined["decline_reason"], "Your colleague has one.");
    assert_eq!(
        events(&state, &handle).await,
        vec![
            "trial.applied",
            "trial.applied",
            "trial.approved",
            "trial.declined"
        ]
    );

    let list = format!("/v1/sellers/{handle}/trial-applications?status=approved");
    let (_, page, _) = seller.get(&state, &list).await;
    assert_eq!(page["applications"].as_array().unwrap().len(), 1, "{page}");
    let bad = format!("/v1/sellers/{handle}/trial-applications?status=won");
    let (status, _, text) = seller.get(&state, &bad).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
}

// ── a workspace's accounts ───────────────────────────────────────────────────

/// A workspace with one account that starts trials in operator windows.
struct Provider {
    owner: Person,
    workspace: String,
    handle: String,
    account: String,
}

async fn provider(state: &AppState) -> Provider {
    let owner = person(state, &work_email("owner")).await;
    let handle = unique("lead");
    let now = OffsetDateTime::now_utc();
    let mut conn = pool(state).acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    let workspace = workspace::create_workspace(
        &mut tx,
        &owner.account,
        "Trials test",
        state.money_scope.platform_entity.as_str(),
        "test-terms",
        now,
    )
    .await
    .expect("a workspace")
    .id;
    let account =
        workspace::create_owned_account(&mut tx, &workspace, &handle, "agent", &handle, now)
            .await
            .expect("an account");
    tx.commit().await.expect("commit");
    drop(conn);
    offer(state, &handle, StartRule::OperatorSlots).await;
    Provider {
        owner,
        workspace,
        handle,
        account,
    }
}

impl Provider {
    async fn credential(&self, state: &AppState, scopes: &[Scope]) -> String {
        let mut conn = pool(state).acquire().await.expect("a connection");
        let issued = workspace::mint_credential(
            &mut conn,
            &self.workspace,
            "trials test",
            scopes,
            &self.owner.account.id,
            OffsetDateTime::now_utc(),
        )
        .await
        .expect("a credential");
        format!("Bearer {}", issued.raw)
    }

    async fn windows(&self, state: &AppState, windows: &[(OffsetDateTime, OffsetDateTime)]) {
        let windows: Vec<Value> = windows
            .iter()
            .map(|(start, end)| json!({ "start": rfc(*start), "end": rfc(*end), "capacity": 1 }))
            .collect();
        let path = format!(
            "/v1/seller-workspace/accounts/{}/availability",
            self.account
        );
        let (status, _, text) = self
            .owner
            .put(state, &path, json!({ "windows": windows }))
            .await;
        assert_eq!(status, StatusCode::OK, "{text}");
    }
}

fn rfc(at: OffsetDateTime) -> String {
    at.format(&Rfc3339).unwrap()
}

/// The next whole minute, which operator windows are aligned to.
fn minute() -> OffsetDateTime {
    OffsetDateTime::now_utc()
        .replace_second(0)
        .unwrap()
        .replace_nanosecond(0)
        .unwrap()
}

async fn starts_at(state: &AppState, handle: &str) -> Value {
    let path = format!("/v1/sellers/{handle}/trial");
    let (status, terms, text) = send(state, "GET", &path, None, None).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(terms["start_basis"], "operator_slot");
    terms["starts_at"].clone()
}

#[tokio::test]
async fn an_approval_holds_the_window_it_starts_in() {
    let Some(state) = state().await else { return };
    let provider = provider(&state).await;
    let handle = provider.handle.as_str();
    let bearer = provider.credential(&state, &[Scope::TrialDecide]).await;
    let decide = async |application: &Value, body: Value| {
        let path = format!(
            "/v1/seller-workspace/trial-applications/{}/decision",
            id(application)
        );
        let credential = Some(("authorization", bearer.as_str()));
        send(&state, "POST", &path, credential, Some(body)).await
    };
    let ana = person(&state, &work_email("ana")).await;
    let bo = person(&state, &work_email("bo")).await;

    // No window yet: the form says so, the application is taken, and there is nothing to approve on.
    assert_eq!(starts_at(&state, handle).await, Value::Null);
    let first = applied(&state, &ana, handle).await;
    assert_eq!(first["proposed_start"], Value::Null);
    let (status, _, text) = decide(&first, json!({ "decision": "approve" })).await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert_eq!(code_of(&text), "no_start", "{text}");

    let (soon, later) = (
        minute() + Duration::hours(3),
        minute() + Duration::hours(100),
    );
    provider
        .windows(
            &state,
            &[
                (soon, soon + Duration::hours(1)),
                (later, later + Duration::hours(4)),
            ],
        )
        .await;
    assert_eq!(starts_at(&state, handle).await, json!(rfc(soon)));
    let second = applied(&state, &bo, handle).await;
    assert_eq!(second["proposed_start"], json!(rfc(soon)));

    let (status, approved, text) = decide(&first, json!({ "decision": "approve" })).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(approved["scheduled_start"], json!(rfc(soon)));
    assert_eq!(approved["start_basis"], "operator_slot");
    assert_eq!(approved["decided_by"], "workspace_api");
    assert_eq!(
        approved["pay_by"],
        json!(rfc(soon + Duration::hours(1))),
        "the window closes long before 48 hours pass, and the hold is worth nothing after it"
    );
    // The window is taken: the market and the form both move on to the next one.
    assert_eq!(starts_at(&state, handle).await, json!(rfc(later)));

    let picked = |at: OffsetDateTime| json!({ "decision": "approve", "scheduled_start": rfc(at) });
    for taken in [
        soon,
        soon - Duration::hours(1),
        minute() - Duration::hours(1),
    ] {
        let (status, _, text) = decide(&second, picked(taken)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{text}");
        assert_eq!(code_of(&text), "start_not_free", "{text}");
    }
    let wanted = later + Duration::hours(2);
    let (status, approved, text) = decide(&second, picked(wanted)).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(approved["scheduled_start"], json!(rfc(wanted)));
    assert_eq!(starts_at(&state, handle).await, Value::Null);

    // The same decision again holds nothing twice.
    let (status, again, text) = decide(&second, picked(wanted)).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(again, approved);
    let held: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM p_auction.operator_hold
          WHERE seller = $1 AND holder_kind = 'trial' AND state = 'held'",
    )
    .bind(handle)
    .fetch_one(pool(&state))
    .await
    .unwrap();
    assert_eq!(held, 2);
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workspace_audit WHERE workspace_id = $1 AND action = 'trial.decide'",
    )
    .bind(&provider.workspace)
    .fetch_one(pool(&state))
    .await
    .unwrap();
    assert_eq!(audited, 2, "one row per decision, none for the repeat");
}

#[tokio::test]
async fn a_workspaces_applications_are_for_its_owners_and_the_trial_scope() {
    let Some(state) = state().await else { return };
    let provider = provider(&state).await;
    let other = self::provider(&state).await;
    let ana = person(&state, &work_email("ana")).await;
    let sent = applied(&state, &ana, &provider.handle).await;
    let list = "/v1/seller-workspace/trial-applications";
    let decision = format!("{list}/{}/decision", id(&sent));
    let no = || Some(json!({ "decision": "decline" }));

    // Scope: a credential minted for listings reads and decides nothing here.
    let narrow = provider.credential(&state, &[Scope::ListingWrite]).await;
    let narrow = Some(("authorization", narrow.as_str()));
    for (method, path, body) in [("GET", list, None), ("POST", decision.as_str(), no())] {
        let (status, _, text) = send(&state, method, path, narrow, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
        assert_eq!(code_of(&text), "missing_scope", "{text}");
    }

    // Role: a member of the workspace reads its listings, not its applicants.
    let member = person(&state, &work_email("member")).await;
    let now = OffsetDateTime::now_utc();
    let mut conn = pool(&state).acquire().await.unwrap();
    workspace::put_member(
        &mut conn,
        &provider.workspace,
        &member.account,
        Role::Member,
        &provider.owner.account.id,
        now,
    )
    .await
    .unwrap();
    workspace::accept_invitation(&mut conn, &provider.workspace, &member.account.id, now)
        .await
        .unwrap();
    drop(conn);
    let (status, _, text) = member.get(&state, list).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    let (status, _, text) = member
        .post(&state, &decision, json!({ "decision": "decline" }))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    // And nobody of the workspace can be its customer.
    let apply = format!("/v1/sellers/{}/trial-applications", provider.handle);
    for insider in [&member, &provider.owner] {
        let (status, _, text) = insider.post(&state, &apply, answers("Ours.")).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
        assert_eq!(code_of(&text), "own_trial", "{text}");
    }

    // Tenancy: another workspace sees an empty list and no such application.
    let foreign = other.credential(&state, &[Scope::TrialDecide]).await;
    let foreign = Some(("authorization", foreign.as_str()));
    let (status, page, text) = send(&state, "GET", list, foreign, None).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(page["applications"], json!([]));
    let (status, _, text) = send(&state, "POST", &decision, foreign, no()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{text}");

    // The control: the owner reads it and declines it, and it was open until now.
    let (status, page, text) = provider.owner.get(&state, list).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(page["applications"][0]["status"], "applied", "{page}");
    let (status, declined, text) = provider
        .owner
        .post(&state, &decision, json!({ "decision": "decline" }))
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(declined["decided_by"], "console");
}

#[tokio::test]
async fn a_free_mail_applicant_is_approved_only_when_the_seller_says_so() {
    let Some(state) = state().await else { return };
    let (seller, handle) = solo(&state).await;
    let ana = person(&state, &format!("{}@gmail.com", unique("ana"))).await;
    let sent = applied(&state, &ana, &handle).await;
    assert_eq!(sent["free_mail"], true);
    let path = format!(
        "/v1/sellers/{handle}/trial-applications/{}/decision",
        id(&sent)
    );
    let (status, _, text) = seller
        .post(&state, &path, json!({ "decision": "approve" }))
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert_eq!(code_of(&text), "free_mail_address", "{text}");
    let (status, approved, text) = seller
        .post(
            &state,
            &path,
            json!({ "decision": "approve", "override_free_mail": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(approved["status"], "approved");
}

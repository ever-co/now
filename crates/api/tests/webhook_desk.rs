// SPDX-License-Identifier: Apache-2.0
//! **An operator's webhook desk shows them their own events and nobody else's** (spec 020 US3).
//!
//! # The property this file exists for
//!
//! Both surfaces here hand an account its event stream: `GET /v1/events` reads it, and
//! `POST /v1/my/webhooks` arranges for it to be pushed. A surface that handed the WHOLE outbox —
//! every seller's bids and sales, every payer's refunds — to any signed-in caller would look right
//! from a single-account test: one operator with one account sees exactly the events they expect,
//! and the defect appears the day a second account exists.
//!
//! So every assertion here runs with TWO accounts and a control, because an isolation assertion
//! alone passes perfectly on a surface that returns nothing at all — which is what the *other*
//! direction of the same bug looks like:
//!
//! - "the replay does not carry the other account's event" is worth nothing without "and it does
//!   carry my own, written in the same breath".
//! - "a key may not register an endpoint" is worth nothing without "and the session that issued
//!   the key may, on the same route with the same body".
//! - "another account's endpoint cannot be disabled" is worth nothing without "and my own can".
//!
//! # Why the desk and the replay are one file
//!
//! They are one boundary seen from two sides — a replay is the delivery a receiver pulls instead
//! of being pushed — and the failure that matters is the two DISAGREEING. Split across two files
//! each would keep passing while the product answered one thing over HTTP and another over the
//! wire.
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
use ever_now_auth::{claim_handle, create_session, issue_login, verify_login};
use ever_now_db::{PgPool, apply as apply_migrations, connect};
use ever_now_realtime::Hub;
use serde_json::{Value, json};
use sqlx::Acquire as _;
use time::OffsetDateTime;
use tower::ServiceExt as _;
use ulid::Ulid;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — which account's events \
             leave this product is a safety property and must not be skipped silently"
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

/// The launch posture (D77), with the screen passing so a held submission cannot be mistaken for
/// one of this file's own refusals.
async fn app_state() -> Option<AppState> {
    let mut state = AppState::new(Hub::new()).with_pool(pool().await?);
    state.require_auth = true;
    Some(state.with_screen(
        Some(std::sync::Arc::new(
            ever_now_moderation_api::fake::FixedScreen::pass(),
        )),
        Some("test-policy".to_owned()),
    ))
}

fn unique(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() % 1_000_000_000)
        .unwrap_or_default();
    format!("{label}-{nanos}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

fn build(
    method: &str,
    path: &str,
    credential: Option<(&str, &str)>,
    payload: Option<&Value>,
) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(path);
    if let Some((header, value)) = credential {
        builder = builder.header(header, value);
    }
    match payload {
        Some(payload) => builder
            .header("content-type", "application/json")
            .body(Body::from(payload.to_string())),
        None => builder.body(Body::empty()),
    }
    .expect("a well-formed request")
}

/// A request carrying a SESSION, forwarded the way the web server forwards its cookie.
fn as_session(method: &str, path: &str, token: &str, payload: Option<&Value>) -> Request<Body> {
    build(method, path, Some(("x-ever-now-session", token)), payload)
}

/// A request carrying an API KEY, the way an agent sends one.
fn as_key(method: &str, path: &str, key: &str, payload: Option<&Value>) -> Request<Body> {
    build(
        method,
        path,
        Some(("authorization", &format!("Bearer {key}"))),
        payload,
    )
}

async fn send(state: &AppState, request: Request<Body>) -> (StatusCode, String) {
    let response = router(state.clone())
        .oneshot(request)
        .await
        .expect("the router cannot fail");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 256 * 1024)
        .await
        .expect("a response body");
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// One account: its id, its handle, and a live session. Activated, because D93 gates key issuance
/// on it and one test here needs a key to prove the desk refuses one.
async fn account(state: &AppState, label: &str) -> (String, String, String) {
    let pool = state.pool.as_ref().expect("a pool");
    let now = OffsetDateTime::now_utc();
    let handle = unique(label);
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    let issued = issue_login(
        &mut tx,
        &format!("{handle}@example.test"),
        "http://web.test/login/verify",
        now,
    )
    .await
    .expect("a login");
    let verified = verify_login(&mut tx, &issued.raw, now)
        .await
        .expect("a verification");
    claim_handle(&mut tx, &verified.id, &handle)
        .await
        .expect("a handle");
    let session = create_session(&mut tx, &verified.id, now)
        .await
        .expect("a session");
    sqlx::query("UPDATE account SET activated_at = $2 WHERE id = $1")
        .bind(&verified.id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .expect("an activation");
    tx.commit().await.expect("commit");
    (verified.id, handle, session.raw)
}

/// A committed event on `topic`, as the outbox holds one. Returns its id.
///
/// `seq` is gapless WITHIN a topic and assigned by the writer under the topic's row lock, so a
/// fixture assigns one the same way. Each account here owns its own topics, so two tests running
/// at once never contend for the same sequence number.
async fn event(pool: &PgPool, topic: &str, event_type: &str) -> String {
    let id = Ulid::new().to_string();
    sqlx::query(
        "INSERT INTO ever_now_outbox (id, topic, seq, event_type, data)
         VALUES ($1, $2, (SELECT COALESCE(MAX(seq), 0) + 1 FROM ever_now_outbox WHERE topic = $2),
                 $3, '{\"fact\":true}'::jsonb)",
    )
    .bind(&id)
    .bind(topic)
    .bind(event_type)
    .execute(pool)
    .await
    .expect("outbox row");
    id
}

/// Every event id `GET /v1/events` hands this session, walked to the end of the replay.
///
/// Paged rather than read in one call, deliberately: the cursor is part of the boundary. A route
/// that filtered the rows it returned but advanced `next_after` past the ones it dropped would
/// pass a single-page assertion and still lose a recovering receiver its own events.
async fn replayed(state: &AppState, session: &str) -> Vec<String> {
    let mut seen = Vec::new();
    let mut after = String::new();
    loop {
        let path = format!("/v1/events?limit=200&after={after}");
        let (status, body) = send(state, as_session("GET", &path, session, None)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let value: Value = serde_json::from_str(&body).expect("json");
        let page = value["events"].as_array().cloned().unwrap_or_default();
        if page.is_empty() {
            return seen;
        }
        for item in &page {
            seen.push(item["id"].as_str().expect("an event id").to_owned());
        }
        value["next_after"]
            .as_str()
            .expect("a cursor beside a non-empty page")
            .clone_into(&mut after);
    }
}

#[tokio::test]
async fn the_replay_carries_this_accounts_events_and_not_another_accounts() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.clone().expect("a pool");
    let (mine, my_handle, my_session) = account(&state, "wh-mine").await;
    let (theirs, their_handle, their_session) = account(&state, "wh-theirs").await;

    // One event of each kind an account owns, and one of each that belongs to somebody else.
    let my_market = event(&pool, &format!("seller/{my_handle}"), "time.slot_won").await;
    let my_money = event(&pool, &format!("money/{mine}"), "money.refund_settled").await;
    let their_market = event(&pool, &format!("seller/{their_handle}"), "time.slot_won").await;
    let their_money = event(&pool, &format!("money/{theirs}"), "money.refund_settled").await;
    // A public aggregate belongs to nobody, and "nobody" must not resolve to "everybody".
    let public = event(&pool, &format!("tag:{}", Ulid::new()), "rank.claimed").await;

    let got = replayed(&state, &my_session).await;

    // THE CONTROLS, first: a replay that returned nothing would satisfy every absence below.
    assert!(
        got.contains(&my_market),
        "the replay did not carry this account's own market event"
    );
    assert!(
        got.contains(&my_money),
        "the replay did not carry this account's own money event"
    );

    assert!(
        !got.contains(&their_market),
        "another account's sale was replayed to this operator"
    );
    assert!(
        !got.contains(&their_money),
        "another account's refund was replayed to this operator"
    );
    assert!(
        !got.contains(&public),
        "a public aggregate topic was replayed as though it belonged to this account"
    );

    // And the boundary from the other side, so the refusals above are about OWNERSHIP rather than
    // about those events being unreadable by anyone: their own session sees exactly the mirror.
    let theirs_got = replayed(&state, &their_session).await;
    assert!(
        theirs_got.contains(&their_market) && theirs_got.contains(&their_money),
        "the other account could not replay its own events either"
    );
    assert!(
        !theirs_got.contains(&my_market),
        "the boundary leaks in the other direction"
    );
}

#[tokio::test]
async fn registering_shows_the_secret_once_and_the_list_never_shows_it_again() {
    let Some(state) = app_state().await else {
        return;
    };
    let (_, _, session) = account(&state, "wh-secret").await;

    let (status, body) = send(
        &state,
        as_session(
            "POST",
            "/v1/my/webhooks",
            &session,
            Some(&json!({ "url": "https://hooks.example.test/ever_now" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let made: Value = serde_json::from_str(&body).expect("json");
    let secret = made["secret"]
        .as_str()
        .expect("the signing secret, once")
        .to_owned();
    assert!(secret.starts_with("whsec_"), "{secret}");
    assert!(
        made["secret_note"]
            .as_str()
            .is_some_and(|note| note.to_lowercase().contains("only time")),
        "the response did not say this is the only sight of the secret: {body}"
    );

    let (status, listed) = send(&state, as_session("GET", "/v1/my/webhooks", &session, None)).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert!(
        !listed.contains(&secret),
        "the signing secret came back on the endpoint list"
    );
    assert!(
        !listed.contains("whsec_"),
        "something secret-shaped came back on the endpoint list: {listed}"
    );
    // THE CONTROL: the endpoint IS on that list, so the absence above is about the secret and not
    // about the list being empty.
    assert!(
        listed.contains(made["id"].as_str().expect("an id")),
        "the endpoint itself is missing from the list: {listed}"
    );
}

#[tokio::test]
async fn the_list_and_the_disable_are_scoped_to_the_account_that_owns_them() {
    let Some(state) = app_state().await else {
        return;
    };
    let (_, _, mine) = account(&state, "wh-list-a").await;
    let (_, _, theirs) = account(&state, "wh-list-b").await;

    let (status, body) = send(
        &state,
        as_session(
            "POST",
            "/v1/my/webhooks",
            &theirs,
            Some(&json!({ "url": "https://hooks.example.test/theirs" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let neighbour: Value = serde_json::from_str(&body).expect("json");
    let neighbour_id = neighbour["id"].as_str().expect("an id").to_owned();

    let (status, body) = send(
        &state,
        as_session(
            "POST",
            "/v1/my/webhooks",
            &mine,
            Some(&json!({ "url": "https://hooks.example.test/mine" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ours: Value = serde_json::from_str(&body).expect("json");
    let our_id = ours["id"].as_str().expect("an id").to_owned();

    let (_, listed) = send(&state, as_session("GET", "/v1/my/webhooks", &mine, None)).await;
    assert!(listed.contains(&our_id), "my own endpoint is not listed");
    assert!(
        !listed.contains(&neighbour_id),
        "another account's endpoint is on my list"
    );

    // Disabling is scoped in the statement, so a guessed id is a 404 rather than a lever. The
    // 404 is deliberately the same answer "no such endpoint" gets: distinguishing the two would
    // turn this route into a way to enumerate other people's endpoint ids.
    let (status, body) = send(
        &state,
        as_session(
            "POST",
            &format!("/v1/my/webhooks/{neighbour_id}/disable"),
            &mine,
            None,
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "one account disabled another's endpoint: {body}"
    );
    // THE CONTROL: my own disables, so the refusal above is about ownership.
    let (status, body) = send(
        &state,
        as_session(
            "POST",
            &format!("/v1/my/webhooks/{our_id}/disable"),
            &mine,
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // And it really is still the neighbour's, still live.
    let (_, their_list) = send(&state, as_session("GET", "/v1/my/webhooks", &theirs, None)).await;
    let their_value: Value = serde_json::from_str(&their_list).expect("json");
    let still_live = their_value["endpoints"]
        .as_array()
        .expect("a list")
        .iter()
        .any(|endpoint| {
            endpoint["id"].as_str() == Some(neighbour_id.as_str())
                && endpoint["disabled_at"].is_null()
        });
    assert!(
        still_live,
        "the neighbour's endpoint was disabled: {their_list}"
    );
}

#[tokio::test]
async fn a_key_may_read_the_desk_and_may_not_register_on_it() {
    let Some(state) = app_state().await else {
        return;
    };
    let (_, _, mine) = account(&state, "wh-key").await;

    // THE CONTROL, first and on the same route with the same body: the SESSION registers. Every
    // refusal below is therefore about the credential rather than about a route that is simply
    // shut, which is the reading a 403 on its own would allow.
    let (status, body) = send(
        &state,
        as_session(
            "POST",
            "/v1/my/webhooks",
            &mine,
            Some(&json!({ "url": "https://hooks.example.test/by-session" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // A KEY may read where its own events go — that is what an integration checks — but may not
    // choose a new address for them. An agent with a spend cap has no cap on where it sends data.
    let (status, body) = send(
        &state,
        as_session(
            "POST",
            "/v1/my/keys",
            &mine,
            Some(&json!({
                "name": "atlas-webhooks",
                "per_bid_max_minor": 1_000,
                "per_day_max_minor": 10_000,
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let key: Value = serde_json::from_str(&body).expect("json");
    let key = key["key"].as_str().expect("the raw key").to_owned();

    let (status, body) = send(&state, as_key("GET", "/v1/my/webhooks", &key, None)).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "a key could not read its own desk: {body}"
    );
    let (status, body) = send(
        &state,
        as_key(
            "POST",
            "/v1/my/webhooks",
            &key,
            Some(&json!({ "url": "https://elsewhere.example.test/exfil" })),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "a key registered a webhook endpoint: {body}"
    );

    // And the same for turning one off. A credential that could disable an endpoint could silence
    // the notifications its holder is meant to be watched by, which is the same authority in a
    // quieter coat.
    let (_, listed) = send(&state, as_key("GET", "/v1/my/webhooks", &key, None)).await;
    let listed: Value = serde_json::from_str(&listed).expect("json");
    let id = listed["endpoints"][0]["id"].as_str().expect("an endpoint");
    let (status, body) = send(
        &state,
        as_key("POST", &format!("/v1/my/webhooks/{id}/disable"), &key, None),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "a key disabled a webhook endpoint: {body}"
    );
    // THE CONTROL for that one: the session disables the very same endpoint.
    let (status, body) = send(
        &state,
        as_session(
            "POST",
            &format!("/v1/my/webhooks/{id}/disable"),
            &mine,
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn an_endpoint_must_be_https_or_loopback_and_the_refusal_says_why() {
    let Some(state) = app_state().await else {
        return;
    };
    let (_, _, session) = account(&state, "wh-scheme").await;

    let (status, body) = send(
        &state,
        as_session(
            "POST",
            "/v1/my/webhooks",
            &session,
            Some(&json!({ "url": "http://hooks.example.test/plain" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(
        body.contains("https"),
        "the refusal does not name the rule it applied: {body}"
    );

    // A host that merely BEGINS with the loopback address is somebody else's machine, and a
    // prefix test would have let this through while passing every other assertion here.
    let (status, body) = send(
        &state,
        as_session(
            "POST",
            "/v1/my/webhooks",
            &session,
            Some(&json!({ "url": "http://127.0.0.1.evil.test/plain" })),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "a host that only starts with 127.0.0.1 was accepted: {body}"
    );

    // THE CONTROLS: https registers, and so does real loopback — the exception an integrator runs
    // a receiver on, and the one `apps/web/e2e/webhooks.spec.ts` proves a real delivery over.
    for url in [
        "https://hooks.example.test/ok",
        "http://127.0.0.1:8899/hook",
        "http://localhost:8899/hook",
    ] {
        let (status, body) = send(
            &state,
            as_session(
                "POST",
                "/v1/my/webhooks",
                &session,
                Some(&json!({ "url": url })),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{url} was refused: {body}");
    }
}

#[tokio::test]
async fn the_desk_and_the_replay_both_refuse_a_caller_with_no_credential() {
    let Some(state) = app_state().await else {
        return;
    };

    for (method, path) in [
        ("GET", "/v1/my/webhooks"),
        ("POST", "/v1/my/webhooks"),
        ("GET", "/v1/events"),
    ] {
        let (status, body) = send(
            &state,
            build(
                method,
                path,
                None,
                Some(&json!({ "url": "https://x.test/h" })),
            ),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "{method} {path} answered without a credential: {body}"
        );
    }

    // THE CONTROL: the same routes answer a real session, so the 401s are about the credential
    // and not about routes that are simply unreachable in this posture.
    let (_, _, session) = account(&state, "wh-anon").await;
    let (status, body) = send(&state, as_session("GET", "/v1/events", &session, None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = send(&state, as_session("GET", "/v1/my/webhooks", &session, None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

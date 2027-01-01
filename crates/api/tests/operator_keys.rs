// SPDX-License-Identifier: Apache-2.0
//! **A key must never be able to widen itself** (D4, D96 §2).
//!
//! Without the operator credential, the only credential Ever Now could issue would be a magic-link
//! session — the widest authority the product has — and an operator wiring an agent up would have
//! exactly one thing to hand it: the key that can also change where their money goes. This file
//! is what makes the narrower shape a property of the server rather than a paragraph on a docs
//! page.
//!
//! Every absence assertion here carries its control, because that is the only way an absence
//! assertion means anything:
//!
//! - "a key is refused on the profile save" is worth nothing without "and the session that issued
//!   it is accepted on the same route with the same body" — otherwise a route that refused
//!   *everybody* would pass.
//! - "a key over its cap is refused" is worth nothing without "and the same key under its cap is
//!   accepted" — otherwise a cap of zero would pass.
//! - "a session is uncapped" is worth nothing without a capped key being refused at the same
//!   amount on the same lane.
//!
//! These require Postgres and skip without `DATABASE_URL`, exactly like every other integration
//! test in this directory.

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

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        // The same guard `agent_access.rs` carries, and for a stronger reason: a suite that
        // skipped silently would report green on a machine where the "a key cannot widen itself"
        // assertions never ran at all, and silence is indistinguishable from proof.
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — the credential              asymmetry is a safety property and must not be skipped silently"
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

/// A seller with a handle, a live session, and — because D93 gates credential issuance on it — an
/// activation stamp.
async fn activated_seller(state: &AppState, label: &str) -> (String, String) {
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
    let account = verify_login(&mut tx, &issued.raw, now)
        .await
        .expect("a verification");
    claim_handle(&mut tx, &account.id, &handle)
        .await
        .expect("a handle");
    let session = create_session(&mut tx, &account.id, now)
        .await
        .expect("a session");
    sqlx::query("UPDATE account SET activated_at = $2 WHERE id = $1")
        .bind(&account.id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .expect("an activation");
    tx.commit().await.expect("commit");
    (handle, session.raw)
}

/// Issues a key over the real route, and returns its raw value.
async fn issue_key(state: &AppState, session: &str, per_bid: i64, per_day: i64) -> String {
    let (status, body) = send(
        state,
        as_session(
            "POST",
            "/v1/my/keys",
            session,
            Some(&json!({
                "name": "atlas-test",
                "per_bid_max_minor": per_bid,
                "per_day_max_minor": per_day,
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let value: Value = serde_json::from_str(&body).expect("json");
    value["key"].as_str().expect("the raw key, once").to_owned()
}

/// A bid body. The `bidder` field is inert on an authenticated lane — `place_bid` bids as the
/// credential's account ULID no matter what the body claims — and it is spelled out here so that
/// staying inert stays visible rather than assumed.
fn bid(amount_minor: i64, currency: &str, label: &str) -> Value {
    json!({
        "bidder": "ignored",
        "amount_minor": amount_minor,
        "currency": currency,
        "idempotency_key": unique(label),
    })
}

/// The same, with the caps set in a NAMED currency.
///
/// D72 §2.4 amended: settlement is USD-only at launch, and the schema carries a currency beside
/// every stored amount from the first migration — *"settling only in USD today must not become a
/// schema that can only express USD"*. A key capped in something else is therefore a row the
/// product can hold and a purchase the product must refuse, which is the pair
/// `cap_currency_mismatch` exists to name.
async fn issue_key_in(
    state: &AppState,
    session: &str,
    per_bid: i64,
    per_day: i64,
    currency: &str,
) -> String {
    let (status, body) = send(
        state,
        as_session(
            "POST",
            "/v1/my/keys",
            session,
            Some(&json!({
                "name": format!("atlas-test-{currency}"),
                "per_bid_max_minor": per_bid,
                "per_day_max_minor": per_day,
                "currency": currency,
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let value: Value = serde_json::from_str(&body).expect("json");
    value["key"].as_str().expect("the raw key, once").to_owned()
}

#[tokio::test]
async fn a_key_cannot_widen_itself_and_the_session_that_issued_it_can() {
    let Some(state) = app_state().await else {
        return;
    };
    let (_handle, session) = activated_seller(&state, "widen").await;
    let key = issue_key(&state, &session, 5_000, 20_000).await;

    // The four routes that would let a credential widen its own reach — the identity declaration,
    // the payout destination, the credential desk itself, and the handle the account trades under.
    let card = json!({ "display_name": "Atlas", "kind": "agent", "links": [] });
    for (method, path, payload) in [
        ("PUT", "/v1/my/profile", Some(&card)),
        ("GET", "/v1/my/keys", None),
        ("POST", "/v1/my/keys", Some(&card)),
    ] {
        let (status, body) = send(&state, as_key(method, path, &key, payload)).await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "{method} {path} must refuse a key: {body}"
        );
        assert!(
            body.contains("console_only"),
            "{method} {path} must say why: {body}"
        );
    }

    // 🛑 The control, and the whole reason the block above means anything: the SAME body on the
    // SAME route, presented by the session that issued the key, is accepted. Without this a route
    // that refused everybody would pass every assertion above.
    let (status, body) = send(
        &state,
        as_session("PUT", "/v1/my/profile", &session, Some(&card)),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the person may change their own card: {body}"
    );
    let (status, body) = send(&state, as_session("GET", "/v1/my/keys", &session, None)).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the person may list their keys: {body}"
    );
}

/// **Authority is decided before the body is read, and the body still decides everything else.**
///
/// What this pins: if `issue` took `Json<IssueBody>` as an extractor, Axum would run it before the
/// handler's first line, so a key posting a body the type refused would be answered
/// `422 unknown field` — the route telling a caller with no business on it which field names it
/// should have guessed — and the `403 console_only` that IS the console-only asymmetry would be
/// unreachable for exactly the callers most likely to send a wrong body.
///
/// Both controls are here on purpose. Reordering the checks would "fix" the two assertions below
/// just as well by making the route stop validating altogether, and cases 3 and 4 are what tell
/// those two outcomes apart.
#[tokio::test]
async fn authority_on_the_key_desk_is_settled_before_the_body_is_read() {
    let Some(state) = app_state().await else {
        return;
    };
    let (_handle, session) = activated_seller(&state, "precedence").await;
    let key = issue_key(&state, &session, 5_000, 20_000).await;

    // A body that is entirely well formed — this is a key asking for a key a hundred times wider
    // than itself, which is the widening move in its purest form.
    let widened = json!({
        "name": "widened",
        "per_bid_max_minor": 500_000,
        "per_day_max_minor": 5_000_000,
    });
    // A body the type refuses, for the same caller.
    let malformed = json!({ "display_name": "Atlas", "kind": "agent", "links": [] });

    // 0. NO CREDENTIAL AT ALL, malformed body. The widest version of the same rule, and the one
    //    with the largest audience: before the ordering changed, anybody on the internet could
    //    read `IssueBody`'s field list off this route by posting nonsense at it, without ever
    //    holding a credential. Now they are told to sign in, and nothing else.
    let (status, body) = send(&state, build("POST", "/v1/my/keys", None, Some(&malformed))).await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "a caller with no credential is told to sign in, not told about the body: {body}"
    );
    assert!(
        !body.contains("unknown field") && !body.contains("deserialize"),
        "and learns nothing about the shape of the body: {body}"
    );

    // 1. UNAUTHORISED, WELL-FORMED. The refusal names the credential.
    let (status, body) = send(&state, as_key("POST", "/v1/my/keys", &key, Some(&widened))).await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "a key may not issue a wider key: {body}"
    );
    assert!(body.contains("console_only"), "{body}");

    // …and it refused rather than quietly succeeding: the account still holds the one key.
    let (status, listed) = send(&state, as_session("GET", "/v1/my/keys", &session, None)).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let listed: Value = serde_json::from_str(&listed).expect("json");
    assert_eq!(
        listed["keys"].as_array().map(Vec::len),
        Some(1),
        "the refused POST must have issued nothing: {listed}"
    );

    // 2. UNAUTHORISED, MALFORMED. The SAME refusal — and the body is never mentioned. A caller
    //    with no authority on a route must learn that it has none, and must learn nothing else;
    //    field names it could have used are a map of the route drawn for the one caller who is
    //    not allowed to walk it.
    let (status, body) = send(
        &state,
        as_key("POST", "/v1/my/keys", &key, Some(&malformed)),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "the credential decides first, whatever the body says: {body}"
    );
    assert!(body.contains("console_only"), "{body}");
    assert!(
        !body.contains("unknown field") && !body.contains("deserialize"),
        "a refused caller must not be told what the body should have looked like: {body}"
    );

    // 3. 🛑 CONTROL — AUTHORISED, MALFORMED: still `422`, with serde's own words. Without this,
    //    a route that had simply stopped parsing its body would pass 1 and 2 and read as fixed.
    let (status, body) = send(
        &state,
        as_session("POST", "/v1/my/keys", &session, Some(&malformed)),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "the person who may be here still has their body checked: {body}"
    );
    assert!(
        body.contains("unknown field"),
        "and is told exactly what was wrong with it: {body}"
    );

    // 4. 🛑 CONTROL — AUTHORISED, WELL-FORMED: issued. Without this, a route that refused
    //    everybody would pass 1, 2 and 3.
    let (status, body) = send(
        &state,
        as_session("POST", "/v1/my/keys", &session, Some(&widened)),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "the operator may issue the key their agent could not: {body}"
    );
}

/// The same precedence, on the three SIBLING routes that carry the same closed-list rule.
///
/// Doc 07 §2.5's list is the key desk plus four routes, and three of them took a typed body and
/// authorised after it: the payout destination, the profile save that declares the seller kind,
/// and the handle claim. They had the key desk's defect exactly, and silently — no test had ever
/// posted them a body their type refused, so nothing was red. (The avatar already took `Bytes`
/// and authorised first; the link verification carries no body at all.)
#[tokio::test]
async fn the_sibling_console_routes_refuse_a_key_before_reading_its_body() {
    let Some(state) = app_state().await else {
        return;
    };
    let (_handle, session) = activated_seller(&state, "siblings").await;
    let key = issue_key(&state, &session, 5_000, 20_000).await;

    // One body that none of the three types can deserialize — all three carry
    // `deny_unknown_fields`, so this is a `422` to anyone entitled to be told so.
    let nonsense = json!({ "not_a_field_on_any_of_these": true });
    let routes = [
        ("PUT", "/v1/my/profile", "change your profile"),
        ("POST", "/v1/my/payouts/onboard", "start payout onboarding"),
        ("POST", "/v1/handles/claim", "claim a handle"),
    ];

    for (method, path, action) in routes {
        let (status, body) = send(&state, as_key(method, path, &key, Some(&nonsense))).await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "{method} {path} must refuse the CREDENTIAL, not the body: {body}"
        );
        assert!(body.contains("console_only"), "{method} {path}: {body}");
        assert!(
            body.contains(action),
            "{method} {path} must name what it refused: {body}"
        );
        assert!(
            !body.contains("unknown field") && !body.contains("deserialize"),
            "{method} {path} must not describe the body to a caller it refused: {body}"
        );
    }

    // 🛑 The control: the SAME body from the SESSION is still `422` on all three. Without it,
    // three routes that had simply stopped parsing their bodies would pass every assertion
    // above — which is the one wrong way to make this test green.
    for (method, path, _action) in routes {
        let (status, body) =
            send(&state, as_session(method, path, &session, Some(&nonsense))).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{method} {path} still checks the body of a caller who may be here: {body}"
        );
    }
}

#[tokio::test]
async fn a_key_reads_what_it_may_and_sees_its_own_budget() {
    let Some(state) = app_state().await else {
        return;
    };
    let (_handle, session) = activated_seller(&state, "reads").await;
    let key = issue_key(&state, &session, 5_000, 20_000).await;

    // A key is narrower, not crippled: the ordinary authenticated reads work, which is what makes
    // it usable as an agent's credential at all.
    let (status, body) = send(&state, as_key("GET", "/v1/me", &key, None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = send(&state, as_key("GET", "/v1/my/overview", &key, None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // And the one route in the credential desk it may call — because a key that cannot read its own
    // remaining budget can only discover its cap by hitting it.
    let (status, body) = send(&state, as_key("GET", "/v1/my/keys/spend", &key, None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let value: Value = serde_json::from_str(&body).expect("json");
    assert_eq!(value["capped"], json!(true));
    assert_eq!(value["per_bid_max_minor"], json!(5_000));
    assert_eq!(value["per_day_max_minor"], json!(20_000));
    assert_eq!(value["spent_minor"], json!(0));
    assert_eq!(value["remaining_minor"], json!(20_000));

    // The control: the same route under the SESSION says the true thing rather than inventing
    // figures for a person who has no caps.
    let (status, body) = send(
        &state,
        as_session("GET", "/v1/my/keys/spend", &session, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let value: Value = serde_json::from_str(&body).expect("json");
    assert_eq!(value["capped"], json!(false));
    assert!(value.get("per_day_max_minor").is_none(), "{body}");
}

#[tokio::test]
async fn caps_are_required_before_a_credential_is_issued() {
    let Some(state) = app_state().await else {
        return;
    };
    let (_handle, session) = activated_seller(&state, "caps").await;

    // D96 §2 as a type: a POST that omits either cap never reaches the handler. `deny_unknown_fields`
    // plus non-Option fields is the ruling expressed in serde rather than in a validation somebody
    // can forget to call.
    let (status, body) = send(
        &state,
        as_session(
            "POST",
            "/v1/my/keys",
            &session,
            Some(&json!({ "name": "no-caps" })),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "a key with no caps must not be issuable: {body}"
    );

    // A day cap below the per-purchase cap is incoherent rather than merely strict: the first
    // purchase the per-purchase cap allows would already breach the day.
    let (status, body) = send(
        &state,
        as_session(
            "POST",
            "/v1/my/keys",
            &session,
            Some(&json!({
                "name": "incoherent",
                "per_bid_max_minor": 5_000,
                "per_day_max_minor": 1_000,
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // The control: the coherent shape is issued, so the two refusals above are about the caps and
    // not about the route being shut.
    let (status, body) = send(
        &state,
        as_session(
            "POST",
            "/v1/my/keys",
            &session,
            Some(&json!({
                "name": "coherent",
                "per_bid_max_minor": 5_000,
                "per_day_max_minor": 20_000,
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let value: Value = serde_json::from_str(&body).expect("json");
    assert!(
        value["key"]
            .as_str()
            .is_some_and(|raw| raw.starts_with("ever_now_live_")),
        "the raw key is returned once, prefixed: {body}"
    );
}

#[tokio::test]
async fn a_revoked_key_stops_working_and_stays_on_the_list() {
    let Some(state) = app_state().await else {
        return;
    };
    let (_handle, session) = activated_seller(&state, "revoke").await;
    let key = issue_key(&state, &session, 5_000, 20_000).await;

    // The control first: it works before the revoke, so the 401 below is the revoke's doing.
    let (status, body) = send(&state, as_key("GET", "/v1/me", &key, None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) = send(&state, as_session("GET", "/v1/my/keys", &session, None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let listed: Value = serde_json::from_str(&body).expect("json");
    let id = listed["keys"][0]["id"].as_str().expect("an id").to_owned();

    let (status, body) = send(
        &state,
        as_session("POST", &format!("/v1/my/keys/{id}/revoke"), &session, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // A revoked key is unknown, exactly as a dead session is — and a money lane must therefore say
    // 401 rather than quietly demoting the agent to the credential-free lane.
    let (status, body) = send(&state, as_key("GET", "/v1/me", &key, None)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");

    // But the row is still there. Revocation is not a delete: the spend history a revoked key left
    // behind is the record of what the agent did before it was turned off.
    let (status, body) = send(&state, as_session("GET", "/v1/my/keys", &session, None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let listed: Value = serde_json::from_str(&body).expect("json");
    assert_eq!(listed["keys"][0]["id"], json!(id));
    assert!(
        listed["keys"][0]["revoked_at"].is_string(),
        "the revoked row is listed with its date: {body}"
    );
}

/// The operator sees what each of their keys spent: against its daily cap, and in all. One key's
/// spend is not on another's row, and a revoked key keeps its own.
#[tokio::test]
async fn the_list_says_what_each_key_spent() {
    let Some(state) = app_state().await else {
        return;
    };
    let (seller, seller_session) = activated_seller(&state, "spentseller").await;
    let (status, body) = send(
        &state,
        as_session(
            "PUT",
            &format!("/v1/sellers/{seller}/listing"),
            &seller_session,
            Some(&json!({ "block_minutes": 60, "floor_minor": 1_000, "currency": "USD" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    let (_operator, session) = activated_seller(&state, "spentbuyer").await;
    let quiet = issue_key(&state, &session, 2_000, 3_000).await;
    let busy = issue_key(&state, &session, 2_000, 3_000).await;
    let (status, body) = send(
        &state,
        as_key(
            "POST",
            &format!("/v1/sellers/{seller}/bids"),
            &busy,
            Some(&bid(1_500, "USD", "spent")),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let figures = async |session: &str| {
        let (status, body) = send(&state, as_session("GET", "/v1/my/keys", session, None)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let listed: Value = serde_json::from_str(&body).expect("json");
        // Newest first.
        [0, 1].map(|at| {
            let key = &listed["keys"][at];
            (key["spent_minor"].clone(), key["spent_total_minor"].clone())
        })
    };
    let nothing = (json!(0), json!(0));
    assert_eq!(
        figures(&session).await,
        [(json!(1_500), json!(1_500)), nothing.clone()]
    );

    // The list and the key itself read one figure.
    let (status, body) = send(&state, as_key("GET", "/v1/my/keys/spend", &busy, None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let own: Value = serde_json::from_str(&body).expect("json");
    assert_eq!(own["spent_minor"], json!(1_500));
    let (_, body) = send(&state, as_key("GET", "/v1/my/keys/spend", &quiet, None)).await;
    let own: Value = serde_json::from_str(&body).expect("json");
    assert_eq!(own["spent_minor"], json!(0));

    // Two days later it no longer counts toward the day, and is still on the record, also once the
    // key is revoked.
    let pool = state.pool.as_ref().expect("a pool");
    let busy_id = {
        let (_, body) = send(&state, as_session("GET", "/v1/my/keys", &session, None)).await;
        let listed: Value = serde_json::from_str(&body).expect("json");
        listed["keys"][0]["id"].as_str().expect("an id").to_owned()
    };
    sqlx::query(
        "UPDATE api_key_spend SET occurred_at = occurred_at - interval '2 days'
          WHERE api_key_id = $1",
    )
    .bind(&busy_id)
    .execute(pool)
    .await
    .expect("two days pass");
    let (status, body) = send(
        &state,
        as_session(
            "POST",
            &format!("/v1/my/keys/{busy_id}/revoke"),
            &session,
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(figures(&session).await, [(json!(0), json!(1_500)), nothing]);
}

#[tokio::test]
async fn a_key_spends_only_inside_its_caps_and_a_session_is_uncapped() {
    let Some(state) = app_state().await else {
        return;
    };
    // The demo posture: `checkout_required` is off, so the direct bid lane is reachable and this
    // test measures the cap rather than the 402.
    let (seller, seller_session) = activated_seller(&state, "capseller").await;
    let (_buyer, buyer_session) = activated_seller(&state, "capbuyer").await;

    let (status, body) = send(
        &state,
        as_session(
            "PUT",
            &format!("/v1/sellers/{seller}/listing"),
            &seller_session,
            Some(&json!({
                "block_minutes": 60,
                "floor_minor": 1_000,
                "currency": "USD",
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    let key = issue_key(&state, &buyer_session, 2_000, 3_000).await;

    // Over the per-purchase cap.
    let (status, body) = send(
        &state,
        as_key(
            "POST",
            &format!("/v1/sellers/{seller}/bids"),
            &key,
            Some(&bid(2_500, "USD", "over")),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body.contains("cap_exceeded"), "{body}");

    // 🛑 The control: the SAME session that issued that key, on the SAME lane, at the SAME amount,
    // is uncapped. Without it every assertion here would also pass against a lane that was simply
    // broken.
    let (status, body) = send(
        &state,
        as_session(
            "POST",
            &format!("/v1/sellers/{seller}/bids"),
            &buyer_session,
            Some(&bid(2_500, "USD", "uncapped")),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "a person is not capped by a key they issued: {body}"
    );

    // ── the cap's currency, and why the non-USD side is the CAP and not the purchase ──
    //
    // A purchase is refused rather than converted (D72): a cap in one currency cannot bound a
    // spend in another, and inventing a rate to compare them would be worse than refusing. It is
    // not asserted with an EUR *bid*, which would measure the wrong thing: D72 §2.4 settles USD
    // and only USD at launch, so `EUR` in a bid body is refused by `Currency::from_code` at the
    // boundary — `422`, before any key is consulted — and the assertion would read the parser
    // while its name promised the cap.
    //
    // The same ruling's amendment is what makes the real case reachable: *"settling only in USD
    // today must not become a schema that can only express USD"*, so caps are stored with their
    // currency from the first migration. A key capped in a currency this build does not settle is
    // a row it can hold; a purchase in the currency it does settle is then the mismatch, and
    // `check_caps` refuses on currency FIRST, before any arithmetic it could not mean.
    let euro_capped = issue_key_in(&state, &buyer_session, 2_000, 3_000, "EUR").await;
    let (status, body) = send(
        &state,
        as_key(
            "POST",
            &format!("/v1/sellers/{seller}/bids"),
            &euro_capped,
            // 1_500 sits comfortably inside both of that key's caps as a NUMBER, so the only
            // thing that can refuse this bid is the currency — a guard that stopped comparing
            // currencies would let it through rather than refuse it for some other reason.
            Some(&bid(1_500, "USD", "cap-currency")),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "a cap in EUR cannot bound a purchase in USD: {body}"
    );
    assert!(body.contains("cap_currency_mismatch"), "{body}");

    // And the boundary refusal, named for what it actually is:
    // a currency this build does not settle never reaches a cap at all (D72 §2.4). Keeping it
    // means the two refusals stay told apart — one is the parser, one is the operator's limit.
    let (status, body) = send(
        &state,
        as_key(
            "POST",
            &format!("/v1/sellers/{seller}/bids"),
            &key,
            Some(&bid(100, "EUR", "eur")),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "USD is the only settled currency at launch: {body}"
    );
    assert!(body.contains("unknown currency code"), "{body}");
}

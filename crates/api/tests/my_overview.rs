// SPDX-License-Identifier: Apache-2.0
//! The dashboard's one fetch, at the HTTP boundary: who may read it, and who may keep it.
//!
//! `crates/api/src/my.rs` answers *what* the overview says. This file answers the two questions
//! the module cannot answer about itself, because both are properties of the response rather than
//! of the JSON inside it:
//!
//! 1. **Nobody but the session holder reads it** (spec 017 FR-001, CHK011/CHK012). The endpoint
//!    takes no path and no body, so "whose overview" has exactly one source. The test that matters
//!    is therefore not that a stranger is refused — it is that two live sessions, hitting the same
//!    URL at the same moment, receive two different accounts' slots and neither receives the
//!    other's.
//! 2. **No shared cache may keep it** (spec 017 FR-004, CHK013). Every response on `/v1/my` names
//!    an account: its e-mail, its buyers' contact details once settled, its earnings, the prefixes
//!    of the API keys its operator issued. A directive set per handler is one
//!    `GET /v1/my/settings` would carry and the rest would not; a route without it sends none at
//!    all, so `/v1/my/overview` would answer with `x-frame-options` and nothing else. A response
//!    with no `Cache-Control` is not a response that says "do not store me"; it is one that leaves
//!    the decision to whatever sits in front of the process.
//!
//! # Why the cache assertions carry a public control
//!
//! A blanket `no-store` layer over the whole API would pass a test that only looked at `/v1/my`,
//! and it would be a bug: the boards are the market's front page and a CDN keeping them is the
//! point. So every cache test here ends by reading a PUBLIC route and asserting the opposite. A
//! header rule that cannot be shown to stop somewhere is not a rule, it is a default.
//!
//! # Why the fixtures are written with SQL
//!
//! Same reason as `my_sales.rs`, which this file sits beside: the question is what the HTTP
//! surface discloses for a given database state, so the state is set directly and varied one fact
//! at a time.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use ever_now_api::{AppState, router};
use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_api::MigrationSet;
use ever_now_realtime::Hub;
use serde_json::Value;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tower::ServiceExt as _;
use ulid::Ulid;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — the dashboard's \
             account scoping and its cache posture are product surfaces and must not be skipped \
             silently"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    // The same set `my_sales.rs` applies: `/v1/my/overview` is deliberately ONE endpoint, so a
    // missing neighbour is a 503 for the whole dashboard rather than a gap in one panel.
    for (schema, migrations) in [
        ("p_auction", ever_now_plugin_auction::MIGRATIONS),
        ("p_notify", ever_now_plugin_notify::MIGRATIONS),
        ("p_profiles", ever_now_plugin_profiles::MIGRATIONS),
        ("p_ranks", ever_now_plugin_ranks::MIGRATIONS),
        ("p_trials", ever_now_plugin_trials::MIGRATIONS),
    ] {
        apply_migrations(&pool, &MigrationSet { schema, migrations })
            .await
            .expect("plugin migrations");
    }
    Some(pool)
}

fn unique(label: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    format!("{label}-{nanos}-{}", Ulid::new())
}

/// An account, and a live session token for it.
async fn account_with_session(
    conn: &mut PgConnection,
    email: &str,
    handle: Option<&str>,
) -> (String, String) {
    let id = Ulid::new().to_string();
    sqlx::query("INSERT INTO account (id, email, handle) VALUES ($1, $2, $3)")
        .bind(&id)
        .bind(email)
        .bind(handle)
        .execute(&mut *conn)
        .await
        .expect("account insert");
    let token = ever_now_auth::create_session(conn, &id, OffsetDateTime::now_utc())
        .await
        .expect("session");
    (id, token.raw)
}

/// A listing, an open round and one sold slot: `seller` sold an hour to `buyer`.
async fn sale(conn: &mut PgConnection, seller: &str, buyer: &str) -> String {
    sqlx::query(
        "INSERT INTO p_auction.listing (seller, block_nanos, floor_minor, currency)
         VALUES ($1, 3600000000000, 5000, 'USD')",
    )
    .bind(seller)
    .execute(&mut *conn)
    .await
    .expect("listing");
    let round = Ulid::new().to_string();
    sqlx::query(
        "INSERT INTO p_auction.round
             (id, seller, block_nanos, floor_minor, currency, status, opened_at, scheduled_close,
              hard_cap, leader_bidder, leader_amount_minor, leader_charged_minor,
              leader_money_ref, leader_placed_at)
         VALUES ($1, $2, 3600000000000, 5000, 'USD', 'open', now(), now() + interval '1 hour',
                 now() + interval '2 hours', $3, 9000, 9450, 'test-hold', now())",
    )
    .bind(&round)
    .bind(seller)
    .bind(buyer)
    .execute(&mut *conn)
    .await
    .expect("round");
    let slot = Ulid::new().to_string();
    sqlx::query(
        "INSERT INTO p_auction.slot
             (id, seller, round_id, buyer, amount_minor, currency, start_at, end_at, status)
         VALUES ($1, $2, $3, $4, 9000, 'USD', now() + interval '2 hours',
                 now() + interval '3 hours', 'scheduled')",
    )
    .bind(&slot)
    .bind(seller)
    .bind(&round)
    .bind(buyer)
    .execute(&mut *conn)
    .await
    .expect("slot");
    slot
}

fn state(pool: &PgPool) -> AppState {
    AppState::new(Hub::new()).with_pool(pool.clone())
}

/// A request, with an optional bearer session.
fn get(path: &str, token: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder().uri(path);
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    builder.body(Body::empty()).expect("a well-formed request")
}

/// Status, headers-of-interest and body, in one call.
async fn send(state: &AppState, request: Request<Body>) -> (StatusCode, String, String, String) {
    let response = router(state.clone())
        .oneshot(request)
        .await
        .expect("the router cannot fail");
    let status = response.status();
    let header_value = |name: header::HeaderName| {
        response
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_ascii_lowercase()
    };
    let cache = header_value(header::CACHE_CONTROL);
    let vary = header_value(header::VARY);
    let bytes = axum::body::to_bytes(response.into_body(), 512 * 1024)
        .await
        .expect("a response body");
    (
        status,
        cache,
        vary,
        String::from_utf8_lossy(&bytes).into_owned(),
    )
}

/// The dashboard's one fetch, as the account holding `token`.
/// The overview with a raw query string appended — the paged reads.
async fn overview_at(state: &AppState, token: &str, query: &str) -> Value {
    let (status, _cache, _vary, body) =
        send(state, get(&format!("/v1/my/overview?{query}"), Some(token))).await;
    assert_eq!(status, StatusCode::OK, "overview failed: {body}");
    serde_json::from_str(&body).expect("json")
}

/// Percent-encoding for the characters a cursor actually carries.
///
/// `+` is the one that matters: raw in a query string it decodes to a SPACE, which turns a valid
/// RFC3339 offset into a parse failure — and a parse failure is silently the first page, so a test
/// walking the cursor would loop on page one and never notice it had not moved.
fn encode(raw: &str) -> String {
    raw.chars()
        .map(|c| match c {
            ':' => "%3A".to_owned(),
            '+' => "%2B".to_owned(),
            '|' => "%7C".to_owned(),
            ' ' => "%20".to_owned(),
            other => other.to_string(),
        })
        .collect()
}

/// `count` sold slots for one seller, ALL starting at the same instant.
///
/// The worst case for a keyset, not the easy one: with no tie-break beside `start_at` the row
/// order between equal stamps is the planner's choice, so a page boundary landing between two of
/// them repeats a row or drops one.
async fn same_instant_sales(conn: &mut PgConnection, seller: &str, buyer: &str, count: usize) {
    sqlx::query(
        "INSERT INTO p_auction.listing (seller, block_nanos, floor_minor, currency)
         VALUES ($1, 3600000000000, 5000, 'USD')",
    )
    .bind(seller)
    .execute(&mut *conn)
    .await
    .expect("listing");
    let round = Ulid::new().to_string();
    sqlx::query(
        "INSERT INTO p_auction.round
             (id, seller, block_nanos, floor_minor, currency, status, opened_at, scheduled_close,
              hard_cap, leader_bidder, leader_amount_minor, leader_charged_minor,
              leader_money_ref, leader_placed_at)
         VALUES ($1, $2, 3600000000000, 5000, 'USD', 'open', now(), now() + interval '1 hour',
                 now() + interval '2 hours', $3, 9000, 9450, 'test-hold', now())",
    )
    .bind(&round)
    .bind(seller)
    .bind(buyer)
    .execute(&mut *conn)
    .await
    .expect("round");
    for _ in 0..count {
        sqlx::query(
            "INSERT INTO p_auction.slot
                 (id, seller, round_id, buyer, amount_minor, currency, start_at, end_at, status)
             VALUES ($1, $2, $3, $4, 9000, 'USD',
                     timestamptz '2026-09-15T12:00:00Z',
                     timestamptz '2026-09-15T13:00:00Z', 'scheduled')",
        )
        .bind(Ulid::new().to_string())
        .bind(seller)
        .bind(&round)
        .bind(buyer)
        .execute(&mut *conn)
        .await
        .expect("slot");
    }
}

async fn overview(state: &AppState, token: &str) -> Value {
    let (status, _cache, _vary, body) = send(state, get("/v1/my/overview", Some(token))).await;
    assert_eq!(status, StatusCode::OK, "overview failed: {body}");
    serde_json::from_str(&body).expect("json")
}

/// The slot ids in one panel of an overview, in the order the API sent them.
fn slot_ids(overview: &Value, panel: &str) -> Vec<String> {
    overview[panel]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|row| row["id"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// **FR-001: the overview belongs to the session, and two sessions never see each other's slots.**
///
/// The seller sold an hour to the buyer. Three accounts read the same URL in the same process:
///
/// - the SELLER sees the slot under `sales` and nothing under `purchases`;
/// - the BUYER sees the same slot under `purchases` and nothing under `sales`;
/// - a BYSTANDER — a third live session, with a handle of its own so its seller side is really
///   evaluated rather than short-circuited — sees neither.
///
/// The bystander is the control that makes the two absences mean something. Its `sales` panel is
/// an ARRAY, not `null`: the seller branch ran for it, queried its handle, and came back with
/// nothing. Without that assertion an overview that had failed to read the seller side at all
/// would pass this test by returning nothing to everybody.
#[tokio::test]
async fn one_accounts_overview_never_carries_another_accounts_slots() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("a connection");

    let seller_handle = unique("ov-seller").replace('-', "");
    let bystander_handle = unique("ov-other").replace('-', "");
    let (_seller_id, seller_token) = account_with_session(
        &mut conn,
        &unique("ov-seller@example.test"),
        Some(&seller_handle),
    )
    .await;
    let (buyer_id, buyer_token) =
        account_with_session(&mut conn, &unique("ov-buyer@example.test"), None).await;
    let (_bystander_id, bystander_token) = account_with_session(
        &mut conn,
        &unique("ov-bystander@example.test"),
        Some(&bystander_handle),
    )
    .await;

    let slot = sale(&mut conn, &seller_handle, &buyer_id).await;
    let state = state(&pool);

    let seller_view = overview(&state, &seller_token).await;
    assert!(
        slot_ids(&seller_view, "sales").contains(&slot),
        "the seller's own sale is missing from their sales panel"
    );
    assert!(
        !slot_ids(&seller_view, "purchases").contains(&slot),
        "the seller was shown their own sale as something they bought"
    );

    let buyer_view = overview(&state, &buyer_token).await;
    assert!(
        slot_ids(&buyer_view, "purchases").contains(&slot),
        "the buyer's own purchase is missing from their purchases panel"
    );
    // Placed straight on the API: no checkout, so the buyer's row says there is no receipt, and the
    // seller's says nothing about one.
    assert_eq!(
        buyer_view["purchases"][0].get("receipt"),
        Some(&Value::Null)
    );
    assert_eq!(seller_view["sales"][0].get("receipt"), None);
    assert!(
        !slot_ids(&buyer_view, "sales").contains(&slot),
        "the buyer was shown the seller's side of the sale"
    );

    let bystander_view = overview(&state, &bystander_token).await;
    assert!(
        bystander_view["sales"].is_array(),
        "the bystander's seller side never ran — an empty payload would pass this test for the \
         wrong reason"
    );
    assert!(
        !slot_ids(&bystander_view, "sales").contains(&slot),
        "a third account was shown somebody else's sale"
    );
    assert!(
        !slot_ids(&bystander_view, "purchases").contains(&slot),
        "a third account was shown somebody else's purchase"
    );
    // The strongest form of the same claim: the slot id does not occur ANYWHERE in the
    // bystander's payload, in any panel, under any key.
    let bystander_raw = bystander_view.to_string();
    assert!(
        !bystander_raw.contains(&slot),
        "the slot id leaked into a third account's overview outside the two panels"
    );
}

/// **FR-001: no credential, no overview — and the refusal names nobody.**
///
/// A 401 that said "no account for that handle" would be a directory. This asserts the shape of
/// the refusal as well as its status: the body carries neither the e-mail nor the handle of the
/// account that does exist in the same database.
#[tokio::test]
async fn the_overview_refuses_a_request_with_no_session_and_names_nobody() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("a connection");
    let handle = unique("ov-anon").replace('-', "");
    let email = unique("ov-anon@example.test");
    let (_id, token) = account_with_session(&mut conn, &email, Some(&handle)).await;
    let state = state(&pool);

    let (status, _cache, _vary, body) = send(&state, get("/v1/my/overview", None)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "body: {body}");
    assert!(
        !body.contains(&email),
        "the refusal named an account's e-mail"
    );
    assert!(
        !body.contains(&handle),
        "the refusal named an account's handle"
    );

    // A dead credential is refused the same way — and the control that the route is not simply
    // broken: the live session reads it.
    let (dead, _cache, _vary, _body) =
        send(&state, get("/v1/my/overview", Some("not-a-session"))).await;
    assert_eq!(dead, StatusCode::UNAUTHORIZED);
    let (live, _cache, _vary, _body) = send(&state, get("/v1/my/overview", Some(&token))).await;
    assert_eq!(
        live,
        StatusCode::OK,
        "the live session cannot read its own overview"
    );
}

/// **FR-004: nothing on `/v1/my` may be kept by a shared cache — refusals included.**
///
/// Every private route is read twice: once with no credential, once with a live session, because
/// a header set only on the success path is a header absent from exactly the response an
/// unauthenticated crawler is most likely to receive and a CDN most likely to keep.
///
/// The public control at the end is the half that makes this a rule rather than a blanket: the
/// boards are the market's front page, and `no-store` on them would be a performance bug wearing
/// a privacy fix.
#[tokio::test]
async fn the_private_surface_is_never_stored_by_a_shared_cache() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("a connection");
    let handle = unique("ov-cache").replace('-', "");
    let (_id, token) =
        account_with_session(&mut conn, &unique("ov-cache@example.test"), Some(&handle)).await;
    let state = state(&pool);

    // Every GET on the private surface. The writes are the same layer by construction — they are
    // routed through the same `Router` — and a POST that mutated on a probe would be a worse test
    // than the one it replaced.
    for path in [
        "/v1/my/overview",
        "/v1/my/settings",
        "/v1/my/wallet",
        "/v1/my/payouts",
        "/v1/my/keys",
        "/v1/my/keys/spend",
    ] {
        for credential in [None, Some(token.as_str())] {
            let (status, cache, vary, _body) = send(&state, get(path, credential)).await;
            assert!(
                cache.contains("no-store"),
                "{path} answered {status} with Cache-Control {cache:?} — a private response with \
                 no store directive is one a shared cache may keep"
            );
            assert!(
                cache.contains("private"),
                "{path} answered {status} with Cache-Control {cache:?} — FR-004 asks for \
                 `private` as well as `no-store`"
            );
            assert!(
                vary.contains("cookie"),
                "{path} answered {status} with Vary {vary:?}, which does not name the credential"
            );
        }
    }

    // THE CONTROL. A public board is cached on purpose; if this ever starts saying `no-store`,
    // the layer above has stopped being a rule about the private surface and become a default
    // over the whole API.
    let (status, cache, _vary, _body) = send(&state, get("/v1/boards/today", None)).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the public control route did not answer"
    );
    assert!(
        !cache.contains("no-store"),
        "a PUBLIC board came back `no-store` ({cache:?}) — the private-surface header has leaked \
         across the whole API and this test would now pass for a reason it is not about"
    );
}

/// **FR-022: two credentials on one request is a request that names no acting identity.**
///
/// `Authorization: Bearer` and `x-ever-now-session` are both credential shapes this API reads. Resolved by
/// header precedence — `Authorization` first, `x-ever-now-session` as the fallthrough — a request carrying an agent's capped key and a
/// person's uncapped session acted as the key, silently, with the second identity dropped on the
/// floor. Reversing the two lines would have made the same request act as the person. Which
/// account acted was a property of the reading order.
///
/// The two-header case is checked with two DIFFERENT live sessions, which is the shape that
/// matters: the refusal must not depend on one of them being invalid.
///
/// Three controls, because a refusal that fires on everything is not a rule:
///  - each credential ALONE reads the overview;
///  - the same token in both headers is not two identities and is admitted;
///  - the refusal is `400`, not `401` — both credentials are live, the request is what is wrong.
#[tokio::test]
async fn a_request_carrying_two_credentials_is_refused_before_either_is_resolved() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("a connection");
    let (_a_id, a_token) =
        account_with_session(&mut conn, &unique("ov-two-a@example.test"), None).await;
    let (_b_id, b_token) =
        account_with_session(&mut conn, &unique("ov-two-b@example.test"), None).await;
    let state = state(&pool);

    let two = Request::builder()
        .uri("/v1/my/overview")
        .header("authorization", format!("Bearer {a_token}"))
        .header("x-ever-now-session", b_token.clone())
        .body(Body::empty())
        .expect("a well-formed request");
    let (status, _cache, _vary, body) = send(&state, two).await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "two different live credentials were resolved rather than refused: {body}"
    );
    assert!(
        !body.contains(a_token.as_str()) && !body.contains(b_token.as_str()),
        "the refusal echoed a credential back"
    );

    // A duplicated header is the same defect inside one name.
    let duplicated = Request::builder()
        .uri("/v1/my/overview")
        .header("authorization", format!("Bearer {a_token}"))
        .header("authorization", format!("Bearer {b_token}"))
        .body(Body::empty())
        .expect("a well-formed request");
    let (status, _cache, _vary, _body) = send(&state, duplicated).await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "a duplicated Authorization was resolved"
    );

    // CONTROL 1 and 2: either credential on its own is a perfectly good request.
    for token in [&a_token, &b_token] {
        let (status, _cache, _vary, _body) =
            send(&state, get("/v1/my/overview", Some(token))).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "a single live credential stopped working"
        );
    }

    // CONTROL 3: the SAME token in both shapes is one identity, not two. The web server forwards
    // one token; a proxy that copied it into the other header must not lock the account out.
    let same = Request::builder()
        .uri("/v1/my/overview")
        .header("authorization", format!("Bearer {a_token}"))
        .header("x-ever-now-session", a_token.clone())
        .body(Body::empty())
        .expect("a well-formed request");
    let (status, _cache, _vary, body) = send(&state, same).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the same credential in both headers was read as two identities: {body}"
    );
}

/// **FR-002: the payload says what shape it is and when it was assembled.**
///
/// Two accounts, two reads, and the assertion is that the stamp MOVES — a build-time constant, a
/// cached string or a value the client was expected to supply would all pass a "is there an
/// `as_of`" check and fail this one.
///
/// The stamp is also asserted to be no earlier than the moment before the call and no later than
/// the moment after it, which is what makes it the server's clock rather than a plausible
/// timestamp from anywhere.
#[tokio::test]
async fn the_overview_stamps_its_own_shape_and_the_moment_it_was_assembled() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("a connection");
    let (_id, token) = account_with_session(&mut conn, &unique("ov-asof@example.test"), None).await;
    let state = state(&pool);

    let before = OffsetDateTime::now_utc();
    let first = overview(&state, &token).await;
    let after = OffsetDateTime::now_utc();

    assert_eq!(
        first["schema_version"], 6,
        "the payload does not declare its shape: {first}"
    );
    let stamp = first["as_of"].as_str().expect("as_of is a string");
    let parsed = OffsetDateTime::parse(stamp, &Rfc3339)
        .unwrap_or_else(|error| panic!("as_of {stamp:?} is not RFC3339: {error}"));
    assert!(
        parsed >= before && parsed <= after,
        "as_of {parsed} is outside the window {before}..{after} the call was made in — it is not \
         this server's clock"
    );

    // It is read at request time, not baked. Sleeping past a whole second keeps this honest
    // against RFC3339's second resolution without making the test slow.
    tokio::time::sleep(std::time::Duration::from_millis(1_100)).await;
    let second = overview(&state, &token).await;
    assert_ne!(
        first["as_of"], second["as_of"],
        "two reads a second apart carry the same as_of — the stamp is a constant, not a clock"
    );
}

/// A seller with one listing and many sold slots — enough to cross [`PANEL_LIMIT`].
///
/// One listing and one round, then `count` slots, because a per-sale helper would trip the
/// listing's unique key on the second call. The slots are what the panel counts.
async fn many_sales(conn: &mut PgConnection, seller: &str, buyer: &str, count: usize) {
    sqlx::query(
        "INSERT INTO p_auction.listing (seller, block_nanos, floor_minor, currency)
         VALUES ($1, 3600000000000, 5000, 'USD')",
    )
    .bind(seller)
    .execute(&mut *conn)
    .await
    .expect("listing");
    let round = Ulid::new().to_string();
    sqlx::query(
        "INSERT INTO p_auction.round
             (id, seller, block_nanos, floor_minor, currency, status, opened_at, scheduled_close,
              hard_cap, leader_bidder, leader_amount_minor, leader_charged_minor,
              leader_money_ref, leader_placed_at)
         VALUES ($1, $2, 3600000000000, 5000, 'USD', 'open', now(), now() + interval '1 hour',
                 now() + interval '2 hours', $3, 9000, 9450, 'test-hold', now())",
    )
    .bind(&round)
    .bind(seller)
    .bind(buyer)
    .execute(&mut *conn)
    .await
    .expect("round");
    for index in 0..count {
        sqlx::query(
            "INSERT INTO p_auction.slot
                 (id, seller, round_id, buyer, amount_minor, currency, start_at, end_at, status)
             VALUES ($1, $2, $3, $4, 9000, 'USD',
                     now() + ($5 || ' minutes')::interval,
                     now() + ($6 || ' minutes')::interval, 'scheduled')",
        )
        .bind(Ulid::new().to_string())
        .bind(seller)
        .bind(&round)
        .bind(buyer)
        .bind((index * 60).to_string())
        .bind((index * 60 + 60).to_string())
        .execute(&mut *conn)
        .await
        .expect("slot");
    }
}

/// **A capped panel says how much it is a page of — and a complete one says it is complete.**
///
/// The sales, purchases and bids panels are capped at fifty rows. A panel that said nothing about
/// it would let a seller with more than fifty sales count fifty on their own dashboard with no way
/// to learn from the page that the rest exist: their own money history, understated, with no
/// signal. `my.rs::board_hours_of` refuses to derive its figure from that panel FOR THIS REASON.
///
/// Both halves are asserted from ONE payload, because the property is the pair: a `truncated` that
/// is always true would pass an over-cap test on its own, and always false would pass the
/// under-cap one.
#[tokio::test]
async fn a_capped_panel_states_its_total_and_an_uncapped_one_states_completeness() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("a connection");
    let handle = unique("ov-cap");
    let (_id, token) =
        account_with_session(&mut conn, &unique("ov-cap@example.test"), Some(&handle)).await;
    let (buyer_id, _buyer_token) =
        account_with_session(&mut conn, &unique("ov-cap-buyer@example.test"), None).await;
    // One past the cap, which is the boundary that matters: at exactly fifty a truncation flag
    // derived from `rows.len() == limit` would be wrong, and at fifty-one it is right for the
    // wrong reason unless the total is read separately. Both are read separately here.
    many_sales(&mut conn, &handle, &buyer_id, 51).await;

    let body = overview(&state(&pool), &token).await;
    let sales = &body["panels"]["sales"];
    assert_eq!(
        sales["shown"], 50,
        "the sales panel is not a page of fifty: {body}"
    );
    assert_eq!(
        sales["total"], 51,
        "the sales panel does not say how many sales there are: {sales}"
    );
    assert_eq!(
        sales["truncated"], true,
        "a page of fifty out of fifty-one does not admit it is a page: {sales}"
    );
    assert_eq!(
        sales["limit"], 50,
        "the cap is not stated, so a client would have to hold a second copy of it: {sales}"
    );
    // The control, from the same payload: this account bought nothing and placed no bid, and
    // those panels say so rather than saying nothing. Without it, a `truncated` hard-coded to
    // `true` would satisfy every assertion above.
    for (name, panel) in [
        ("purchases", &body["panels"]["purchases"]),
        ("bids", &body["panels"]["bids"]),
    ] {
        assert_eq!(panel["shown"], 0, "{name} is not empty: {panel}");
        assert_eq!(
            panel["total"], 0,
            "{name} claims rows it did not send: {panel}"
        );
        assert_eq!(
            panel["truncated"], false,
            "an empty {name} panel claims it withheld rows: {panel}"
        );
    }
    // And the rows themselves are unchanged — the panel facts are a sibling of the list, not a
    // replacement for it. A reader that ignores `panels` gets exactly the payload it had before.
    assert_eq!(
        slot_ids(&body, "sales").len(),
        50,
        "the sales list itself changed shape: {body}"
    );
}

/// **Every row is reachable, and no row is served twice.**
///
/// The cap alone left a seller with more than fifty sales unable to see the fifty-first at all.
/// `panels.{name}.next` is the cursor for the page after this one, and the property that makes it
/// worth having is the same one 018 FR-082 asks of a sitemap chunk: the pages must TILE the
/// history — every row in exactly one of them.
///
/// The hazard the ordering fix closes is invisible in a single page and fatal across two. Slots
/// are ordered by `start_at`, and two slots can start in the same instant; with no tie-break the
/// row order between them is whatever the planner felt like, so a page boundary landing between
/// two equal stamps repeats a row or drops one. So this fixture deliberately gives **every slot
/// the same `start_at`** — the worst case, not the easy one — and requires the walk to still cover
/// each id exactly once.
#[tokio::test]
async fn the_pages_of_a_panel_tile_the_history_even_when_every_row_shares_a_timestamp() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("a connection");
    let handle = unique("ov-page");
    let (_id, token) =
        account_with_session(&mut conn, &unique("ov-page@example.test"), Some(&handle)).await;
    let (buyer_id, _buyer_token) =
        account_with_session(&mut conn, &unique("ov-page-buyer@example.test"), None).await;
    same_instant_sales(&mut conn, &handle, &buyer_id, 51).await;

    let state = state(&pool);
    let first = overview(&state, &token).await;
    let mut seen: Vec<String> = slot_ids(&first, "sales");
    assert_eq!(seen.len(), 50, "the first page is not a page of fifty");
    let cursor = first["panels"]["sales"]["next"]
        .as_str()
        .unwrap_or_else(|| panic!("the first page of 51 named no next cursor: {first}"))
        .to_owned();

    let second = overview_at(&state, &token, &format!("sales_before={}", encode(&cursor))).await;
    let page_two = slot_ids(&second, "sales");
    assert_eq!(
        page_two.len(),
        1,
        "the second page of 51 is not the remaining one: {second}"
    );
    assert!(
        second["panels"]["sales"]["next"].is_null(),
        "the last page named a cursor, which is a link to an empty page: {second}"
    );
    // Still truncated — this page is not the whole history — while `next` is rightly absent. The
    // two facts disagree here on purpose, which is why both are sent.
    assert_eq!(
        second["panels"]["sales"]["truncated"], true,
        "the last page of a long history claims to be the whole of it: {second}"
    );

    seen.extend(page_two);
    let unique_ids: std::collections::BTreeSet<&String> = seen.iter().collect();
    assert_eq!(
        unique_ids.len(),
        51,
        "the two pages did not cover 51 distinct sales — a row was repeated or dropped across the \
         boundary, which is what an unbroken tie on start_at does"
    );
}

/// A garbled cursor is the first page, not an error.
///
/// It arrives from a link in a page a browser may have cached across a deploy. A `422` there would
/// turn a stale bookmark into an error page over somebody's own money, and the honest answer to
/// "I cannot understand where you were" is the newest rows — which is what the panel's own
/// "back to newest" link gives anyway.
#[tokio::test]
async fn a_cursor_that_cannot_be_read_is_the_newest_page_rather_than_a_refusal() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("a connection");
    let handle = unique("ov-bad");
    let (_id, token) =
        account_with_session(&mut conn, &unique("ov-bad@example.test"), Some(&handle)).await;
    let (buyer_id, _buyer_token) =
        account_with_session(&mut conn, &unique("ov-bad-buyer@example.test"), None).await;
    same_instant_sales(&mut conn, &handle, &buyer_id, 3).await;

    let state = state(&pool);
    let newest = slot_ids(&overview(&state, &token).await, "sales");
    // The control: there is a first page to be given back.
    assert_eq!(newest.len(), 3, "the fixture did not land");

    for bad in [
        "not-a-cursor",
        "2026-13-45T99:99:99Z|x",
        "|",
        "2026-09-15T00:00:00Z|",
    ] {
        let answered = overview_at(&state, &token, &format!("sales_before={}", encode(bad))).await;
        assert_eq!(
            slot_ids(&answered, "sales"),
            newest,
            "the cursor {bad:?} did not fall back to the newest page"
        );
    }
}

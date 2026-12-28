// SPDX-License-Identifier: Apache-2.0
//! The governed settings matrix behind `/dashboard/settings` (spec 017 US3, ab-003; D44/D47/D50).
//!
//! Four rules, one endpoint, and every one of them is a rule a browser must not be trusted with:
//!
//! 1. **The ladder is greyed by the server, with ONE fixed reason** (D50, D44.4 as replaced). A
//!    rung the seller's rate cannot lift to the minimum sale is unavailable and says
//!    *"needs a higher rate to reach the $5.00 minimum sale"* — never a computed minimum, never a
//!    different sentence per rung. D50's standing rule is that a seller-facing rule requiring
//!    arithmetic to state is the wrong rule, so the arithmetic happens here and the seller reads
//!    a sentence.
//! 2. **Saving lands the seller LISTED, NOT AUCTIONED** (D47) — the profile is live, ranked and
//!    linked, and nothing is being auctioned until a first bid opens a round.
//! 3. **A term a running round has frozen cannot be rewritten** (spec 017 US3.2, FR-027). The
//!    store already proves the open round keeps its own terms
//!    (`auction/tests/rounds.rs::a_listing_edit_cannot_rewrite_a_round_already_open`); what that
//!    test cannot say is what the SELLER is told. Here the refusal is server-side, so it survives
//!    a disabled attribute being deleted in the DOM and a direct `PUT`.
//! 4. **Every control explains itself** (D44) — slot size is "the seller choosing which business
//!    they are in", so each field carries what it decides, in the seller's own terms, at the point
//!    of choosing rather than in a help page.
//! 5. **The ladder is the seller KIND's ladder, and the writer refuses nobody for their kind**
//!    (D50 §1, D53, D89) — a human is shown 15 min → month and an agent 6 min → day, while
//!    `PUT /listing` reads no kind at all. And **a `verified` field typed into the profile editor
//!    is refused rather than dropped** (D58): that guard was e2e-only, and `tools/preflight.sh`
//!    does not run the e2e suite, so it now sits in the fast gate where it belongs.
//!
//! # Every absence assertion here carries a control
//!
//! "This rung is greyed" is worthless without "and this one is not, at a higher rate"; "the edit
//! is refused" is worthless without "and the identical edit is accepted before the round opens,
//! and a no-op re-save is accepted during it". Both pairs are in the same test, because a matrix
//! that greyed everything and a route that refused everything would pass the halves alone.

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

/// One pool per test, never shared: `sqlx` keeps background tasks on the runtime that built the
/// pool, and every `#[tokio::test]` builds its own.
async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — the settings matrix gates a money path"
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

/// The launch posture, which is the only posture a deployment can be in (D77): every lane here
/// carries a real session.
async fn app_state() -> Option<AppState> {
    let mut state = AppState::new(Hub::new()).with_pool(pool().await?);
    state.require_auth = true;
    // D85 is fail-closed: a state with NO screen holds every submission. Without this line every
    // profile save below would exercise the hold path, and the assertions this file actually makes
    // — about forged fields, the ladder, and the verify refusal — would be passing or failing for
    // a reason none of them names. `moderation_gate.rs` owns the held cases; here the screen
    // passes so each test's subject is its own subject.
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

fn build(method: &str, path: &str, token: Option<&str>, payload: Option<&Value>) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(path);
    if let Some(token) = token {
        builder = builder.header("x-ever-now-session", token);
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

/// A live session on a claimed handle, minted the way `/v1/auth/verify` mints one.
async fn seller(state: &AppState, label: &str) -> (String, String) {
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
    tx.commit().await.expect("commit");
    (handle, session.raw)
}

/// A buyer with a session — a bid needs one under the launch posture (D77).
async fn buyer(state: &AppState, label: &str) -> String {
    let pool = state.pool.as_ref().expect("a pool");
    let now = OffsetDateTime::now_utc();
    let email = format!("{}@example.test", unique(label));
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    let issued = issue_login(&mut tx, &email, "http://web.test/login/verify", now)
        .await
        .expect("a login");
    let account = verify_login(&mut tx, &issued.raw, now)
        .await
        .expect("a verification");
    let session = create_session(&mut tx, &account.id, now)
        .await
        .expect("a session");
    tx.commit().await.expect("commit");
    session.raw
}

fn listing_body(block_minutes: i64, floor_minor: i64, lead_minutes: i64, escrow: bool) -> Value {
    json!({
        "block_minutes": block_minutes,
        "floor_minor": floor_minor,
        "currency": "USD",
        "lead_minutes": lead_minutes,
        "escrow": escrow,
    })
}

async fn put_listing(
    state: &AppState,
    handle: &str,
    token: &str,
    body: &Value,
) -> (StatusCode, String) {
    send(
        state,
        build(
            "PUT",
            &format!("/v1/sellers/{handle}/listing"),
            Some(token),
            Some(body),
        ),
    )
    .await
}

/// Declare the session's seller kind (D54), through the profile editor a seller actually uses.
///
/// Not a direct `UPDATE`: the kind that decides the ladder must be the one the editor writes, or
/// this file would be testing a column nothing sets.
async fn set_kind(state: &AppState, token: &str, kind: &str) {
    let (status, body) = send(
        state,
        build(
            "PUT",
            "/v1/my/profile",
            Some(token),
            Some(&json!({ "kind": kind, "links": [] })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "saving kind `{kind}` said: {body}");
}

/// The block field's ladder as a plain list of whole minutes, in the order it was rendered.
fn rung_minutes(matrix: &Value) -> Vec<i64> {
    field(matrix, "block")["rungs"]
        .as_array()
        .expect("the ladder")
        .iter()
        .map(|rung| rung["minutes"].as_i64().expect("whole minutes"))
        .collect()
}

async fn settings(state: &AppState, token: &str) -> Value {
    let (status, body) = send(state, build("GET", "/v1/my/settings", Some(token), None)).await;
    assert_eq!(status, StatusCode::OK, "GET /v1/my/settings said: {body}");
    serde_json::from_str(&body).expect("a JSON settings matrix")
}

/// The field with this key, or a panic naming what WAS there — a matrix that quietly renamed a
/// field would otherwise fail as `None.unwrap()` with no clue which one.
fn field<'a>(matrix: &'a Value, key: &str) -> &'a Value {
    let fields = matrix["fields"].as_array().expect("fields is an array");
    fields
        .iter()
        .find(|f| f["key"] == key)
        .unwrap_or_else(|| panic!("no field `{key}` in the matrix; it has: {matrix}"))
}

/// One buy-now at the floor, which opens the round for the NEXT slot.
async fn open_a_round(state: &AppState, handle: &str, bidder_token: &str, minor: i64) {
    let body = json!({
        "bidder": "ignored-under-the-gate",
        "amount_minor": minor,
        "currency": "USD",
        "idempotency_key": unique("bid"),
    });
    let (status, answer) = send(
        state,
        build(
            "POST",
            &format!("/v1/sellers/{handle}/bids"),
            Some(bidder_token),
            Some(&body),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "the seeding bid said: {answer}");
    let placed: Value = serde_json::from_str(&answer).expect("a JSON bid answer");
    assert_eq!(
        placed["outcome"], "won",
        "a buy-now at the floor wins and opens the next round: {answer}"
    );
}

/// D50/D44.4-as-replaced: rungs the rate cannot lift to the minimum sale are greyed, and every one
/// of them gives the SAME reason.
///
/// # The control
///
/// The same seller at a ten-times rate: the 30-minute rung flips to available. Without it, a
/// matrix that marked every rung unavailable — or a `reason` that is simply always present —
/// would pass the first half of this test.
#[tokio::test]
async fn every_sub_minimum_rung_is_greyed_with_the_one_reason() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "ladder").await;
    // An AGENT, so the band under test runs 6 min → day and includes the finest rung. The
    // greying rule is the same for both kinds — this test picks the kind with more rungs below
    // the hour, which is where a greying bug would hide.
    set_kind(&state, &token, "agent").await;

    // $5.00 for an hour: the rate is exactly the minimum sale per hour, so anything shorter than
    // an hour cannot reach it and everything an hour or longer can.
    let (status, body) =
        put_listing(&state, &handle, &token, &listing_body(60, 500, 0, false)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "listing said: {body}");

    let matrix = settings(&state, &token).await;
    let block = field(&matrix, "block");
    let rungs = block["rungs"].as_array().expect("the ladder");
    assert!(
        rungs.len() >= 5,
        "the ladder is a fixed round ladder, not a list that shrinks: {block}"
    );

    let expected = "needs a higher rate to reach the $5.00 minimum sale";
    let mut greyed = Vec::new();
    for rung in rungs {
        let minutes = rung["minutes"].as_i64().expect("whole minutes");
        let available = rung["available"].as_bool().expect("availability");
        let reason = rung["reason"].as_str();
        if available {
            assert_eq!(reason, None, "an available rung explains nothing: {rung}");
        } else {
            assert_eq!(
                reason,
                Some(expected),
                "D50: ONE fixed reason, identical on every greyed rung — a rule the seller must \
                 compute is not a rule. Got: {rung}"
            );
            greyed.push(minutes);
        }
    }
    assert_eq!(
        greyed,
        vec![6, 15, 30],
        "at $5.00/hour exactly the sub-hour rungs are out of reach"
    );

    // The control: raise the rate and the ladder opens up. A greyed rung is a verdict about the
    // seller's price, not a permanent property of the rung.
    let (status, body) =
        put_listing(&state, &handle, &token, &listing_body(60, 5_000, 0, false)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "listing said: {body}");
    let matrix = settings(&state, &token).await;
    let rungs = field(&matrix, "block")["rungs"]
        .as_array()
        .expect("the ladder")
        .clone();
    let thirty = rungs
        .iter()
        .find(|r| r["minutes"] == 30)
        .expect("a 30-minute rung");
    assert_eq!(
        thirty["available"], true,
        "at $50.00/hour half an hour clears the $5 minimum: {thirty}"
    );
    let six = rungs
        .iter()
        .find(|r| r["minutes"] == 6)
        .expect("a 6-minute rung");
    assert_eq!(
        six["available"], true,
        "and so does six minutes — $5.00 exactly: {six}"
    );
}

/// D47: saving a listing leaves the seller LISTED, not auctioned. A round exists only once
/// somebody bids.
///
/// # The controls
///
/// Two, because the state name has to be a verdict rather than a constant: a bid moves it to
/// `auctioned`, and pausing moves it to `paused`.
#[tokio::test]
async fn saving_lands_the_seller_listed_not_auctioned_until_a_bid_opens_a_round() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "d47").await;
    let bidder = buyer(&state, "d47buy").await;

    let (status, body) =
        put_listing(&state, &handle, &token, &listing_body(60, 5_000, 0, false)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "listing said: {body}");

    let matrix = settings(&state, &token).await;
    assert_eq!(
        matrix["sale_state"], "listed_not_auctioned",
        "nobody has bid, so nothing is being auctioned: {matrix}"
    );
    assert!(
        matrix["sale_state_note"]
            .as_str()
            .is_some_and(|note| !note.is_empty()),
        "the state is explained, not just named: {matrix}"
    );

    // The public market agrees, which is what makes the state name a fact rather than a label
    // this endpoint invented for itself.
    let (status, market) = send(
        &state,
        build("GET", &format!("/v1/sellers/{handle}/market"), None, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "market said: {market}");
    let market: Value = serde_json::from_str(&market).expect("a JSON market");
    assert_eq!(market["mode"], "buy_now");
    assert!(market.get("auction").is_none(), "no round yet: {market}");

    // Control 1 — a first bid opens a round, and the state follows it.
    open_a_round(&state, &handle, &bidder, 5_000).await;
    let matrix = settings(&state, &token).await;
    assert_eq!(
        matrix["sale_state"], "auctioned",
        "a bid opened the round for the next slot: {matrix}"
    );

    // Control 2 — pausing is its own state (D43), so `listed_not_auctioned` is not simply what
    // this endpoint always says when no round is open.
    let (status, body) = send(
        &state,
        build(
            "PUT",
            &format!("/v1/sellers/{handle}/pause"),
            Some(&token),
            Some(&json!({ "paused": true })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "pause said: {body}");
    let matrix = settings(&state, &token).await;
    assert_eq!(matrix["sale_state"], "paused", "{matrix}");
}

/// Spec 017 US3.2 / FR-027: a field an active auction has frozen cannot be changed through the
/// API, and the matrix says which fields those are and why.
///
/// # The three controls
///
/// 1. The identical edit BEFORE a round opens is accepted — so the refusal is about the round.
/// 2. A no-op re-save DURING the round is accepted — so the route is not simply shut, and a
///    seller who opens the form and saves without changing anything is not lied to.
/// 3. `paused` stays editable during the round — so "everything is locked" is not what the
///    matrix says, and the lock is a statement about the round's own terms.
#[tokio::test]
async fn a_mid_auction_rewrite_of_a_frozen_term_is_refused() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "freeze").await;
    let bidder = buyer(&state, "freezebuy").await;

    let listed = listing_body(60, 5_000, 0, true);
    let (status, body) = put_listing(&state, &handle, &token, &listed).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "listing said: {body}");

    // Control 1: the very edit that will be refused below is fine while no round is open.
    let edited = listing_body(30, 5_000, 0, true);
    let (status, body) = put_listing(&state, &handle, &token, &edited).await;
    assert_eq!(
        status,
        StatusCode::NO_CONTENT,
        "with no round open the edit governs the next slot and is allowed: {body}"
    );
    // Put it back so the round below opens on the terms this test names.
    let (status, _) = put_listing(&state, &handle, &token, &listed).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    open_a_round(&state, &handle, &bidder, 5_000).await;

    // The matrix locks the round's own terms and says why, once, for all of them.
    let matrix = settings(&state, &token).await;
    for key in ["block", "floor", "lead", "escrow"] {
        let f = field(&matrix, key);
        assert_eq!(
            f["editable"], false,
            "`{key}` is frozen while a round is open: {f}"
        );
        let reason = f["lock_reason"].as_str().unwrap_or_default();
        assert!(
            reason.contains("round"),
            "the lock names the round that caused it — got `{reason}` for `{key}`"
        );
    }
    // Control 3: not everything is locked.
    let paused = field(&matrix, "paused");
    assert_eq!(
        paused["editable"], true,
        "pausing keeps rank, links and history and does not rewrite the open round's terms (D43): {paused}"
    );

    // The refusal itself, server-side: deleting the disabled attribute in the DOM changes nothing.
    let (status, body) = put_listing(&state, &handle, &token, &edited).await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "a mid-round rewrite of a frozen term is refused: {body}"
    );
    assert!(
        body.contains("round"),
        "the refusal says what is blocking it: {body}"
    );

    // Control 2: the same request with the terms UNCHANGED is accepted, so the route is not shut.
    let (status, body) = put_listing(&state, &handle, &token, &listed).await;
    assert_eq!(
        status,
        StatusCode::NO_CONTENT,
        "a re-save that changes nothing is not a rewrite: {body}"
    );

    // And the round really did keep its terms — the property `rounds.rs` proves at the store,
    // asserted here through the surface a buyer reads.
    let (status, market) = send(
        &state,
        build("GET", &format!("/v1/sellers/{handle}/market"), None, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "market said: {market}");
    let market: Value = serde_json::from_str(&market).expect("a JSON market");
    assert_eq!(market["mode"], "auction");
    assert_eq!(market["escrow"], true, "the terms bidders were shown");
}

/// D44: every control states what it decides, in the seller's own terms, at the point of choosing.
///
/// # The control
///
/// The assertion is not merely "the strings are non-empty" — that is satisfied by a space. Each
/// rung on the ladder must carry its own consequence line, and the hour and month rungs must say
/// the specific things D44 wrote down, so a matrix filled with one generic sentence fails.
#[tokio::test]
async fn every_control_explains_what_it_decides() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "explain").await;
    let (status, body) =
        put_listing(&state, &handle, &token, &listing_body(60, 20_000, 0, false)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "listing said: {body}");

    let matrix = settings(&state, &token).await;
    let fields = matrix["fields"].as_array().expect("fields");
    assert!(
        fields.len() >= 5,
        "the matrix covers the settings a seller has, not one of them: {matrix}"
    );
    for f in fields {
        let explain = f["explain"].as_str().unwrap_or_default().trim();
        assert!(
            explain.len() > 20,
            "D44: every control is an explained choice, never a bare label — `{}` says {:?}",
            f["key"],
            f["explain"]
        );
        assert!(
            f["effective"]
                .as_str()
                .is_some_and(|when| !when.trim().is_empty()),
            "spec 017 FR-023: a field declares when a change to it takes effect: {f}"
        );
    }

    // Slot size is the one D44 singles out — "the seller choosing which business they are in" —
    // so each rung carries its own consequence rather than sharing one sentence.
    let rungs = field(&matrix, "block")["rungs"]
        .as_array()
        .expect("the ladder")
        .clone();
    let says = |minutes: i64| -> String {
        rungs
            .iter()
            .find(|r| r["minutes"] == minutes)
            .and_then(|r| r["explain"].as_str())
            .unwrap_or_default()
            .to_owned()
    };
    let hour = says(60);
    assert!(
        hour.contains("visible") && hour.contains("within an hour"),
        "D44's hour line: many buyers, frequent auctions, you stay visible — got {hour:?}"
    );
    let month = says(176 * 60);
    assert!(
        month.contains("unavailable") || month.contains("hold you"),
        "D44's month line warns that one buyer can hold you and your profile shows unavailable — \
         got {month:?}"
    );
    assert_ne!(
        hour, month,
        "one sentence for every rung is not an explanation"
    );
}

/// D47 / spec 003 US1.3: a floor under the minimum sale is refused at LISTING time, and the
/// refusal says the profile stays listed and linked rather than implying the seller is rejected.
///
/// # The control
///
/// The same request one cent higher is accepted. Without it, "422" proves only that the endpoint
/// dislikes something about the body.
#[tokio::test]
async fn a_floor_under_the_minimum_sale_is_refused_and_nothing_is_half_applied() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "floor").await;

    let (status, body) =
        put_listing(&state, &handle, &token, &listing_body(60, 5_000, 0, false)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "listing said: {body}");

    let (status, body) =
        put_listing(&state, &handle, &token, &listing_body(60, 499, 0, false)).await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "under the $5 minimum sale: {body}"
    );
    assert!(
        body.contains("listed"),
        "D47: below the floor the profile is listed and linked, not rejected — got: {body}"
    );

    // Nothing half-applied: the previous listing is intact.
    let matrix = settings(&state, &token).await;
    assert_eq!(
        field(&matrix, "floor")["value"],
        5_000,
        "a refused save leaves the saved listing alone: {matrix}"
    );

    // The control: one cent over the minimum is accepted.
    let (status, body) =
        put_listing(&state, &handle, &token, &listing_body(60, 501, 0, false)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "at $5.01: {body}");
}

/// The matrix is the SESSION's own, like everything under `/v1/my` — never a path or a body.
#[tokio::test]
async fn the_matrix_belongs_to_the_session_and_nobody_else() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "mine").await;
    let (status, _) =
        put_listing(&state, &handle, &token, &listing_body(60, 9_000, 0, false)).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // No credential: 401, and nothing about whether that handle exists.
    let (status, body) = send(&state, build("GET", "/v1/my/settings", None, None)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    assert!(
        !body.contains(&handle),
        "an unauthenticated refusal must not name somebody's handle: {body}"
    );

    // A different signed-in seller sees their OWN matrix, not this one. The control is that the
    // request succeeds at all — a 401 here would prove nothing about scoping.
    let (other_handle, other_token) = seller(&state, "yours").await;
    let (status, _) = put_listing(
        &state,
        &other_handle,
        &other_token,
        &listing_body(30, 9_000, 0, false),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let matrix = settings(&state, &other_token).await;
    assert_eq!(matrix["handle"], other_handle, "{matrix}");
    assert_eq!(
        field(&matrix, "block")["value"],
        30,
        "the other seller's block, not this one's: {matrix}"
    );
}

/// D50 §1 / D53 / D89: a seller is shown their own kind's ladder, and only that.
///
/// Mapping `SlotPreset::ALL` in `settings::ladder` would give every seller all seven rungs — a
/// human offered a six-minute block and an agent a working month, both of which
/// `docs/product/slots-and-pricing.md` rules out. D89 settled the two ends explicitly rather
/// than by inference: *"`SixMinutes` stays the agent/hardware-only finest rung, humans still start
/// at `QuarterHour`."*
///
/// # The control
///
/// One test, both kinds, compared against each other. Asserting only "a human has no 6" would pass
/// against a ladder that returned nothing; asserting only "an agent has a 6" would pass against the
/// ladder that gave everyone every rung. The two lists must also DIFFER, which is the assertion
/// such a ladder fails.
///
/// The rate is high enough that nothing is greyed for money reasons, so what is missing is missing
/// because of the kind and not because of the price.
#[tokio::test]
async fn each_seller_is_shown_their_own_kinds_ladder() {
    let Some(state) = app_state().await else {
        return;
    };

    let (human_handle, human_token) = seller(&state, "person").await;
    set_kind(&state, &human_token, "human").await;
    let (status, body) = put_listing(
        &state,
        &human_handle,
        &human_token,
        &listing_body(60, 100_000, 0, false),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "listing said: {body}");

    let (agent_handle, agent_token) = seller(&state, "bot").await;
    set_kind(&state, &agent_token, "agent").await;
    let (status, body) = put_listing(
        &state,
        &agent_handle,
        &agent_token,
        &listing_body(60, 100_000, 0, false),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "listing said: {body}");

    let human = settings(&state, &human_token).await;
    let agent = settings(&state, &agent_token).await;

    assert_eq!(human["kind"], "human", "{human}");
    assert_eq!(agent["kind"], "agent", "{agent}");

    let human_rungs = rung_minutes(&human);
    let agent_rungs = rung_minutes(&agent);
    assert_eq!(
        human_rungs,
        vec![15, 30, 60, 480, 2_400, 10_560],
        "D53: a human sells from 15 minutes up to a month"
    );
    assert_eq!(
        agent_rungs,
        vec![6, 15, 30, 60, 480],
        "D50.5/D89: an agent sells from 6 minutes up to a day"
    );
    assert_ne!(
        human_rungs, agent_rungs,
        "the ladder must actually read the kind, not merely carry it in the payload"
    );

    // Nothing here is greyed: at $1000/hour every rung on either ladder clears the $5 minimum, so
    // the absences above are the KIND's doing and not the rate's.
    for (label, matrix) in [("human", &human), ("agent", &agent)] {
        for rung in field(matrix, "block")["rungs"]
            .as_array()
            .expect("the ladder")
        {
            assert_eq!(
                rung["available"], true,
                "at $1000/hour nothing is out of reach on the {label} ladder: {rung}"
            );
        }
    }
}

/// D50 §1's other half, and the one that matters more: **`kind` never produces a refusal.**
///
/// The picker narrows; the writer does not. `market::upsert_listing` reads no kind at all, so a
/// human who posts a six-minute block — through `curl`, through a stale form, through an MCP
/// client — is judged only by whether the sale reaches the $5 minimum. That asymmetry is the
/// ruling held literally, and it is what made D53 free: when that ruling reversed the human
/// hour-minimum, no money-path code changed.
///
/// # The controls
///
/// Two, in opposite directions. A human posting an agent-only block at a rate that CLEARS the
/// minimum is accepted (so the narrowing really is presentation only), and the same human posting
/// the same block at a rate that does NOT clear it is refused **for the money reason** — the
/// refusal names the minimum sale and never the seller's kind. Without the second, a route that
/// accepted absolutely everything would pass the first.
#[tokio::test]
async fn the_ladder_narrows_by_kind_but_the_writer_never_refuses_one() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "curler").await;
    set_kind(&state, &token, "human").await;

    // The six-minute rung is NOT on this seller's ladder.
    let (status, body) =
        put_listing(&state, &handle, &token, &listing_body(60, 5_000, 0, false)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "listing said: {body}");
    assert!(
        !rung_minutes(&settings(&state, &token).await).contains(&6),
        "the control this test rests on: a human is not shown a six-minute rung"
    );

    // And posting it anyway is accepted, because $5.00 for six minutes is a $5.00 sale.
    let (status, body) =
        put_listing(&state, &handle, &token, &listing_body(6, 500, 0, false)).await;
    assert_eq!(
        status,
        StatusCode::NO_CONTENT,
        "D50 §1: `kind` drives presets, NEVER a refusal — got: {body}"
    );
    let matrix = settings(&state, &token).await;
    assert_eq!(
        field(&matrix, "block")["value"],
        6,
        "the six-minute block was really stored: {matrix}"
    );
    // The ladder still does not offer it, which is the whole point: the seller's saved block may
    // sit off their own ladder, and the page says what they have rather than pretending.
    assert!(!rung_minutes(&matrix).contains(&6));

    // The opposite control: the SAME block, under the minimum sale, is refused — and the refusal
    // is about the money, naming neither `human` nor `agent` nor `kind`.
    let (status, body) =
        put_listing(&state, &handle, &token, &listing_body(6, 499, 0, false)).await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "under the $5 minimum sale: {body}"
    );
    assert!(
        body.contains("minimum sale"),
        "the refusal is the money rule: {body}"
    );
    for identity in ["human", "agent", "kind"] {
        assert!(
            !body.contains(identity),
            "D50 §1: a refusal must never be about who the seller is — `{identity}` in: {body}"
        );
    }
}

/// D58: a `verified` field typed into the profile editor is REFUSED, not silently dropped.
///
/// # Why this lives here and not only in the e2e suite
///
/// This is the one guard between a seller and a checkmark they did not earn. `tools/preflight.sh`
/// runs clippy and `cargo test --workspace`, and of the e2e suite only the checker's
/// `--self-test` — so with only a Playwright assertion holding it, removing
/// `#[serde(deny_unknown_fields)]` from `ProfileBody`/`LinkBody` would pass the local gate and die
/// in CI twenty minutes later, or not at all if the suite were skipped. A rule this important
/// belongs in the fast gate.
///
/// # The controls
///
/// Two. The SAME body without the forged field is accepted (so the 422 is about the field and not
/// about the route, the session or the shape), and the card that comes back is unverified (so a
/// refusal that had somehow written first would still be caught). A third, at the top level: the
/// same forgery on the CARD body — `handle` — is refused too, which is spec 018 US2.2.
#[tokio::test]
async fn a_typed_verified_field_is_refused_rather_than_dropped() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "forger").await;

    let forged = json!({
        "display_name": "Maya Chen",
        "bio": "I fix Rust.",
        "kind": "human",
        "links": [{
            "kind": "github",
            "url": format!("https://github.com/{handle}"),
            "label": null,
            "verified": true,
        }],
    });
    let (status, body) = send(
        &state,
        build("PUT", "/v1/my/profile", Some(&token), Some(&forged)),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "D58: a forged `verified` must be REFUSED — a silent drop answers 200 and looks exactly \
         like a success. Got: {body}"
    );
    assert!(
        body.contains("verified"),
        "the refusal names the field, so the caller learns what was wrong: {body}"
    );

    // Control 1: the same body without the forged field is accepted.
    let honest = json!({
        "display_name": "Maya Chen",
        "bio": "I fix Rust.",
        "kind": "human",
        "links": [{
            "kind": "github",
            "url": format!("https://github.com/{handle}"),
            "label": null,
        }],
    });
    let (status, body) = send(
        &state,
        build("PUT", "/v1/my/profile", Some(&token), Some(&honest)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "the honest save said: {body}");

    // Control 2: and nothing became verified along the way.
    let (status, body) = send(
        &state,
        build("GET", &format!("/v1/profiles/{handle}"), None, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let card: Value = serde_json::from_str(&body).expect("a JSON card");
    assert_eq!(card["links"][0]["verified"], false, "{card}");
    assert_eq!(card["links"][0]["verified_provider"], Value::Null, "{card}");

    // Control 3, a different forgery on the outer body: the handle is the SESSION's, never the
    // body's (spec 018 US2.2), and a body that names one must be told rather than have it ignored.
    let impostor = json!({
        "handle": "somebody-else",
        "display_name": "Maya Chen",
        "kind": "human",
        "links": [],
    });
    let (status, body) = send(
        &state,
        build("PUT", "/v1/my/profile", Some(&token), Some(&impostor)),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "a body naming a handle must be refused, not silently ignored: {body}"
    );
}

/// D58: a deployment that CANNOT finish the Connect flow refuses to start it — both ways of being
/// unable, not just the obvious one.
///
/// # The two ways, and why the second is the one worth a test
///
/// No OAuth app is the obvious one, and the existing e2e covers it. The other is a deployment that
/// HAS an OAuth app: it is configured, so a route that only checked configuration hands it an
/// authorize URL — and this build has no code exchange and no callback route, so the seller goes
/// to GitHub, consents, and comes back to a 404. Consent spent, nothing issued, and no error
/// anywhere: the failure is a page, not a log line.
///
/// # The controls
///
/// Two, one per direction. A configured state refuses *and its refusal is a different sentence*
/// from the unconfigured one — otherwise one blanket "not available" would satisfy both and this
/// test would be asserting that the route says no, which it always does today. And in both cases
/// the link is still there and still unverified, so a refusal that had written something first
/// would fail.
#[tokio::test]
async fn a_deployment_that_cannot_finish_the_flow_refuses_to_start_it() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "connect").await;

    let saved = json!({
        "display_name": "Maya Chen",
        "kind": "human",
        "links": [{ "kind": "github", "url": format!("https://github.com/{handle}"), "label": null }],
    });
    let (status, body) = send(
        &state,
        build("PUT", "/v1/my/profile", Some(&token), Some(&saved)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let card: Value = serde_json::from_str(&body).expect("a JSON card");
    let link_id = card["links"][0]["id"]
        .as_str()
        .expect("a link id")
        .to_owned();
    let path = format!("/v1/my/links/{link_id}/verify");

    // 1. Unconfigured: the refusal names the two environment variables, for the operator who will
    //    read it.
    let (status, unconfigured) = send(&state, build("POST", &path, Some(&token), None)).await;
    assert_eq!(
        status,
        StatusCode::SERVICE_UNAVAILABLE,
        "with no OAuth app there is nothing to earn a mark through: {unconfigured}"
    );
    assert!(
        unconfigured.contains("EVER_NOW_GITHUB_CLIENT_ID"),
        "an operator must learn what to set: {unconfigured}"
    );

    // 2. Configured, and STILL refused — because this build cannot complete the exchange. Without
    //    this branch a real OAuth app turns the flow on and every seller who presses the button
    //    lands on a missing page.
    let configured = state.clone().with_github_connect(
        ever_now_plugin_profiles::verify::ConnectConfig::from_parts(
            ever_now_plugin_profiles::verify::Provider::GitHub,
            Some("an-id"),
            Some("a-secret"),
            "http://web.test/dashboard/verify/github/callback",
        ),
    );
    let (status, incomplete) = send(&configured, build("POST", &path, Some(&token), None)).await;
    assert_eq!(
        status,
        StatusCode::SERVICE_UNAVAILABLE,
        "a configured deployment this build cannot finish for must not start the round trip: \
         {incomplete}"
    );
    assert!(
        incomplete.contains("not implemented"),
        "the refusal says which half is missing: {incomplete}"
    );
    assert!(
        incomplete.contains("nothing has been marked verified"),
        "and that nothing happened: {incomplete}"
    );
    // 🔑 The control that makes both of the above mean something: the two refusals are DIFFERENT
    // sentences. One blanket "not available" would pass every assertion that only checked a 503.
    assert_ne!(incomplete, unconfigured);
    assert!(
        !incomplete.contains("EVER_NOW_GITHUB_CLIENT_ID"),
        "the configured refusal must not tell an operator to set what they already set: \
         {incomplete}"
    );
    // And no authorize URL escaped either way — a seller must not be sent to GitHub at all.
    for answer in [&unconfigured, &incomplete] {
        assert!(
            !answer.contains("github.com/login/oauth"),
            "no authorize URL may be handed out by a refusal: {answer}"
        );
    }

    // The other control: nothing was written. The link is still there and still unverified.
    let (status, body) = send(
        &state,
        build("GET", &format!("/v1/profiles/{handle}"), None, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let after: Value = serde_json::from_str(&body).expect("a JSON card");
    assert_eq!(after["links"][0]["id"], link_id.as_str(), "{after}");
    assert_eq!(after["links"][0]["verified"], false, "{after}");
}

// SPDX-License-Identifier: Apache-2.0
//! `EVER_NOW_REQUIRE_AUTH`, asserted in BOTH postures on every lane that takes a body-supplied
//! identity: the bid, the rank claim, the listing mutation and the release gate.
//!
//! The router is assembled in-process and driven with `oneshot` rather than over a socket, because
//! the flag lives on `AppState` and both postures have to be provable inside ONE test binary:
//! flipping the real environment variable would decide the posture of whichever parallel test
//! happened to be mid-flight, and a security test that races is worse than none.
//!
//! Every closed-lane assertion here is paired with the SAME request answered by the flag-off
//! state. Without that control a `401` proves only that the request was malformed, which is the
//! way an auth test passes while enforcing nothing.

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
use ever_now_core::{Currency, Money};
use ever_now_db::{PgPool, apply as apply_migrations, connect};
use ever_now_realtime::Hub;
use serde_json::{Value, json};
use sqlx::Acquire as _;
use time::{Duration, OffsetDateTime};
use tower::ServiceExt as _;

/// A pool for ONE test, never shared between them: every `#[tokio::test]` builds its own runtime,
/// and `sqlx`'s pool keeps background tasks on the runtime that created it — a pool hoisted into a
/// static outlives the first test's runtime and every later test then fails on a shut-down Tokio
/// context rather than on anything it asserts.
///
/// Four connections because a handler resolves the session on one and runs its transaction on the
/// next, and the whole workspace shares `ever_now_test`.
async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — the auth gate is a security path"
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

/// The state for one posture.
///
/// The flag is set on the struct, never through the environment: `AppState::new` reads
/// `EVER_NOW_REQUIRE_AUTH` once, exactly as a deployment gets it, and this is the only way to hold
/// both postures at once without that read racing.
async fn app_state(require_auth: bool) -> Option<AppState> {
    let mut state = AppState::new(Hub::new())
        .with_pool(pool().await?)
        // A screen that passes. These tests are about the AUTH posture, and without a screen every
        // tag mint holds (D85 fail-closed) — which would make this file assert the moderation gate
        // by accident and stop asserting the thing it is named for. `moderation_gate.rs` owns the
        // held cases and proves this double can also refuse.
        .with_screen(
            Some(std::sync::Arc::new(
                ever_now_moderation_api::fake::FixedScreen::pass(),
            )),
            Some("test".to_owned()),
        );
    state.require_auth = require_auth;
    Some(state)
}

/// A name no other test — or parallel thread — shares. The nanosecond clock alone is not enough:
/// two threads routinely read the same tick. Kept short enough to be a claimable handle (≤30).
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

fn get(path: &str) -> Request<Body> {
    build("GET", path, None, None)
}

fn post(path: &str, token: Option<&str>, payload: &Value) -> Request<Body> {
    build("POST", path, token, Some(payload))
}

fn put(path: &str, token: Option<&str>, payload: &Value) -> Request<Body> {
    build("PUT", path, token, Some(payload))
}

/// Drives the assembled router and returns the status with the body as text.
async fn send(state: &AppState, request: Request<Body>) -> (StatusCode, String) {
    let response = router(state.clone())
        .oneshot(request)
        .await
        .expect("the router cannot fail");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .expect("a response body");
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

fn bid_body(bidder: &str, minor: i64, key: &str) -> Value {
    json!({
        "bidder": bidder,
        "amount_minor": minor,
        "currency": "USD",
        "idempotency_key": key,
    })
}

fn claim_body(seller: &str, minor: i64, key: &str) -> Value {
    json!({
        "seller": seller,
        "amount_minor": minor,
        "currency": "USD",
        "market": "human",
        "locale": "",
        "idempotency_key": key,
    })
}

fn listing_body() -> Value {
    json!({
        "block_minutes": 30,
        "floor_minor": 1_000,
        "currency": "USD",
        "lead_minutes": 0,
        "escrow": false,
    })
}

/// The slot a won bid names, so the sale's recorded buyer can be read back.
fn sold_slot(answer: &str) -> String {
    let placed: Value = serde_json::from_str(answer).expect("a JSON response");
    assert_eq!(placed["outcome"], "won", "expected a buy-now win: {answer}");
    placed["slot_id"]
        .as_str()
        .expect("a won bid names its slot")
        .to_owned()
}

/// A seller with time on sale — the smallest listing a bid can land on. Written through the store
/// rather than the API because the listing route is itself one of the lanes under test.
async fn list_time(state: &AppState, seller: &str, escrow: bool) {
    let pool = state.pool.as_ref().expect("a pool");
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    ever_now_plugin_auction::store::upsert_listing(
        &mut tx,
        seller,
        Duration::minutes(30),
        Money::from_minor(1_000, Currency::Usd),
        Duration::ZERO,
        escrow,
    )
    .await
    .expect("a listing");
    tx.commit().await.expect("commit");
}

/// A live session and the account behind it, minted the way `/v1/auth/verify` mints one.
async fn sign_in(state: &AppState, label: &str, handle: Option<&str>) -> (String, String) {
    let pool = state.pool.as_ref().expect("a pool");
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    let issued = issue_login(
        &mut tx,
        &format!("{label}@example.test"),
        "http://web.test/login/verify",
        now,
    )
    .await
    .expect("a login link");
    let account = verify_login(&mut tx, &issued.raw, now)
        .await
        .expect("a verified link");
    if let Some(handle) = handle {
        claim_handle(&mut tx, &account.id, handle)
            .await
            .expect("a claimed handle");
    }
    let session = create_session(&mut tx, &account.id, now)
        .await
        .expect("a session");
    tx.commit().await.expect("commit");
    (session.raw, account.id)
}

/// The bid lane, both postures.
///
/// Each posture meets its OWN idle seller so all three bids face an identical world. Sharing one
/// seller would leave an open round behind the first bid, and a status difference could then be
/// about auction state rather than about the flag.
#[tokio::test]
async fn the_bid_guest_lane_is_open_without_the_flag_and_shut_with_it() {
    let Some(open) = app_state(false).await else {
        return;
    };
    let mut shut = open.clone();
    shut.require_auth = true;

    // The control: no credential, a bidder the caller simply typed — and it WINS a slot. This is
    // today's behaviour, and it is what makes the refusal below attributable to the flag.
    let seller = unique("bidopen");
    list_time(&open, &seller, false).await;
    let (status, answer) = send(
        &open,
        post(
            &format!("/v1/sellers/{seller}/bids"),
            None,
            &bid_body(&unique("guest"), 1_000, &unique("k")),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the guest lane buys today: {answer}"
    );
    assert_eq!(sold_slot(&answer).len(), 26, "a ULID slot id");

    // The same request, against the same starting world, with the gate set.
    let seller = unique("bidshut");
    list_time(&shut, &seller, false).await;
    let (status, answer) = send(
        &shut,
        post(
            &format!("/v1/sellers/{seller}/bids"),
            None,
            &bid_body(&unique("guest"), 1_000, &unique("k")),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "the gate must close the anonymous bid: {answer}"
    );

    // And the gate does not close the product: a signed-in buyer still buys, and the sale books to
    // the ACCOUNT — the body's name is not merely refused, it is ignored.
    let seller = unique("bidauth");
    list_time(&shut, &seller, false).await;
    let (token, account) = sign_in(&shut, &unique("buyer"), None).await;
    let (status, answer) = send(
        &shut,
        post(
            &format!("/v1/sellers/{seller}/bids"),
            Some(&token),
            &bid_body("not-this-name", 1_000, &unique("k")),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "a signed-in buyer buys: {answer}");
    let slot = sold_slot(&answer);
    // Read from the row: the public answer about a slot names no buyer.
    let buyer: String = sqlx::query_scalar("SELECT buyer FROM p_auction.slot WHERE id = $1")
        .bind(&slot)
        .fetch_one(shut.pool.as_ref().expect("a pool"))
        .await
        .expect("the sold slot");
    assert_eq!(buyer, account, "the session pins the buyer");
}

/// The rank lane, both postures — and the board proves whose name the money bought.
#[tokio::test]
async fn the_claim_guest_lane_is_open_without_the_flag_and_shut_with_it() {
    let Some(open) = app_state(false).await else {
        return;
    };
    let mut shut = open.clone();
    shut.require_auth = true;
    let tag = unique("gatetag");

    let (status, answer) = send(
        &open,
        post(
            &format!("/v1/tags/{tag}/claims"),
            None,
            &claim_body(&unique("guest"), 1_000, &unique("k")),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the guest lane ranks today: {answer}"
    );
    assert!(answer.contains("\"claimed\""), "{answer}");

    let (status, answer) = send(
        &shut,
        post(
            &format!("/v1/tags/{tag}/claims"),
            None,
            &claim_body(&unique("guest"), 1_000, &unique("k")),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "the gate must close the anonymous claim: {answer}"
    );

    // A signed-in seller still buys rank, and buys it for their OWN handle.
    let handle = unique("gs");
    let (token, _) = sign_in(&shut, &unique("ranker"), Some(&handle)).await;
    let (status, answer) = send(
        &shut,
        post(
            &format!("/v1/tags/{tag}/claims"),
            Some(&token),
            &claim_body("not-this-seller", 1_000, &unique("k")),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "a signed-in seller ranks: {answer}");

    let (status, board) = send(&shut, get(&format!("/v1/tags/{tag}/claims"))).await;
    assert_eq!(status, StatusCode::OK, "{board}");
    assert!(
        board.contains(&handle),
        "the claim must rank the session's handle: {board}"
    );
    assert!(
        !board.contains("not-this-seller"),
        "the body's seller must not reach the board: {board}"
    );
}

/// A presented-but-DEAD session stays `401` in BOTH postures. The flag closes the anonymous lane;
/// it must not quietly re-open the demotion the anonymous lane already refused.
///
/// Its control is the flag-off guest call in each test above: the very same body, with no header
/// at all, is accepted — so the refusal here is about the credential and not about the request.
#[tokio::test]
async fn a_dead_session_is_refused_in_both_postures() {
    let Some(open) = app_state(false).await else {
        return;
    };
    let mut shut = open.clone();
    shut.require_auth = true;

    let seller = unique("deadbid");
    list_time(&open, &seller, false).await;
    let tag = unique("deadtag");

    for (posture, state) in [("flag off", &open), ("flag on", &shut)] {
        let (status, answer) = send(
            state,
            post(
                &format!("/v1/sellers/{seller}/bids"),
                Some("not-a-live-session-token"),
                &bid_body(&unique("guest"), 1_000, &unique("k")),
            ),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "{posture}: a dead session must never be demoted to a guest bid: {answer}"
        );

        let (status, answer) = send(
            state,
            post(
                &format!("/v1/tags/{tag}/claims"),
                Some("not-a-live-session-token"),
                &claim_body(&unique("guest"), 1_000, &unique("k")),
            ),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "{posture}: a dead session must never be demoted to a guest claim: {answer}"
        );

        let (status, answer) = send(
            state,
            put(
                &format!("/v1/sellers/{seller}/listing"),
                Some("not-a-live-session-token"),
                &listing_body(),
            ),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "{posture}: a dead session must never be demoted to a guest edit: {answer}"
        );
    }
}

/// The listing lane loses its credential-free fall-through, and only that.
#[tokio::test]
async fn the_listing_lane_loses_its_credential_free_fall_through() {
    let Some(open) = app_state(false).await else {
        return;
    };
    let mut shut = open.clone();
    shut.require_auth = true;
    let seller = unique("listgate");

    let (status, answer) = send(
        &open,
        put(
            &format!("/v1/sellers/{seller}/listing"),
            None,
            &listing_body(),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NO_CONTENT,
        "an anonymous listing edit lands today: {answer}"
    );

    let (status, answer) = send(
        &shut,
        put(
            &format!("/v1/sellers/{seller}/listing"),
            None,
            &listing_body(),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "the gate must close the anonymous listing edit: {answer}"
    );

    // The owner is untouched by the gate — the flag closes the open path, not the product.
    let handle = unique("ls");
    let (token, _) = sign_in(&shut, &unique("seller"), Some(&handle)).await;
    let (status, answer) = send(
        &shut,
        put(
            &format!("/v1/sellers/{handle}/listing"),
            Some(&token),
            &listing_body(),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NO_CONTENT,
        "a seller must still edit their own listing: {answer}"
    );
}

/// The release gate's BUYER lanes: **session-pinned in BOTH postures**.
///
/// With the flag off, a body-supplied buyer answering the gate with `200` would not be a guest
/// lane but a hole: `GET /v1/slots/{id}` names the buyer without a credential, so answering
/// somebody else's gate would mean reading one field and posting it back.
///
/// Both halves assert the same property — *knowing an account id is not being it* — with the flag
/// on and with the flag OFF.
#[tokio::test]
async fn the_release_gate_closes_its_guest_lane() {
    let Some(open) = app_state(false).await else {
        return;
    };
    let mut shut = open.clone();
    shut.require_auth = true;

    // An anonymous buy-now, which is still permitted and deliberately so: a BID mints a throwaway
    // identity and commits only the bidder. Then an anonymous confirm naming that same buyer —
    // the shape that must now be refused, because answering a gate asserts you ARE an existing
    // party, on a call that moves that party's money.
    let seller = unique("slotopen");
    list_time(&open, &seller, true).await;
    let guest = unique("guest");
    let (status, answer) = send(
        &open,
        post(
            &format!("/v1/sellers/{seller}/bids"),
            None,
            &bid_body(&guest, 1_000, &unique("k")),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let slot = sold_slot(&answer);
    let (status, answer) = send(
        &open,
        post(
            &format!("/v1/slots/{slot}/confirm"),
            None,
            &json!({ "buyer": guest }),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "a body-supplied buyer must NOT answer the gate, flag or no flag: {answer}"
    );

    // With the gate set, a sale's buyer IS an account, and knowing that account's id is not the
    // same as being it.
    let seller = unique("slotshut");
    list_time(&shut, &seller, true).await;
    let (token, account) = sign_in(&shut, &unique("gatebuyer"), None).await;
    let (status, answer) = send(
        &shut,
        post(
            &format!("/v1/sellers/{seller}/bids"),
            Some(&token),
            &bid_body("", 1_000, &unique("k")),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let slot = sold_slot(&answer);
    let (status, answer) = send(
        &shut,
        post(
            &format!("/v1/slots/{slot}/confirm"),
            None,
            &json!({ "buyer": account }),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "naming the buyer is not being the buyer: {answer}"
    );

    // The slot has to have HAPPENED before its buyer can answer for it (spec 015 FR032): the
    // confirmation gate refuses a slot that has not ended, exactly as the refusal gate beside it
    // does. This test is about the CREDENTIAL, so it moves the clock out of the way rather than
    // asserting around it — and it does so through the same column `slot_window` reads, so a
    // future change to that seam breaks this loudly instead of quietly re-opening the lane.
    end_slot_now(&shut, &slot).await;

    let (status, answer) = send(
        &shut,
        post(
            &format!("/v1/slots/{slot}/confirm"),
            Some(&token),
            &json!({ "buyer": "" }),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the slot's own buyer must still release it: {answer}"
    );
    assert!(answer.contains("released"), "{answer}");
}

/// Moves a slot's window into the past, so a test about a CREDENTIAL is not also a test about a
/// clock.
///
/// Both ends move, keeping the block's duration: `slot_window` derives the block from
/// `end - start`, and that duration chooses the refusal window's length (2 h under an 8 h block,
/// 24 h at or above). A helper that moved only `end_at` would hand the release rules a slot whose
/// block had silently grown, which is a different sale.
async fn end_slot_now(state: &AppState, slot: &str) {
    let pool = state.pool.as_ref().expect("a pool");
    sqlx::query(
        "UPDATE p_auction.slot
            SET start_at = start_at - (end_at - now()) - interval '1 minute',
                end_at   = now() - interval '1 minute'
          WHERE id = $1",
    )
    .bind(slot)
    .execute(pool)
    .await
    .expect("age the slot past its end");
}

/// `resolve` is the one lane a session cannot make safe: it is a staff decision that moves money
/// either way, and no account can be staff. Under the flag it is `403` for everyone — including
/// the signed-in buyer, who is precisely the person a session check would have let through to
/// resolve their own dispute.
#[tokio::test]
async fn resolve_shuts_entirely_rather_than_trusting_a_session() {
    let Some(open) = app_state(false).await else {
        return;
    };
    let mut shut = open.clone();
    shut.require_auth = true;

    // The control: while the flag is off the route answers a real verdict on a slot nobody sold,
    // so the refusal below is the gate rather than a dead route or an unparsed body.
    let (status, answer) = send(
        &open,
        post(
            &format!("/v1/slots/{}/resolve", unique("nosuch")),
            None,
            &json!({ "upheld": true }),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "the control: resolve is live and unauthenticated today: {answer}"
    );

    // The SAME request, flag on. One request, two postures, one difference — anything else (a
    // different path, a different credential) would let both assertions pass for reasons that have
    // nothing to do with the flag, which is the trap this file's own rule at the top names.
    let (status, answer) = send(
        &shut,
        post(
            &format!("/v1/slots/{}/resolve", unique("nosuch")),
            None,
            &json!({ "upheld": true }),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "the same request the control just answered 404 is now shut: {answer}"
    );

    // And a session does NOT open it — the point of choosing 403 over 401. A signed-in stranger,
    // including a disputing buyer, must not be able to resolve a dispute in their own favour
    // while no account can carry a staff role.
    let (token, _) = sign_in(&shut, &unique("disputer"), None).await;
    let (status, answer) = send(
        &shut,
        post(
            &format!("/v1/slots/{}/resolve", unique("nosuch")),
            Some(&token),
            &json!({ "upheld": true }),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "a session is not a staff role: {answer}"
    );
}

/// The rate limit reaches the CLIENT as a 429, not just the database as a refused insert.
///
/// `issue_login` refusing is half a feature. If the handler flattens that into the same 422 it uses
/// for "that does not look like an e-mail address", then a browser, a retrying script and a person
/// reading the message all learn the wrong thing — and the natural response to 422 is to fix the
/// input and try again immediately, which is precisely the traffic the limit exists to stop.
///
/// This drives the assembled router, so it fails if the mapping is missing even when every test in
/// `ever-now-auth` is green.
#[tokio::test]
async fn the_login_rate_limit_reaches_the_caller_as_429() {
    let Some(state) = app_state(false).await else {
        return;
    };
    let email = format!(
        "ratelimited-{}@example.test",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default()
    );
    let body = json!({ "email": email });

    // ── Control: the allowance really is granted ────────────────────────────────────────────────
    // Without this, a handler that returned 429 to everybody would satisfy the assertion below.
    for attempt in 1..=ever_now_auth::LOGIN_ISSUE_LIMIT {
        let (status, text) = send(&state, post("/v1/auth/login", None, &body)).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "link {attempt} of {} must be issued: {text}",
            ever_now_auth::LOGIN_ISSUE_LIMIT
        );
    }

    let (status, text) = send(&state, post("/v1/auth/login", None, &body)).await;
    assert_eq!(
        status,
        StatusCode::TOO_MANY_REQUESTS,
        "past the allowance the caller must be told to wait, not told its request was malformed: {text}"
    );
    assert!(
        !text.to_lowercase().contains("account") && !text.to_lowercase().contains("unknown"),
        "the refusal must not disclose whether that address has an account — it would turn the \
         limit into an account oracle for anyone willing to hit it: {text}"
    );
}

/// A closed lane must refuse a credential-free caller BEFORE it looks at the body.
///
/// # The defect
///
/// Both `market::place_bid` and `claims::place` document this ordering in as many words — *"the
/// closed lane refuses next, before the body is looked at: a credential-free caller must not be
/// able to learn which bodies would have been well-formed by reading the difference between a 401
/// and a 422"*. Both then took the body as `Json<T>` in the handler signature.
///
/// Axum runs a body extractor BEFORE the handler's first line. So the documented ordering was not
/// the ordering that ran: an anonymous caller got `422 unknown field …` naming the field it got
/// wrong, and could map the whole body shape of a lane it has no authority on, one guess at a
/// time.
///
/// # What this holds, and the control that makes it mean something
///
/// The malformed body is the same in both postures. With the gate SHUT the answer must be the
/// gate's `401`; with the gate OPEN the very same bytes must still be rejected as `422`, which is
/// what proves the body really is malformed and that the `401` above was the gate refusing rather
/// than the request being fine. Without that pairing this test would pass against a handler that
/// rejected every request for any reason at all.
#[tokio::test]
async fn a_closed_lane_refuses_before_it_reads_the_body() {
    let Some(open) = app_state(false).await else {
        return;
    };
    let mut shut = open.clone();
    shut.require_auth = true;

    // Well-formed JSON, wrong shape: `deny_unknown_fields` on both body types rejects it, and the
    // field name is exactly what an anonymous caller must not be able to confirm.
    let malformed = json!({ "nonsense_field": "probe", "amount_minor": 500 });

    for (lane, path) in [
        ("bid", format!("/v1/sellers/{}/bids", unique("bodyblind"))),
        (
            "rank claim",
            format!("/v1/tags/{}/claims", unique("bodyblind")),
        ),
    ] {
        // Gate SHUT: the caller learns it has no authority here, and nothing else.
        let (status, answer) = send(&shut, post(&path, None, &malformed)).await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "the {lane} lane must refuse a credential-free caller before parsing its body, or the \
             401/422 difference maps the body shape of a lane they cannot use: {answer}"
        );
        assert!(
            !answer.contains("nonsense_field") && !answer.contains("unknown field"),
            "the {lane} refusal names the field the caller got wrong, which is the disclosure \
             itself: {answer}"
        );

        // 🔑 THE CONTROL. Same bytes, gate open — it must still be refused as a bad body. If this
        // came back 200 the body was acceptable all along and the 401 above proved nothing.
        let (status, answer) = send(&open, post(&path, None, &malformed)).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "with the gate open the same body must still be rejected as malformed, or the \
             assertion above is not about ordering at all: {answer}"
        );
    }
}

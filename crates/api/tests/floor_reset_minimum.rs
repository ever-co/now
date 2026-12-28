// SPDX-License-Identifier: Apache-2.0
//! `PUT /v1/sellers/{seller}/floor` against the minimum sale (D55) and the listing's currency (D72).
//!
//! D9 let a seller reset their floor "to ANY value — lower (even $1)". D55 then put a $5 minimum on
//! every sale, and the listing route has refused a sub-minimum floor ever since
//! (`listing_rules.rs::a_floor_under_the_minimum_sale_is_refused_and_nothing_is_half_applied`). The
//! reset route did not: it answered `204` to $1, stored it, and the next lapse applied it — so the
//! floor the settings form refused was one documented `PUT` away, and the matrix went on greying
//! rungs against a minimum the seller's own floor was already under.
//!
//! Three things are held here, each beside the control that proves its assertion can fail:
//!
//! 1. **A reset under the minimum is `422` with the listing route's own refusal, and stores
//!    nothing.** Control: exactly $5.00 is `204` and IS stored. Without it a route that refused
//!    every reset would pass.
//! 2. **A reset in a currency other than the listing's is `422` and stores nothing** (D72 §2: a
//!    mixed write is refused, never converted). Control: the same reset, after only the listing's
//!    currency changed, is recorded.
//! 3. **A sub-minimum reset ALREADY stored — written before the route refused it — never lands at a
//!    lapse, and the refusal is a WARN under a stable target naming the listing, not a silent
//!    skip.** Control: a reset of exactly the minimum, stored the same way, lands, and logs nothing
//!    under that target.
//!
//! Every assertion reads this test's own sellers by handle, so a shared database with other suites
//! running cannot move a number here.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use ever_now_api::{AppState, plugins, router};
use ever_now_auth::{claim_handle, create_session, issue_login, verify_login};
use ever_now_db::{PgPool, apply as apply_migrations, connect};
use ever_now_plugin_auction::{floor::REFUSED_RESET_TARGET, service};
use ever_now_realtime::Hub;
use serde_json::{Value, json};
use sqlx::Acquire as _;
use time::OffsetDateTime;
use tower::ServiceExt as _;
use tracing::instrument::WithSubscriber as _;

/// One pool per test, never shared: `sqlx` keeps background tasks on the runtime that built the
/// pool, and every `#[tokio::test]` builds its own.
async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — the floor reset is a money path"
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

/// The launch posture, which is the only posture a deployment can be in (D77).
async fn app_state() -> Option<AppState> {
    let mut state = AppState::new(Hub::new()).with_pool(pool().await?);
    state.require_auth = true;
    Some(state)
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

/// A live session, minted the way `/v1/auth/verify` mints one — on a claimed handle when `claim`
/// is set, as a plain buyer when it is not. Returns `(handle, session token)`.
async fn session(state: &AppState, label: &str, claim: bool) -> (String, String) {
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
    if claim {
        claim_handle(&mut tx, &account.id, &handle)
            .await
            .expect("a handle");
    }
    let session = create_session(&mut tx, &account.id, now)
        .await
        .expect("a session");
    tx.commit().await.expect("commit");
    (handle, session.raw)
}

async fn put_listing(
    state: &AppState,
    handle: &str,
    token: &str,
    floor_minor: i64,
) -> (StatusCode, String) {
    let body = json!({
        "block_minutes": 60,
        "floor_minor": floor_minor,
        "currency": "USD",
        "lead_minutes": 0,
        "escrow": false,
    });
    send(
        state,
        build(
            "PUT",
            &format!("/v1/sellers/{handle}/listing"),
            Some(token),
            Some(&body),
        ),
    )
    .await
}

async fn put_floor(
    state: &AppState,
    handle: &str,
    token: &str,
    floor_minor: i64,
    currency: &str,
) -> (StatusCode, String) {
    send(
        state,
        build(
            "PUT",
            &format!("/v1/sellers/{handle}/floor"),
            Some(token),
            Some(&json!({ "floor_minor": floor_minor, "currency": currency })),
        ),
    )
    .await
}

/// `(floor_minor, pending_floor_minor)` for one listing, straight off the row — the thing a
/// boundary will read, rather than any projection of it.
async fn listing_floor(state: &AppState, handle: &str) -> (i64, Option<i64>) {
    sqlx::query_as::<_, (i64, Option<i64>)>(
        "SELECT floor_minor, pending_floor_minor FROM p_auction.listing WHERE seller = $1",
    )
    .bind(handle)
    .fetch_one(state.pool.as_ref().expect("a pool"))
    .await
    .unwrap_or_else(|error| panic!("no listing row for {handle}: {error}"))
}

/// A listed seller whose first buy-now has sold, so a round with no bids is open on the next slot.
async fn seller_with_an_open_round(state: &AppState, label: &str) -> String {
    let (handle, token) = session(state, label, true).await;
    let (status, body) = put_listing(state, &handle, &token, 6_000).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "listing said: {body}");
    let (_, buyer) = session(state, "buyer", false).await;
    let bid = json!({
        "bidder": "ignored-under-the-gate",
        "amount_minor": 6_000,
        "currency": "USD",
        "idempotency_key": unique("bid"),
    });
    let (status, answer) = send(
        state,
        build(
            "POST",
            &format!("/v1/sellers/{handle}/bids"),
            Some(&buyer),
            Some(&bid),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "the seeding bid said: {answer}");
    let placed: Value = serde_json::from_str(&answer).expect("a JSON bid answer");
    assert_eq!(
        placed["outcome"], "won",
        "a buy-now at the floor wins: {answer}"
    );
    handle
}

/// An in-memory sink for one future's log lines, as JSON — so an assertion can ask for a level, a
/// target and a field rather than grepping prose.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl io::Write for Captured {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .expect("the log buffer")
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Captured {
    type Writer = Self;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

impl Captured {
    fn lines(&self) -> Vec<Value> {
        let bytes = self.0.lock().expect("the log buffer").clone();
        String::from_utf8_lossy(&bytes)
            .lines()
            .map(|line| serde_json::from_str(line).expect("a JSON log line"))
            .collect()
    }

    /// The refusal lines naming `handle` under the stable target.
    fn refusals_for(&self, handle: &str) -> Vec<Value> {
        self.lines()
            .into_iter()
            .filter(|line| {
                line["target"] == REFUSED_RESET_TARGET && line["fields"]["listing"] == handle
            })
            .collect()
    }
}

/// Stores `pending_minor` as a reset directly, as a `PUT` without the minimum check would, then
/// closes the seller's bid-less round through the same `service::close_due` the worker's
/// `auction.close` job calls.
async fn lapse_with_a_stored_reset(
    state: &AppState,
    handle: &str,
    pending_minor: i64,
    logs: &Captured,
) {
    let pool = state.pool.as_ref().expect("a pool");
    // Written by SQL on purpose: the route refuses this value, but a row written before the
    // refusal can still hold it, and such rows are exactly what the boundary has to cope with.
    sqlx::query("UPDATE p_auction.listing SET pending_floor_minor = $2 WHERE seller = $1")
        .bind(handle)
        .bind(pending_minor)
        .execute(pool)
        .await
        .expect("store a pending reset");
    sqlx::query(
        "UPDATE p_auction.round SET scheduled_close = now() - interval '1 second'
          WHERE seller = $1 AND status = 'open'",
    )
    .bind(handle)
    .execute(pool)
    .await
    .expect("make the round due");

    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(logs.clone())
        .finish();
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    let closed = service::close_due(&mut tx, handle, None)
        .with_subscriber(subscriber)
        .await
        .expect("the close runs")
        .into_placed();
    tx.commit().await.expect("commit");
    let closed = closed.expect("a due round closes");
    assert_eq!(
        closed.response["outcome"], "lapsed",
        "nobody bid, so the round lapses: {}",
        closed.response
    );
}

#[tokio::test]
async fn a_reset_under_the_minimum_sale_is_refused_like_the_listing_form_and_stores_nothing() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = session(&state, "floor-min", true).await;
    let (status, body) = put_listing(&state, &handle, &token, 6_000).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "listing said: {body}");

    // D9's own example, then one cent under the line.
    for under in [100, 499] {
        let (status, body) = put_floor(&state, &handle, &token, under, "USD").await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "a reset to {under} minor units is under the $5.00 minimum sale — got: {body}"
        );
        assert!(
            body.contains("minimum sale") && body.contains("5.00 USD"),
            "the refusal names the minimum a seller has to reach: {body}"
        );
        assert_eq!(
            listing_floor(&state, &handle).await,
            (6_000, None),
            "a refused reset stores nothing for a boundary to apply later"
        );
    }

    // One refusal, not two that happen to agree today: the listing route answers the same floor
    // with the byte-identical sentence, because both call the same function.
    let (listing_status, listing_body) = put_listing(&state, &handle, &token, 499).await;
    let (floor_status, floor_body) = put_floor(&state, &handle, &token, 499, "USD").await;
    assert_eq!(listing_status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(floor_status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        floor_body, listing_body,
        "the reset and the listing refuse a sub-minimum floor with one refusal"
    );

    // The control: exactly the minimum is a legitimate reset, and it is recorded.
    let (status, body) = put_floor(&state, &handle, &token, 500, "USD").await;
    assert_eq!(
        status,
        StatusCode::NO_CONTENT,
        "$5.00 is the minimum, not under it: {body}"
    );
    assert_eq!(
        listing_floor(&state, &handle).await,
        (6_000, Some(500)),
        "an accepted reset is pending, not applied"
    );
}

#[tokio::test]
async fn a_reset_in_another_currency_from_the_listing_is_refused_not_re_denominated() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = session(&state, "floor-cur", true).await;
    let (status, body) = put_listing(&state, &handle, &token, 6_000).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "listing said: {body}");

    // A code this build cannot name is refused before anything else is read. It is here so the
    // acceptance case "EUR on a USD listing" is pinned.
    let (status, body) = put_floor(&state, &handle, &token, 600, "EUR").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(listing_floor(&state, &handle).await, (6_000, None));

    // The currency half. The pending column has no currency of its own and is read back in the
    // LISTING's, so a USD reset on a listing priced in another currency, if stored, would be
    // spent as that currency's number, one-to-one. The listing is given another currency directly,
    // because this build can only write USD through the route.
    let pool = state.pool.as_ref().expect("a pool");
    sqlx::query("UPDATE p_auction.listing SET currency = 'EUR' WHERE seller = $1")
        .bind(&handle)
        .execute(pool)
        .await
        .expect("price the listing in EUR");
    let (status, body) = put_floor(&state, &handle, &token, 600, "USD").await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "a USD reset on an EUR listing is a mixed write (D72 §2): {body}"
    );
    assert!(
        body.contains("EUR"),
        "the refusal names the listing's currency: {body}"
    );
    assert_eq!(
        listing_floor(&state, &handle).await,
        (6_000, None),
        "a refused mixed-currency reset stores nothing"
    );

    // The control: the same request once the currencies agree is recorded.
    sqlx::query("UPDATE p_auction.listing SET currency = 'USD' WHERE seller = $1")
        .bind(&handle)
        .execute(pool)
        .await
        .expect("price the listing back in USD");
    let (status, body) = put_floor(&state, &handle, &token, 600, "USD").await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(listing_floor(&state, &handle).await, (6_000, Some(600)));
}

#[tokio::test]
async fn a_stored_reset_under_the_minimum_never_lands_at_a_lapse_and_is_logged_not_skipped() {
    let Some(state) = app_state().await else {
        return;
    };

    // ── The defect's shape: $1 stored before the route refused it ───────────────────────────────
    let refused = seller_with_an_open_round(&state, "floor-lap").await;
    assert_eq!(
        listing_floor(&state, &refused).await,
        (6_000, None),
        "the buy-now ratcheted the floor to the sale and left nothing pending"
    );
    let logs = Captured::default();
    lapse_with_a_stored_reset(&state, &refused, 100, &logs).await;
    assert_eq!(
        listing_floor(&state, &refused).await,
        (6_000, None),
        "the $60 floor stands, and the refused reset is spent rather than left to fire later"
    );
    let lines = logs.refusals_for(&refused);
    assert_eq!(
        lines.len(),
        1,
        "exactly one refusal under `{REFUSED_RESET_TARGET}` names this listing; everything captured: {:?}",
        logs.lines()
    );
    let line = &lines[0];
    assert_eq!(line["level"], "WARN", "{line}");
    assert_eq!(line["fields"]["pending_floor_minor"], 100, "{line}");
    assert_eq!(line["fields"]["floor_minor"], 6_000, "{line}");
    assert_eq!(line["fields"]["minimum_minor"], 500, "{line}");

    // ── The control: exactly the minimum, stored the same way, lands ────────────────────────────
    let applied = seller_with_an_open_round(&state, "floor-ok").await;
    let logs = Captured::default();
    lapse_with_a_stored_reset(&state, &applied, 500, &logs).await;
    assert_eq!(
        listing_floor(&state, &applied).await,
        (500, None),
        "a reset at the minimum is the seller's to make, and it lands whole at a lapse"
    );
    assert!(
        logs.refusals_for(&applied).is_empty(),
        "an applied reset is not reported as refused: {:?}",
        logs.lines()
    );
    // And the capture itself works — a sink that recorded nothing would pass the line above. The
    // refused seller's close wrote a line through the same plumbing, so an empty capture here is
    // about THIS close, not about the harness.
}

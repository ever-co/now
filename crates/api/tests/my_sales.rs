// SPDX-License-Identifier: Apache-2.0
//! D86 at the API boundary: what a seller may see about their buyer, and when.
//!
//! `crates/api/src/my.rs` promises three things that only a real database can demonstrate, and
//! this file is what its doc comment points at:
//!
//! 1. **The buyer's account ULID is absent from the sales payload** — not redacted at render
//!    time, not tucked into a `data-` attribute: absent. D86 consequence 1 calls an internal
//!    identifier shown to a user a leak "whatever else is displayed beside it".
//! 2. **The address appears only after settlement**, gated on the one stored fact
//!    (`p_auction.slot.contact_exchanged_at`) that the settlement pass writes, and on nothing
//!    else. Before it, `buyer_contact` is `null`.
//! 3. **The relay opens on that same fact** — one definition of "settled" for the disclosure and
//!    for the channel, because two definitions would eventually disagree, and the direction they
//!    would disagree in is a channel to a stranger about a payment that never happened.
//!
//! # Why the fixtures are written with SQL rather than through the engine
//!
//! The engine's own path is covered by `crates/plugins/auction` and by the integration suite. The
//! question here is what the HTTP surface DISCLOSES for a given database state, so the state is
//! set directly and varied one column at a time. That is what makes "before settlement" and
//! "after settlement" the same row, differing only in the column the rule is about.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use axum::body::Body;
use axum::http::{Request, StatusCode};
use ever_now_api::{AppState, router};
use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_api::MigrationSet;
use ever_now_realtime::Hub;
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use tower::ServiceExt as _;
use ulid::Ulid;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — D86's disclosure gate \
             is a product surface and must not be skipped silently"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    // Every schema `/v1/my/overview` touches in one pass: it is deliberately ONE endpoint, so a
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

/// A seller with a listing, an open round, and one sold slot. Returns `(handle, slot_id, round)`.
async fn sale(conn: &mut PgConnection, seller: &str, buyer: &str) -> (String, String) {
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
    (slot, round)
}

/// Marks the sale settled — the single stored fact every disclosure in D86 reads.
async fn settle(conn: &mut PgConnection, slot: &str) {
    sqlx::query("UPDATE p_auction.slot SET contact_exchanged_at = now() WHERE id = $1")
        .bind(slot)
        .execute(&mut *conn)
        .await
        .expect("settle");
}

fn state(pool: &PgPool) -> AppState {
    AppState::new(Hub::new()).with_pool(pool.clone())
}

async fn send(state: &AppState, request: Request<Body>) -> (StatusCode, String) {
    let response = router(state.clone())
        .oneshot(request)
        .await
        .expect("the router cannot fail");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 512 * 1024)
        .await
        .expect("a response body");
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// The dashboard's one fetch, as the account holding `token`.
async fn overview(state: &AppState, token: &str) -> Value {
    let request = Request::builder()
        .uri("/v1/my/overview")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .expect("a well-formed request");
    let (status, body) = send(state, request).await;
    assert_eq!(status, StatusCode::OK, "overview failed: {body}");
    serde_json::from_str(&body).expect("json")
}

/// **D86: the address is disclosed at settlement and not one moment before.**
///
/// One row, one column varied. Everything else about the request — the session, the route, the
/// seller, the buyer — is identical across the two halves, so the only thing that can explain a
/// difference in what is disclosed is `contact_exchanged_at`.
#[tokio::test]
async fn a_sale_discloses_the_buyers_contact_only_after_settlement() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let seller_handle = unique("d86api");
    let buyer_email = format!("{}@example.test", unique("api-buyer"));
    let buyer_handle = unique("apibuyer");
    let (buyer_id, _) = account_with_session(&mut conn, &buyer_email, Some(&buyer_handle)).await;
    let (_, seller_token) = account_with_session(
        &mut conn,
        &format!("{}@example.test", unique("api-seller")),
        Some(&seller_handle),
    )
    .await;
    let (slot, _) = sale(&mut conn, &seller_handle, &buyer_id).await;
    let state = state(&pool);

    // ---- Before settlement.
    let before = overview(&state, &seller_token).await;
    let sales = before["sales"].as_array().expect("a sales array");
    let row = sales
        .iter()
        .find(|row| row["id"] == json!(slot))
        .expect("the seller sees their own sale");
    assert_eq!(
        row["buyer_contact"],
        Value::Null,
        "nothing about the buyer is disclosed before settlement: {row}"
    );
    assert_eq!(row["settled"], json!(false));

    // The ULID is absent from the WHOLE payload, not merely from the field that was checked —
    // a serialiser that carried it under any other name would be the same leak.
    let before_text = serde_json::to_string(&before).expect("serialise");
    assert!(
        !before_text.contains(&buyer_id),
        "D86.1: the buyer's account ULID must appear nowhere in the seller's payload"
    );
    // **The control for that absence.** `!contains(id)` is trivially true of an empty response,
    // of a 404 body, and of a payload that failed to include the sale at all. The slot the seller
    // IS entitled to see must be present in the same text, so the ULID's absence is a decision.
    assert!(
        before_text.contains(&slot),
        "the sale itself must be in the payload, or the ULID assertion above proves nothing"
    );

    // ---- The same row, settled.
    settle(&mut conn, &slot).await;
    let after = overview(&state, &seller_token).await;
    let row = after["sales"]
        .as_array()
        .expect("a sales array")
        .iter()
        .find(|row| row["id"] == json!(slot))
        .expect("the sale is still there")
        .clone();
    assert_eq!(row["settled"], json!(true));
    assert_eq!(
        row["buyer_contact"]["email"],
        json!(buyer_email),
        "D86.1: the seller is given the buyer's email at settlement: {row}"
    );
    assert_eq!(
        row["buyer_contact"]["handle"],
        json!(buyer_handle),
        "D86.3: and their handle, when they have one: {row}"
    );
    // Settlement discloses an ADDRESS. It does not disclose an internal identifier.
    let after_text = serde_json::to_string(&after).expect("serialise");
    assert!(
        !after_text.contains(&buyer_id),
        "D86.1 holds after settlement too: the ULID is never the disclosure"
    );
}

/// D86 consequence 6: an absent handle is `null`, never an empty string and never the ULID.
#[tokio::test]
async fn a_buyer_without_a_handle_is_disclosed_as_a_null_not_a_fallback() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let seller_handle = unique("d86nohandle");
    let buyer_email = format!("{}@example.test", unique("nohandle-buyer"));
    // The common case: `handle` is NULL until first listing.
    let (buyer_id, _) = account_with_session(&mut conn, &buyer_email, None).await;
    let (_, seller_token) = account_with_session(
        &mut conn,
        &format!("{}@example.test", unique("nohandle-seller")),
        Some(&seller_handle),
    )
    .await;
    let (slot, _) = sale(&mut conn, &seller_handle, &buyer_id).await;
    settle(&mut conn, &slot).await;

    let state = state(&pool);
    let body = overview(&state, &seller_token).await;
    let row = body["sales"]
        .as_array()
        .expect("sales")
        .iter()
        .find(|row| row["id"] == json!(slot))
        .expect("the sale")
        .clone();

    assert_eq!(
        row["buyer_contact"]["email"],
        json!(buyer_email),
        "the address is still disclosed: {row}"
    );
    assert_eq!(
        row["buyer_contact"]["handle"],
        Value::Null,
        "an absent handle is null — not \"\", and above all not the ULID: {row}"
    );
    assert!(
        !serde_json::to_string(&body)
            .expect("serialise")
            .contains(&buyer_id),
        "the fallback D86 consequence 6 forbids is exactly the ULID"
    );
}

/// The relay is gated on the same stored fact, and a stranger cannot tell a slot from a fiction.
#[tokio::test]
async fn the_relay_opens_at_settlement_and_tells_a_stranger_nothing() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let seller_handle = unique("relayapi");
    let (buyer_id, buyer_token) = account_with_session(
        &mut conn,
        &format!("{}@example.test", unique("relay-buyer")),
        None,
    )
    .await;
    let (_, seller_token) = account_with_session(
        &mut conn,
        &format!("{}@example.test", unique("relay-seller")),
        Some(&seller_handle),
    )
    .await;
    let (_, stranger_token) = account_with_session(
        &mut conn,
        &format!("{}@example.test", unique("relay-stranger")),
        Some(&unique("relaystranger")),
    )
    .await;
    let (slot, _) = sale(&mut conn, &seller_handle, &buyer_id).await;
    let state = state(&pool);

    let post = |token: &str, slot: &str, body: &str| {
        Request::builder()
            .method("POST")
            .uri(format!("/v1/my/slots/{slot}/relay"))
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {token}"))
            .body(Body::from(json!({ "body": body }).to_string()))
            .expect("a well-formed request")
    };

    // Before settlement the thread does not exist yet — and the refusal says why.
    let (status, body) = send(&state, post(&seller_token, &slot, "are we still on?")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(
        body.contains("has not settled"),
        "the refusal explains: {body}"
    );

    // A stranger gets the SAME answer for a real slot as for one that never existed. A distinct
    // "not yours" would make slot ids probeable, and a slot id joins to a buyer's account.
    let absent = Ulid::new().to_string();
    let on_a_real_slot = send(&state, post(&stranger_token, &slot, "hello")).await;
    let on_an_invented_one = send(&state, post(&stranger_token, &absent, "hello")).await;
    assert_eq!(on_a_real_slot.0, StatusCode::NOT_FOUND);
    // Status AND body, compared whole: a difference in either is the oracle a prober needs.
    assert_eq!(
        on_a_real_slot, on_an_invented_one,
        "an existing slot and an invented one must be indistinguishable to a non-party"
    );

    // ---- Settled: the same request from the same seller now lands.
    settle(&mut conn, &slot).await;
    let (status, body) = send(&state, post(&seller_token, &slot, "are we still on?")).await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "the identical request succeeds once the sale has settled: {body}"
    );

    // The buyer reads the thread and sees the seller's message as theirs-to-read, not as their own.
    let read = Request::builder()
        .uri(format!("/v1/my/slots/{slot}/relay"))
        .header("authorization", format!("Bearer {buyer_token}"))
        .body(Body::empty())
        .expect("a well-formed request");
    let (status, body) = send(&state, read).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let thread: Value = serde_json::from_str(&body).expect("json");
    assert_eq!(thread["you_are"], json!("buyer"));
    assert_eq!(thread["open"], json!(true));
    let messages = thread["messages"].as_array().expect("messages");
    assert_eq!(messages.len(), 1, "one message in the thread: {body}");
    assert_eq!(messages[0]["body"], json!("are we still on?"));
    assert_eq!(
        messages[0]["mine"],
        json!(false),
        "the buyer did not write it"
    );

    // **The control for the stranger's 404.** Both `NOT_FOUND` assertions above would hold if the
    // route were simply broken for everyone. The two successful calls in this same test — from
    // the seller and the buyer, on the same slot — are what make the stranger's 404 a decision
    // about authority rather than a dead endpoint.
    let stranger_after = send(&state, post(&stranger_token, &slot, "hello")).await;
    assert_eq!(
        stranger_after.0,
        StatusCode::NOT_FOUND,
        "settlement opens the thread to its PARTIES, not to the world"
    );
}

/// A `ever_now_rail_call` row, so a money-state assertion on the bids panel has a fact under it.
async fn insert_rail_call(
    conn: &mut PgConnection,
    movement_key: &str,
    state: &str,
    resolution: Option<&str>,
) {
    sqlx::query(
        "INSERT INTO ever_now_rail_call
             (movement_key, entry_id, entry_ulid, op, rail, plugin, command, state,
              idempotency_key, resolution_kind, resolved_at)
         VALUES ($1, 0, $2, 'refund', 'fake', 'auction', '{}'::jsonb, $3, $2, $4,
                 CASE WHEN $4::text IS NULL THEN NULL ELSE now() END)",
    )
    .bind(movement_key)
    .bind(Ulid::new().to_string())
    .bind(state)
    .bind(resolution)
    .execute(&mut *conn)
    .await
    .expect("rail call insert");
}

/// One displaced bid on an open round, with its money booked at `movement_key`.
async fn outbid_bid(conn: &mut PgConnection, round: &str, bidder: &str, movement_key: &str) {
    sqlx::query(
        "INSERT INTO p_auction.bid
             (id, round_id, bidder, amount_minor, charged_minor, currency, outcome, placed_at,
              outbid_movement_key)
         VALUES ($1, $2, $3, 7000, 7350, 'USD', 'outbid', now(), $4)",
    )
    .bind(Ulid::new().to_string())
    .bind(round)
    .bind(bidder)
    .bind(movement_key)
    .execute(&mut *conn)
    .await
    .expect("bid insert");
}

/// **Matrix row 11: the bids panel states where the money is, and what a rebid costs.**
///
/// Two properties that a page cannot supply for itself:
///
/// - `money_state` is the sentence `MoneyPosition::line` produces from the movement's
///   `ever_now_rail_call` row — the SAME function the outbid mail calls, which is what stops the two
///   surfaces wording one fact two ways.
/// - `rebid_minor` is computed server-side, because the bid increment is server configuration
///   (D72 §2.7). A page that guessed it would offer a bid the API then refuses.
#[tokio::test]
async fn the_bids_panel_states_the_money_position_and_quotes_a_rebid() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let seller_handle = unique("bidsapi");
    let (bidder_id, bidder_token) = account_with_session(
        &mut conn,
        &format!("{}@example.test", unique("bids-bidder")),
        None,
    )
    .await;
    let (winner_id, _) = account_with_session(
        &mut conn,
        &format!("{}@example.test", unique("bids-winner")),
        None,
    )
    .await;
    let (_, round) = sale(&mut conn, &seller_handle, &winner_id).await;

    // A refund the rail has NOT answered yet: the honest state is "asked for, not arrived".
    let in_flight = format!("money.refund|auction:{}", unique("inflight"));
    insert_rail_call(&mut conn, &in_flight, "in_flight", None).await;
    outbid_bid(&mut conn, &round, &bidder_id, &in_flight).await;

    let state = state(&pool);
    let body = overview(&state, &bidder_token).await;
    let bids = body["bids"].as_array().expect("a bids array");
    assert_eq!(bids.len(), 1, "the bidder sees their own bid: {body}");
    let bid = &bids[0];

    assert_eq!(bid["outcome"], json!("outbid"));
    assert_eq!(
        bid["money_position"],
        json!("in_flight"),
        "the machine token comes from the rail row: {bid}"
    );
    let line = bid["money_state"].as_str().expect("a money-state line");
    assert!(
        line.contains("$73.50"),
        "the line quotes the CHARGE that comes back, not the bare bid: {line}"
    );
    assert!(
        !line.contains("has reached"),
        "an unanswered refund must not claim the money arrived: {line}"
    );

    // One-tap rebid: the increment above the round's current leader, from the server.
    let rebid = bid["rebid_minor"].as_i64().expect("a rebid quote");
    assert!(
        rebid > 9000,
        "a rebid must exceed the standing leader of 9000: {rebid}"
    );

    // **The control.** Every assertion above would hold on a panel that hard-coded one sentence
    // and one number. The SAME bid, with the rail row moved to settled, must say the opposite —
    // which is only possible if the panel reads the row.
    sqlx::query(
        "UPDATE ever_now_rail_call SET state = 'succeeded', resolution_kind = 'refund_settled',
                resolved_at = now() WHERE movement_key = $1",
    )
    .bind(&in_flight)
    .execute(&mut *conn)
    .await
    .expect("resolve");
    let after = overview(&state, &bidder_token).await;
    let bid = &after["bids"].as_array().expect("bids")[0];
    assert_eq!(bid["money_position"], json!("settled"));
    let line = bid["money_state"].as_str().expect("a money-state line");
    assert!(
        line.contains("has reached the card you paid with"),
        "the settled row is the only one that may claim the arrival: {line}"
    );
}

/// A bid whose displacement predates the movement column says nothing rather than something kind.
///
/// This is the honest-silence case, and it is worth its own test because the tempting bug is to
/// render a cheerful default — "your money is on its way back" — for a bid this build cannot look
/// up. `money_state` must be `null`, and the page must have a branch for it.
#[tokio::test]
async fn a_bid_with_no_movement_on_record_states_no_money_position_at_all() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let seller_handle = unique("legacybids");
    let (bidder_id, bidder_token) = account_with_session(
        &mut conn,
        &format!("{}@example.test", unique("legacy-bidder")),
        None,
    )
    .await;
    let (winner_id, _) = account_with_session(
        &mut conn,
        &format!("{}@example.test", unique("legacy-winner")),
        None,
    )
    .await;
    let (_, round) = sale(&mut conn, &seller_handle, &winner_id).await;

    // Outbid, with no `outbid_movement_key`: the shape of every row written before the column.
    sqlx::query(
        "INSERT INTO p_auction.bid
             (id, round_id, bidder, amount_minor, currency, outcome, placed_at)
         VALUES ($1, $2, $3, 7000, 'USD', 'outbid', now())",
    )
    .bind(Ulid::new().to_string())
    .bind(&round)
    .bind(&bidder_id)
    .execute(&mut *conn)
    .await
    .expect("legacy bid");

    let state = state(&pool);
    let body = overview(&state, &bidder_token).await;
    let bid = &body["bids"].as_array().expect("bids")[0];

    assert_eq!(bid["outcome"], json!("outbid"));
    assert_eq!(
        bid["money_state"],
        Value::Null,
        "a movement this build cannot look up produces NO sentence, not a reassuring one: {bid}"
    );
    assert_eq!(bid["money_position"], Value::Null);

    // **The control.** `money_state == null` is also what a panel that never populates the field
    // returns. The rebid quote — computed from the same row, in the same handler — must still be
    // there, so the null is about the missing MOVEMENT and not about a dead panel.
    assert!(
        bid["rebid_minor"]
            .as_i64()
            .is_some_and(|minor| minor > 9000),
        "the rest of the row is populated, so the null above is a decision: {bid}"
    );
}

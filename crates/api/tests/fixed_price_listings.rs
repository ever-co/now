// SPDX-License-Identifier: Apache-2.0
//! Fixed-price listings through the API (spec 037; D122) — the listing write, the direct
//! purchase lane, the market read and MCP, on real Postgres under the launch posture (D77).
//!
//! Each acceptance row here sits beside its known-good control in the same test: a refusal that
//! has no "and the neighbouring write is accepted" proves only that the route refuses everything.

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
use ever_now_auth::{claim_handle, create_session, issue_login, verify_login};
use ever_now_core::{Currency, Money};
use ever_now_db::{PgPool, apply as apply_migrations, connect};
use ever_now_plugin_auction::engine::{AuctionPolicy, BidRequest};
use ever_now_plugin_auction::{MANIFEST, service, store};
use ever_now_plugin_host::{MoneyScope, apply};
use ever_now_plugin_profiles::members::{self, MemberRate, NewMember};
use ever_now_realtime::Hub;
use serde_json::{Value, json};
use sqlx::Acquire as _;
use time::OffsetDateTime;
use tower::ServiceExt as _;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — fixed-price sales are \
             a money path"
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
    let bytes = axum::body::to_bytes(response.into_body(), 512 * 1024)
        .await
        .expect("a response body");
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// A live session on a claimed handle.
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

/// A buyer with a session and no handle.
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

/// A fixed-price body: `list_minor` an hour, `block_minutes` blocks, offers as `(hours, bps)`.
fn fixed(block_minutes: i64, list_minor: i64, offers: &[(i32, i32)]) -> Value {
    json!({
        "block_minutes": block_minutes,
        "floor_minor": 2_900,
        "currency": "USD",
        "mode": "fixed_price",
        "list_price_minor": list_minor,
        "offers": offers
            .iter()
            .map(|(hours, discount_bps)| json!({"hours": hours, "discount_bps": discount_bps}))
            .collect::<Vec<_>>(),
    })
}

async fn market(state: &AppState, handle: &str) -> Value {
    let (status, text) = send(
        state,
        build("GET", &format!("/v1/sellers/{handle}/market"), None, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    serde_json::from_str(&text).expect("a JSON market")
}

/// US1.1 (FR-023, FR-025): a seller lists $29/h, one-hour blocks and 10/20/40-hour offers at 0 %;
/// the market read — and MCP's `get_current_auction`, which is the same handler — states "$29/h",
/// the offers with their totals ($290, $580, $1,160) and the next start.
#[tokio::test]
async fn us1_1_a_provider_lists_at_twenty_nine_an_hour_and_the_market_says_so() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "fp-list").await;
    let (status, text) = put_listing(
        &state,
        &handle,
        &token,
        &fixed(60, 2_900, &[(10, 0), (20, 0), (40, 0)]),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");

    let market = market(&state, &handle).await;
    assert_eq!(market["mode"], "fixed_price", "{market}");
    assert_eq!(market["list_price_minor"], 2_900);
    let totals: Vec<i64> = market["offers"]
        .as_array()
        .expect("offers")
        .iter()
        .map(|offer| offer["price_minor"].as_i64().expect("a price"))
        .collect();
    assert_eq!(totals, vec![2_900, 29_000, 58_000, 116_000]);
    assert!(
        market["slot"]["start"].is_string(),
        "the next start: {market}"
    );

    let rpc = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "get_current_auction", "arguments": {"seller": handle}},
    });
    let (status, text) = send(&state, build("POST", "/mcp", None, Some(&rpc))).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let answer: Value = serde_json::from_str(&text).expect("JSON-RPC");
    let structured = &answer["result"]["structuredContent"]["data"];
    assert_eq!(structured["mode"], "fixed_price", "{answer}");
    assert_eq!(
        structured["offers"].as_array().map(Vec::len),
        Some(4),
        "{answer}"
    );
}

/// A4 (US1.2, FR-008, D55): $19/h with a 15-minute block makes a $4.75 offer, under the $5 minimum
/// sale — refused with D55's sentence. The control: the same block at $20/h is $5.00, accepted.
#[tokio::test]
async fn a4_an_offer_under_five_dollars_is_refused_and_one_at_five_is_not() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "fp-min").await;
    let (status, text) = put_listing(&state, &handle, &token, &fixed(15, 1_900, &[])).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    assert!(text.contains("$5.00 minimum sale"), "{text}");
    let (status, text) = put_listing(&state, &handle, &token, &fixed(15, 2_000, &[])).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "the control: {text}");
    // A discount that drags an hour block under the minimum is refused the same way.
    let (status, text) = put_listing(&state, &handle, &token, &fixed(60, 600, &[(1, 9_000)])).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
}

/// A5 (US1.3, FR-003): a switch to fixed price while a round is open is refused with the round's
/// lock sentence; once the round has closed, the same switch is accepted. Switching back to
/// auction carries the floor the next round opens at, from the same write.
#[tokio::test]
async fn a5_a_mode_switch_waits_for_the_open_round_to_close() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.clone().expect("a pool");
    let (handle, token) = seller(&state, "fp-round").await;
    let (status, text) = put_listing(
        &state,
        &handle,
        &token,
        &json!({"block_minutes": 60, "floor_minor": 2_900, "currency": "USD"}),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    // A buy-now sells this hour and opens the round for the next one.
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let placed = service::place_bid(
        &mut tx,
        &handle,
        &BidRequest {
            bidder: unique("bidder"),
            amount: Money::from_minor(2_900, Currency::Usd),
            idempotency_key: unique("k"),
            rail_hold: None,
            buyer_fee: None,
        },
        OffsetDateTime::now_utc(),
        &AuctionPolicy::defaults(),
    )
    .await
    .expect("buy-now");
    apply(
        &mut tx,
        MANIFEST.id,
        MANIFEST.capabilities,
        &MoneyScope::launch_defaults(),
        &placed.effects,
    )
    .await
    .expect("apply");
    tx.commit().await.expect("commit");

    let switch = fixed(60, 2_900, &[(10, 0)]);
    let (status, text) = put_listing(&state, &handle, &token, &switch).await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert!(text.contains("a round is open on your next slot"), "{text}");

    // The round closes with no bids — moved to its close, then closed by the job's own function.
    sqlx::query(
        "UPDATE p_auction.round SET scheduled_close = now() - interval '1 minute',
                hard_cap = now() - interval '1 minute'
          WHERE seller = $1 AND status = 'open'",
    )
    .bind(&handle)
    .execute(&mut *conn)
    .await
    .expect("move the close");
    let mut tx = conn.begin().await.expect("begin");
    service::close_due(&mut tx, &handle, None)
        .await
        .expect("close");
    tx.commit().await.expect("commit");

    let (status, text) = put_listing(&state, &handle, &token, &switch).await;
    assert_eq!(
        status,
        StatusCode::NO_CONTENT,
        "the control, after the round: {text}"
    );
    assert_eq!(market(&state, &handle).await["mode"], "fixed_price");

    // Fixed → auction: the floor comes from the same write, never from the list price.
    let back = json!({
        "block_minutes": 60, "floor_minor": 4_100, "currency": "USD", "mode": "auction",
    });
    let (status, text) = put_listing(&state, &handle, &token, &back).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let listed = store::read_listing(&mut conn, &handle)
        .await
        .expect("read")
        .expect("listed");
    assert_eq!(listed.floor.minor(), 4_100);
    assert!(!listed.is_fixed_price());
    assert_eq!(listed.pricing.list_price, None);
    assert!(listed.pricing.offers.is_empty());
    // And an auction sells none of a fixed price's hour blocks.
    let mixed = json!({
        "block_minutes": 60, "floor_minor": 4_100, "currency": "USD", "mode": "auction",
        "offers": [{"hours": 10, "discount_bps": 0}],
    });
    let (status, text) = put_listing(&state, &handle, &token, &mixed).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
}

/// A7 (US4.2, FR-020): a team's `per_member` billing is refused without pool settlement — with
/// US4.2's sentence, even though every member has a rate, because the refusal is about the
/// settlement and the rates, never about anybody's kind. The control: `team_rate` is accepted on
/// the same team, and the market read carries the badge and its block-settlement sentence.
#[tokio::test]
async fn a7_per_member_billing_is_refused_and_team_rate_is_not() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.clone().expect("a pool");
    let (handle, token) = seller(&state, "fp-team").await;
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    ever_now_plugin_profiles::store::upsert_profile(
        &mut tx,
        &handle,
        &ever_now_plugin_profiles::store::NewProfile::new("team", Some("JS Ninjas"), None),
    )
    .await
    .expect("a team card");
    let member = |name: &str, minor: i64| NewMember {
        handle: None,
        display_name: name.to_owned(),
        role: None,
        kind: "human".to_owned(),
        operated: None,
        is_lead: false,
        published: true,
        rate: Some(MemberRate {
            minor,
            currency: "USD".to_owned(),
        }),
    };
    members::replace_members(
        &mut tx,
        &handle,
        members::TEAM,
        &[
            member("Ana", 2_900),
            member("Ben", 3_900),
            member("Cy", 1_900),
        ],
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("members with rates");
    tx.commit().await.expect("commit");

    let mut per_member = fixed(60, 8_700, &[(20, 0)]);
    per_member["billing_mode"] = json!("per_member");
    let (status, text) = put_listing(&state, &handle, &token, &per_member).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    assert!(
        text.contains(
            "Billed per member charges each member's own minutes, which needs usage reports — \
             not available yet"
        ),
        "{text}"
    );

    let mut team_rate = fixed(60, 8_500, &[(20, 0)]);
    team_rate["billing_mode"] = json!("team_rate");
    let (status, text) = put_listing(&state, &handle, &token, &team_rate).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "the control: {text}");
    let market = market(&state, &handle).await;
    assert_eq!(market["billing"]["badge"], "Billed as a team", "{market}");
    assert_eq!(
        market["billing"]["sentence"],
        "One team rate per hour of the team's time you book."
    );
    // US4.1: a 20-hour block is 20 × $85.
    assert_eq!(market["offers"][1]["price_minor"], 170_000);

    // The member rates stand as written.
    let stored = members::published_members(&mut conn, &handle)
        .await
        .expect("members");
    assert_eq!(
        stored
            .iter()
            .map(|member| member.rate.as_ref().map(|rate| rate.minor))
            .collect::<Vec<_>>(),
        vec![Some(2_900), Some(3_900), Some(1_900)]
    );
}

/// FR-019: a member's rate needs its currency, and it is in the listing's currency. The control:
/// a complete rate in the listing's currency is saved.
#[tokio::test]
async fn a_member_rate_is_an_amount_in_the_listings_currency() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "fp-rates").await;
    let (status, text) = put_listing(&state, &handle, &token, &fixed(60, 2_900, &[])).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let profile =
        |members: Value| json!({"display_name": "Crew", "kind": "team", "members": members});
    let half = profile(json!([{"display_name": "Ana", "kind": "human", "rate_minor": 2_900}]));
    let (status, text) = send(
        &state,
        build("PUT", "/v1/my/profile", Some(&token), Some(&half)),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    assert!(text.contains("both an amount and a currency"), "{text}");
    let euro = profile(json!([{
        "display_name": "Ana", "kind": "human", "rate_minor": 2_900, "currency": "EUR",
    }]));
    let (status, text) = send(
        &state,
        build("PUT", "/v1/my/profile", Some(&token), Some(&euro)),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    let dollars = profile(json!([{
        "display_name": "Ana", "kind": "human", "rate_minor": 2_900, "currency": "USD",
    }]));
    let (status, text) = send(
        &state,
        build("PUT", "/v1/my/profile", Some(&token), Some(&dollars)),
    )
    .await;
    assert!(status.is_success(), "the control: {status} {text}");
    assert!(
        text.contains("\"rate_minor\":2900"),
        "the owner reads it back: {text}"
    );
}

/// A1 and A10 on the direct lane (FR-012, FR-015): a signed-in buyer takes the 10-hour offer and is
/// charged $304.50; the same key and body replays the same sale; the same key with another body is
/// `409 idempotency_mismatch`. The controls: a caller with no credential is refused before the
/// body is read, and a purchase on an auction listing is the engine's refusal, not a sale.
#[tokio::test]
async fn a1_a10_the_direct_lane_charges_the_quote_and_replays_it_exactly() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "fp-direct").await;
    let (status, text) = put_listing(
        &state,
        &handle,
        &token,
        &fixed(60, 2_900, &[(10, 0), (20, 0), (40, 0)]),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let buyer = buyer(&state, "fp-buyer").await;
    let key = unique("k");
    let body = json!({"offer": "hours:10", "idempotency_key": key});
    let path = format!("/v1/sellers/{handle}/purchases");

    let (status, text) = send(&state, build("POST", &path, None, Some(&body))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{text}");

    let (status, text) = send(&state, build("POST", &path, Some(&buyer), Some(&body))).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let sold: Value = serde_json::from_str(&text).expect("JSON");
    assert_eq!(sold["outcome"], "won", "{sold}");
    assert_eq!(sold["price_minor"], 29_000);
    assert_eq!(sold["buyer_fee_minor"], 1_450);
    assert_eq!(sold["charged_minor"], 30_450);
    assert!(sold["starts_at"].is_string());

    let (status, text) = send(&state, build("POST", &path, Some(&buyer), Some(&body))).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let replayed: Value = serde_json::from_str(&text).expect("JSON");
    assert_eq!(replayed, sold, "the same sale, verbatim");

    let other = json!({"offer": "hours:20", "idempotency_key": key});
    let (status, text) = send(&state, build("POST", &path, Some(&buyer), Some(&other))).await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert!(text.contains("idempotency_mismatch"), "{text}");

    let slots: i64 = sqlx::query_scalar("SELECT count(*) FROM p_auction.slot WHERE seller = $1")
        .bind(&handle)
        .fetch_one(state.pool.as_ref().expect("a pool"))
        .await
        .expect("count");
    assert_eq!(slots, 1);

    // An auction listing has no offers to take.
    let (auction, auction_token) = seller(&state, "fp-auction").await;
    let (status, text) = put_listing(
        &state,
        &auction,
        &auction_token,
        &json!({"block_minutes": 60, "floor_minor": 2_900, "currency": "USD"}),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let (status, text) = send(
        &state,
        build(
            "POST",
            &format!("/v1/sellers/{auction}/purchases"),
            Some(&buyer),
            Some(&json!({"offer": "block", "idempotency_key": unique("k")})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(text.contains("\"outcome\":\"rejected\""), "{text}");
    // And a malformed offer is the route's own 422.
    let (status, text) = send(
        &state,
        build(
            "POST",
            &path,
            Some(&buyer),
            Some(&json!({"offer": "hours:ten", "idempotency_key": unique("k")})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
}

/// FR-005 at the route: a bid on a fixed-price listing buys nothing. The control: the same bid on
/// an auction listing is a sale.
#[tokio::test]
async fn a_bid_on_a_fixed_price_listing_is_refused() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "fp-bid").await;
    let (status, text) = put_listing(&state, &handle, &token, &fixed(60, 2_900, &[])).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let buyer = buyer(&state, "fp-bidder").await;
    let bid = json!({"bidder": "x", "amount_minor": 9_900, "currency": "USD",
                     "idempotency_key": unique("k")});
    let (status, text) = send(
        &state,
        build(
            "POST",
            &format!("/v1/sellers/{handle}/bids"),
            Some(&buyer),
            Some(&bid),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(text.contains("\"outcome\":\"rejected\""), "{text}");
    assert!(text.contains("fixed price"), "{text}");
    let slots: i64 = sqlx::query_scalar("SELECT count(*) FROM p_auction.slot WHERE seller = $1")
        .bind(&handle)
        .fetch_one(state.pool.as_ref().expect("a pool"))
        .await
        .expect("count");
    assert_eq!(slots, 0);

    let (auction, auction_token) = seller(&state, "fp-bid-auction").await;
    let (status, text) = put_listing(
        &state,
        &auction,
        &auction_token,
        &json!({"block_minutes": 60, "floor_minor": 2_900, "currency": "USD"}),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let bid = json!({"bidder": "x", "amount_minor": 2_900, "currency": "USD",
                     "idempotency_key": unique("k")});
    let (status, text) = send(
        &state,
        build(
            "POST",
            &format!("/v1/sellers/{auction}/bids"),
            Some(&buyer),
            Some(&bid),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(text.contains("\"outcome\":\"won\""), "the control: {text}");
}

/// A listing written without `mode` keeps its stored pricing (an editor that predates spec 037
/// must not reset a fixed price); a pricing field without `mode` is refused rather than guessed.
#[tokio::test]
async fn an_older_editor_keeps_the_fixed_price_and_a_stray_field_is_refused() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "fp-keep").await;
    let (status, text) = put_listing(&state, &handle, &token, &fixed(60, 2_900, &[(10, 0)])).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let plain = json!({"block_minutes": 60, "floor_minor": 3_000, "currency": "USD"});
    let (status, text) = put_listing(&state, &handle, &token, &plain).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let market = market(&state, &handle).await;
    assert_eq!(market["mode"], "fixed_price", "{market}");
    assert_eq!(market["offers"].as_array().map(Vec::len), Some(2));
    let stray = json!({"block_minutes": 60, "floor_minor": 3_000, "currency": "USD",
                       "list_price_minor": 3_100});
    let (status, text) = put_listing(&state, &handle, &token, &stray).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
}

/// A save that names no `mode` keeps the stored fixed price, and its offers are
/// priced on the block that save writes. A $19/h listing re-saved with 15-minute blocks would sell
/// a $4.75 block, under the minimum sale (FR-008), so it is refused. The control: the same save
/// with an hour block passes.
#[tokio::test]
async fn a_save_without_mode_prices_the_stored_offers_on_the_new_block() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "fp-reblock").await;
    let (status, text) = put_listing(&state, &handle, &token, &fixed(60, 1_900, &[])).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let quarter = json!({"block_minutes": 15, "floor_minor": 2_900, "currency": "USD"});
    let (status, text) = put_listing(&state, &handle, &token, &quarter).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    let market = market(&state, &handle).await;
    assert_eq!(market["mode"], "fixed_price", "{market}");
    let hour = json!({"block_minutes": 60, "floor_minor": 2_900, "currency": "USD"});
    let (status, text) = put_listing(&state, &handle, &token, &hour).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
}

/// A direct purchase bounded by `max_total_minor` below what it would cost is
/// refused `409 price_changed`, and nothing is sold. The control: the exact total buys.
#[tokio::test]
async fn a_purchase_over_its_max_total_is_refused_and_nothing_is_sold() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "fp-bound").await;
    let (status, text) = put_listing(&state, &handle, &token, &fixed(60, 2_900, &[(10, 0)])).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let buyer = buyer(&state, "fp-bound-buyer").await;
    let path = format!("/v1/sellers/{handle}/purchases");
    let low =
        json!({"offer": "hours:10", "idempotency_key": unique("k"), "max_total_minor": 30_449});
    let (status, text) = send(&state, build("POST", &path, Some(&buyer), Some(&low))).await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert!(text.contains("price_changed"), "{text}");
    let slots: i64 = sqlx::query_scalar("SELECT count(*) FROM p_auction.slot WHERE seller = $1")
        .bind(&handle)
        .fetch_one(state.pool.as_ref().expect("a pool"))
        .await
        .expect("count");
    assert_eq!(slots, 0, "nothing was sold");
    let exact =
        json!({"offer": "hours:10", "idempotency_key": unique("k"), "max_total_minor": 30_450});
    let (status, text) = send(&state, build("POST", &path, Some(&buyer), Some(&exact))).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let sold: Value = serde_json::from_str(&text).expect("JSON");
    assert_eq!(sold["total_minor"], 30_450, "{sold}");
}

/// FR-021: the billing badge rides a team's board row in the seller page's own words, and a team
/// whose listing names no billing mode carries none (the control, on the same board).
#[tokio::test]
async fn fr021_a_team_billed_as_a_team_carries_the_badge_on_its_board_row() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.clone().expect("a pool");
    let tag = unique("fp-badge-tag");
    // A locale nobody else's fixture uses scopes the GLOBAL board to these two rows (D98).
    let locale = unique("fp-badge-locale");
    let (billed, billed_token) = seller(&state, "fp-billed").await;
    let (plain, plain_token) = seller(&state, "fp-plain").await;
    for handle in [&billed, &plain] {
        let mut conn = pool.acquire().await.expect("connection");
        let mut tx = conn.begin().await.expect("begin");
        ever_now_plugin_profiles::store::upsert_profile(
            &mut tx,
            handle,
            &ever_now_plugin_profiles::store::NewProfile::new("team", Some("A team"), None),
        )
        .await
        .expect("a team card");
        tx.commit().await.expect("commit");
    }
    let mut team_rate = fixed(60, 8_500, &[(20, 0)]);
    team_rate["billing_mode"] = json!("team_rate");
    let (status, text) = put_listing(&state, &billed, &billed_token, &team_rate).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let (status, text) =
        put_listing(&state, &plain, &plain_token, &fixed(60, 8_500, &[(20, 0)])).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");

    // One claim with no locale (the tag board reads those) and one in `locale` (the global board).
    for (handle, claim_locale) in [
        (&billed, ""),
        (&plain, ""),
        (&billed, locale.as_str()),
        (&plain, locale.as_str()),
    ] {
        let mut conn = pool.acquire().await.expect("connection");
        let mut tx = conn.begin().await.expect("begin");
        let claimed = ever_now_plugin_ranks::place_claim(
            &mut tx,
            &ever_now_plugin_ranks::ClaimRequest {
                seller: handle.clone(),
                payer: handle.clone(),
                tag: tag.clone(),
                locale: claim_locale.to_owned(),
                market: "team".to_owned(),
                amount: Money::from_minor(900, Currency::Usd),
                idempotency_key: unique("claim"),
                rail_ref: None,
            },
            OffsetDateTime::now_utc(),
            &ever_now_plugin_ranks::RankPolicy::defaults(),
        )
        .await
        .expect("place_claim");
        assert_eq!(
            claimed.response["outcome"], "claimed",
            "{}",
            claimed.response
        );
        apply(
            &mut tx,
            ever_now_plugin_ranks::MANIFEST.id,
            ever_now_plugin_ranks::MANIFEST.capabilities,
            &MoneyScope::launch_defaults(),
            &claimed.effects,
        )
        .await
        .expect("apply");
        tx.commit().await.expect("commit");
    }

    let (status, text) = send(
        &state,
        build(
            "GET",
            &format!("/v1/tags/{tag}/board?market=team"),
            None,
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let board: Value = serde_json::from_str(&text).expect("JSON");
    let row = |handle: &str| {
        board["entries"]
            .as_array()
            .expect("entries")
            .iter()
            .find(|row| row["handle"] == handle)
            .unwrap_or_else(|| panic!("{handle} is on the board: {board}"))
            .clone()
    };
    let badge = row(&billed)["billing"].clone();
    assert_eq!(badge["mode"], "team_rate", "{badge}");
    assert_eq!(badge["badge"], "Billed as a team");
    // Identical to what the seller page says (D62, D73).
    assert_eq!(badge, market(&state, &billed).await["billing"]);
    assert_eq!(row(&plain)["billing"], Value::Null, "the control");

    // The global board's rows carry the same badge (`attach_pro`), from the same projection.
    let (status, text) = send(
        &state,
        build(
            "GET",
            &format!("/v1/boards/today?market=team&locale={locale}"),
            None,
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let today: Value = serde_json::from_str(&text).expect("JSON");
    let global = |handle: &str| {
        today["entries"]
            .as_array()
            .expect("entries")
            .iter()
            .find(|row| row["seller"] == handle)
            .unwrap_or_else(|| panic!("{handle} is on today's board: {today}"))
            .clone()
    };
    assert_eq!(global(&billed)["billing"], badge);
    assert_eq!(global(&plain)["billing"], Value::Null, "the control");
}

// ── the standard price beside a minimum bid (spec 049, D129) ────────────────────────────────────

/// An auction body: bids from `floor_minor` for one block, beside an hourly `standard_minor`.
fn with_standard(block_minutes: i64, floor_minor: i64, standard_minor: i64) -> Value {
    json!({
        "block_minutes": block_minutes,
        "floor_minor": floor_minor,
        "currency": "USD",
        "mode": "auction",
        "list_price_minor": standard_minor,
    })
}

async fn bid(state: &AppState, seller: &str, buyer: &str, amount_minor: i64) -> Value {
    let body = json!({
        "bidder": "x", "amount_minor": amount_minor, "currency": "USD",
        "idempotency_key": unique("k"),
    });
    let path = format!("/v1/sellers/{seller}/bids");
    let (status, text) = send(state, build("POST", &path, Some(buyer), Some(&body))).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    serde_json::from_str(&text).expect("a JSON answer")
}

async fn slots_sold(state: &AppState, seller: &str) -> Vec<i64> {
    sqlx::query_scalar(
        "SELECT amount_minor FROM p_auction.slot WHERE seller = $1 ORDER BY start_at",
    )
    .bind(seller)
    .fetch_all(state.pool.as_ref().expect("a pool"))
    .await
    .expect("the sold slots")
}

/// FR-001 to FR-003: bids start at $15 while the market and the profile card both still state the
/// $49 an hour. The control: an auction that states no standard price sends none.
#[tokio::test]
async fn an_auction_states_its_standard_price_beside_the_minimum_bid() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "sp-list").await;
    let profile = json!({"display_name": "Mara L.", "kind": "human"});
    let (status, text) = send(
        &state,
        build("PUT", "/v1/my/profile", Some(&token), Some(&profile)),
    )
    .await;
    assert!(status.is_success(), "{status} {text}");
    let (status, text) =
        put_listing(&state, &handle, &token, &with_standard(60, 1_500, 4_900)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");

    let idle = market(&state, &handle).await;
    assert_eq!(idle["mode"], "buy_now", "{idle}");
    assert_eq!(idle["floor_minor"], 1_500);
    assert_eq!(idle["list_price_minor"], 4_900);
    assert_eq!(idle["standard_price_minor"], 4_900);
    let (status, text) = send(
        &state,
        build("GET", &format!("/v1/profiles/{handle}"), None, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let card: Value = serde_json::from_str(&text).expect("a card");
    assert_eq!(card["offer"]["mode"], "auction", "{card}");
    assert_eq!(card["offer"]["floor_minor"], 1_500);
    assert_eq!(card["offer"]["list_price_minor"], 4_900);
    assert_eq!(card["offer"]["standard_price_minor"], 4_900);

    // Half an hour is compared with half an hour: the hourly rate, priced on the block.
    let (status, text) =
        put_listing(&state, &handle, &token, &with_standard(30, 1_500, 4_900)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let half = market(&state, &handle).await;
    assert_eq!(half["list_price_minor"], 4_900, "{half}");
    assert_eq!(half["standard_price_minor"], 2_450);

    let (plain, plain_token) = seller(&state, "sp-plain").await;
    let body = json!({"block_minutes": 60, "floor_minor": 1_500, "currency": "USD"});
    let (status, text) = put_listing(&state, &plain, &plain_token, &body).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let without = market(&state, &plain).await;
    assert!(without.get("standard_price_minor").is_none(), "{without}");
    assert!(without.get("list_price_minor").is_none(), "{without}");
    // The cards of an auction without one and of a fixed price state no standard price either. Each
    // says how its time is sold, and only the fixed price has an hourly price to say (spec 042).
    let (fixed, fixed_token) = seller(&state, "sp-fixed").await;
    let body = json!({
        "block_minutes": 60, "floor_minor": 4_900, "currency": "USD",
        "mode": "fixed_price", "list_price_minor": 4_900,
    });
    let (status, text) = put_listing(&state, &fixed, &fixed_token, &body).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let others = [
        (&plain, &plain_token, "auction", Value::Null),
        (&fixed, &fixed_token, "fixed_price", json!(4_900)),
    ];
    for (other, token, mode, hourly) in others {
        let (status, text) = send(
            &state,
            build("PUT", "/v1/my/profile", Some(token), Some(&profile)),
        )
        .await;
        assert!(status.is_success(), "{status} {text}");
        let (status, text) = send(
            &state,
            build("GET", &format!("/v1/profiles/{other}"), None, None),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{text}");
        let card: Value = serde_json::from_str(&text).expect("a card");
        assert!(card["offer"]["floor_minor"].is_i64(), "{card}");
        assert!(
            card["offer"].get("standard_price_minor").is_none(),
            "{card}"
        );
        assert_eq!(card["offer"]["mode"], mode, "{card}");
        assert_eq!(card["offer"]["list_price_minor"], hourly, "{card}");
    }
}

/// The promise to a buyer, both ways of hiring side by side. A seller with a minimum bid is hired
/// by bids: under the minimum buys nothing, the minimum wins a free hour, the next hour goes to the
/// highest bid, and nobody is charged the standard price. A seller with none is hired at theirs.
#[tokio::test]
async fn a_seller_with_a_minimum_bid_is_hired_by_bids_and_one_without_at_the_standard_price() {
    let Some(state) = app_state().await else {
        return;
    };
    let first = buyer(&state, "sp-first").await;
    let second = buyer(&state, "sp-second").await;

    let (promo, token) = seller(&state, "sp-promo").await;
    let (status, text) =
        put_listing(&state, &promo, &token, &with_standard(60, 1_500, 4_900)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let under = bid(&state, &promo, &first, 1_499).await;
    assert_eq!(under["outcome"], "rejected", "{under}");
    assert_eq!(slots_sold(&state, &promo).await, Vec::<i64>::new());
    let won = bid(&state, &promo, &first, 1_500).await;
    assert_eq!(won["outcome"], "won", "{won}");
    assert_eq!(won["amount_minor"], 1_500);
    assert_eq!(slots_sold(&state, &promo).await, vec![1_500]);

    // The next hour is a round. The standard price is still stated, and never charged.
    let round = market(&state, &promo).await;
    assert_eq!(round["mode"], "auction", "{round}");
    assert_eq!(round["minimum_next_bid_minor"], 1_500);
    assert_eq!(round["standard_price_minor"], 4_900);
    let leading = bid(&state, &promo, &second, 1_500).await;
    assert_eq!(leading["outcome"], "leading", "{leading}");
    let raised = market(&state, &promo).await;
    let next = raised["minimum_next_bid_minor"]
        .as_i64()
        .expect("a next bid");
    assert_eq!(next, 2_000, "$5 over the leader");
    let low = bid(&state, &promo, &first, next - 1).await;
    assert_eq!(low["outcome"], "rejected", "{low}");
    let over = bid(&state, &promo, &first, next).await;
    assert_eq!(over["outcome"], "leading", "{over}");
    let path = format!("/v1/sellers/{promo}/purchases");
    let at_standard = json!({"offer": "block", "idempotency_key": unique("k")});
    let (status, text) = send(
        &state,
        build("POST", &path, Some(&second), Some(&at_standard)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(text.contains("\"outcome\":\"rejected\""), "{text}");

    let pool = state.pool.clone().expect("a pool");
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "UPDATE p_auction.round SET scheduled_close = now() - interval '1 minute',
                hard_cap = now() - interval '1 minute'
          WHERE seller = $1 AND status = 'open'",
    )
    .bind(&promo)
    .execute(&mut *conn)
    .await
    .expect("move the close");
    let mut tx = conn.begin().await.expect("begin");
    service::close_due(&mut tx, &promo, None)
        .await
        .expect("close");
    tx.commit().await.expect("commit");
    assert_eq!(slots_sold(&state, &promo).await, vec![1_500, next]);

    // No minimum bid: the listed hour and its blocks, at the standard price.
    let (standard, token) = seller(&state, "sp-standard").await;
    let (status, text) = put_listing(
        &state,
        &standard,
        &token,
        &fixed(60, 4_900, &[(10, 0), (20, 0), (40, 0)]),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let path = format!("/v1/sellers/{standard}/purchases");
    for (offer, price) in [("block", 4_900), ("hours:10", 49_000)] {
        let body = json!({"offer": offer, "idempotency_key": unique("k")});
        let (status, text) = send(&state, build("POST", &path, Some(&first), Some(&body))).await;
        assert_eq!(status, StatusCode::OK, "{text}");
        let sold: Value = serde_json::from_str(&text).expect("JSON");
        assert_eq!(sold["outcome"], "won", "{sold}");
        assert_eq!(sold["price_minor"], price);
    }
    assert_eq!(slots_sold(&state, &standard).await, vec![4_900, 49_000]);
}

/// A save that names no `mode` keeps the standard price, a currency the save would relabel it in is
/// refused, and a minimum bid under the $5 minimum sale is refused as every floor is. The control
/// for each is the save beside it that passes.
#[tokio::test]
async fn a_standard_price_survives_a_save_that_does_not_name_it() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "sp-keep").await;
    let (status, text) = put_listing(&state, &handle, &token, &with_standard(60, 100, 4_900)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    assert!(text.contains("5.00 USD minimum sale"), "{text}");
    let (status, text) =
        put_listing(&state, &handle, &token, &with_standard(60, 1_500, 4_900)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");

    let plain = json!({"block_minutes": 60, "floor_minor": 2_000, "currency": "USD"});
    let (status, text) = put_listing(&state, &handle, &token, &plain).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let kept = market(&state, &handle).await;
    assert_eq!(kept["floor_minor"], 2_000, "{kept}");
    assert_eq!(kept["list_price_minor"], 4_900);

    // A price no page could state for the block is refused, named in the save or already stored.
    let (status, text) = put_listing(
        &state,
        &handle,
        &token,
        &with_standard(120, 2_000, i64::MAX),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    let (status, text) =
        put_listing(&state, &handle, &token, &with_standard(60, 2_000, i64::MAX)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let longer = json!({"block_minutes": 120, "floor_minor": 2_000, "currency": "USD"});
    let (status, text) = put_listing(&state, &handle, &token, &longer).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    assert_eq!(market(&state, &handle).await["floor_minor"], 2_000);

    // Naming the mode without a price takes the standard price away.
    let dropped = json!({
        "block_minutes": 60, "floor_minor": 2_000, "currency": "USD", "mode": "auction",
    });
    let (status, text) = put_listing(&state, &handle, &token, &dropped).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let without = market(&state, &handle).await;
    assert!(without.get("list_price_minor").is_none(), "{without}");
}

// SPDX-License-Identifier: Apache-2.0
//! Spec 042: what a site that lists a seller reads off `GET /v1/profiles/{handle}`: how the time is
//! sold, its block prices, the next start and whether anything is for sale. Each of them is the
//! market read's own answer, and none of them moves while nothing happened.

#![allow(
    clippy::expect_used,
    clippy::print_stderr,
    clippy::unwrap_used,
    reason = "assertions are the point in tests"
)]

use std::sync::atomic::{AtomicU64, Ordering};

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use ever_now_api::{AppState, plugins, router};
use ever_now_core::{Currency, Money};
use ever_now_db::{PgPool, apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_auction::fixed::{BillingMode, HourOffer, ListingMode, Pricing};
use ever_now_plugin_auction::operator::{self, PushedWindow, StartRule};
use ever_now_plugin_auction::store;
use ever_now_plugin_profiles::store::{NewProfile, upsert_profile};
use ever_now_realtime::Hub;
use serde_json::{Value, json};
use sqlx::Acquire as _;
use time::{Duration, OffsetDateTime};
use tower::ServiceExt as _;

async fn app_state() -> Option<AppState> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    for set in plugins::migration_sets() {
        apply_migrations(&pool, &set).await.expect("migrations");
    }
    Some(AppState::new(Hub::new()).with_pool(pool))
}

fn unique(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_nanos())
        .unwrap_or_default();
    format!("{label}{nanos}x{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

const fn usd(minor: i64) -> Money {
    Money::from_minor(minor, Currency::Usd)
}

/// A card of `kind` with a listing: an hour a block, `lead` before a start.
async fn listed(pool: &PgPool, label: &str, kind: &str, lead: Duration) -> String {
    let handle = unique(label);
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    upsert_profile(
        &mut tx,
        &handle,
        &NewProfile::new(kind, Some("Wren H."), None),
    )
    .await
    .expect("a card");
    store::upsert_listing(
        &mut tx,
        &handle,
        Duration::hours(1),
        usd(2_900),
        lead,
        false,
    )
    .await
    .expect("a listing");
    tx.commit().await.expect("commit");
    handle
}

/// Sells `handle` at $29 an hour, with a ten-hour block at 10 % off and a forty-hour one at 15 %.
async fn at_a_fixed_price(pool: &PgPool, handle: &str, billing_mode: Option<BillingMode>) {
    let offer = |hours, discount_bps| HourOffer {
        hours,
        discount_bps,
    };
    let pricing = Pricing {
        mode: ListingMode::FixedPrice,
        list_price: Some(usd(2_900)),
        offers: vec![offer(10, 1_000), offer(40, 1_500)],
        billing_mode,
    };
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    store::set_pricing(&mut tx, handle, &pricing)
        .await
        .expect("a fixed price");
    tx.commit().await.expect("commit");
}

async fn in_operator_windows(pool: &PgPool, handle: &str, starts: &[OffsetDateTime]) {
    let windows: Vec<PushedWindow> = starts
        .iter()
        .map(|start| PushedWindow {
            start_at: *start,
            end_at: *start + Duration::hours(1),
            capacity: 1,
        })
        .collect();
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    store::set_start_rule(&mut tx, handle, StartRule::OperatorSlots)
        .await
        .expect("the rule");
    operator::replace(
        &mut tx,
        handle,
        &windows,
        "console",
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("the windows");
    tx.commit().await.expect("commit");
}

async fn busy_until(pool: &PgPool, handle: &str, until: OffsetDateTime) {
    sqlx::query("UPDATE p_auction.listing SET queue_until = $2 WHERE seller = $1")
        .bind(handle)
        .bind(until)
        .execute(pool)
        .await
        .expect("a queue");
}

/// One read, with the validator the answer carries.
async fn read(state: &AppState, path: &str, etag: Option<&str>) -> (StatusCode, String, Value) {
    let mut request = Request::builder().uri(path);
    if let Some(etag) = etag {
        request = request.header(header::IF_NONE_MATCH, etag);
    }
    let response = router(state.clone())
        .oneshot(request.body(Body::empty()).expect("a request"))
        .await
        .expect("the router cannot fail");
    let status = response.status();
    let etag = response
        .headers()
        .get(header::ETAG)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let bytes = axum::body::to_bytes(response.into_body(), 512 * 1024)
        .await
        .expect("a response body");
    (
        status,
        etag,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn card(state: &AppState, handle: &str) -> Value {
    let (status, _, card) = read(state, &format!("/v1/profiles/{handle}"), None).await;
    assert_eq!(status, StatusCode::OK, "{card}");
    card
}

async fn market(state: &AppState, handle: &str) -> Value {
    let (status, _, market) = read(state, &format!("/v1/sellers/{handle}/market"), None).await;
    assert_eq!(status, StatusCode::OK, "{market}");
    market
}

fn instant(value: &Value) -> OffsetDateTime {
    let text = value.as_str().expect("an instant");
    OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339)
        .expect("an RFC 3339 instant")
}

/// A1: a fixed price states its hour, its blocks and how a team is billed, each as the market read
/// does. The control: an auction states that it is one, and no blocks.
#[tokio::test]
async fn a_fixed_price_states_its_blocks_and_an_auction_states_none() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.clone().expect("a pool");
    let team = listed(&pool, "facts-team", "team", Duration::ZERO).await;
    at_a_fixed_price(&pool, &team, Some(BillingMode::TeamRate)).await;
    let offer = card(&state, &team).await["offer"].clone();
    let market = market(&state, &team).await;
    assert_eq!(offer["mode"], "fixed_price", "{offer}");
    assert_eq!(offer["list_price_minor"], market["list_price_minor"]);
    assert_eq!(offer["settlement"], market["settlement"]);
    assert_eq!(
        offer["blocks"],
        json!([
            {"hours": 10, "discount_bps": 1_000, "price_minor": 26_100},
            {"hours": 40, "discount_bps": 1_500, "price_minor": 98_600},
        ]),
        "{offer}"
    );
    let sold: Vec<&Value> = market["offers"]
        .as_array()
        .expect("offers")
        .iter()
        .filter(|sold| !sold["hours"].is_null())
        .map(|sold| &sold["price_minor"])
        .collect();
    assert_eq!(sold, [&json!(26_100), &json!(98_600)], "{market}");
    assert_eq!(offer["billing_mode"], "team_rate");
    assert_eq!(offer["billing_sentence"], market["billing"]["sentence"]);
    // A5: what a card says about a listing is this list. Nothing of the seller's account, workspace
    // or pool balances is in it, and a new field is added here on purpose.
    let mut keys: Vec<&str> = offer
        .as_object()
        .expect("an offer")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "billing_mode",
            "billing_sentence",
            "block_nanos",
            "blocks",
            "currency",
            "escrow",
            "floor_minor",
            "lead_offset_nanos",
            "list_price_minor",
            "mode",
            "paused",
            "settlement",
            "trial",
        ]
    );

    // Hours that are paid for as they are used are announced as that, and a team is billed by them.
    let mut conn = pool.acquire().await.expect("a connection");
    let pooled = ever_now_plugin_auction::pool::Settlement::Pool { validity_days: 90 };
    ever_now_plugin_auction::store::set_settlement(&mut conn, &team, pooled)
        .await
        .expect("a settlement");
    let offer = card(&state, &team).await["offer"].clone();
    let market = self::market(&state, &team).await;
    assert_eq!(offer["settlement"], "pool", "{offer}");
    assert_eq!(offer["billing_sentence"], market["billing"]["sentence"]);

    let person = listed(&pool, "facts-person", "human", Duration::ZERO).await;
    let offer = card(&state, &person).await["offer"].clone();
    assert_eq!(offer["mode"], "auction", "{offer}");
    assert!(offer.get("blocks").is_none(), "{offer}");
}

/// A1: a trial is stated as the market states it, and as `null` by a seller who offers none.
#[tokio::test]
async fn a_trial_is_stated_with_its_hours_and_its_fee() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.clone().expect("a pool");
    let agent = listed(&pool, "facts-trial", "agent", Duration::ZERO).await;
    let offer = card(&state, &agent).await["offer"].clone();
    assert_eq!(offer.get("trial"), Some(&Value::Null), "{offer}");

    let mut conn = pool.acquire().await.expect("a connection");
    store::set_trial(&mut conn, &agent, Some(4))
        .await
        .expect("a trial");
    let offer = card(&state, &agent).await["offer"].clone();
    assert_eq!(
        offer["trial"],
        json!({"offered": true, "hours": 4, "fee_minor": 900, "currency": "USD"}),
        "{offer}"
    );
    assert_eq!(offer["trial"], market(&state, &agent).await["trial"]);
}

/// A4 and A7: a free seller's start is a wait, so the card does not change while nothing happens; a
/// busy seller's is the instant the market commits to.
#[tokio::test]
async fn a_free_start_is_a_wait_and_a_queued_one_is_an_instant() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.clone().expect("a pool");
    for fixed_price in [false, true] {
        let handle = listed(&pool, "facts-start", "agent", Duration::minutes(30)).await;
        if fixed_price {
            at_a_fixed_price(&pool, &handle, None).await;
        }
        let path = format!("/v1/profiles/{handle}");
        let (status, etag, free) = read(&state, &path, None).await;
        assert_eq!(status, StatusCode::OK, "{free}");
        assert_eq!(
            free["start"],
            json!({"basis": "queue", "at": null, "within_nanos": "1800000000000"}),
            "{free}"
        );
        assert_eq!(free["availability"], "available");
        tokio::time::sleep(std::time::Duration::from_millis(1_100)).await;
        let (status, _, _) = read(&state, &path, Some(&etag)).await;
        assert_eq!(status, StatusCode::NOT_MODIFIED, "nothing happened");

        busy_until(
            &pool,
            &handle,
            OffsetDateTime::now_utc() + Duration::hours(3),
        )
        .await;
        let (status, _, busy) = read(&state, &path, Some(&etag)).await;
        assert_eq!(status, StatusCode::OK, "the queue moved: {busy}");
        let committed = market(&state, &handle).await["slot"]["start"].clone();
        assert_eq!(busy["start"]["within_nanos"], Value::Null, "{busy}");
        assert_eq!(instant(&busy["start"]["at"]), instant(&committed), "{busy}");
        assert_eq!(busy["availability"], "available");

        busy_until(
            &pool,
            &handle,
            OffsetDateTime::now_utc() + Duration::days(8),
        )
        .await;
        let far = card(&state, &handle).await;
        assert!(far["start"]["at"].is_string(), "{far}");
        assert_eq!(far["availability"], "limited", "more than a week away");
    }
}

/// A seller who starts in operator windows states the first free one, and with none free says so.
#[tokio::test]
async fn an_operated_start_is_the_first_free_window() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.clone().expect("a pool");
    let handle = listed(&pool, "facts-window", "agent", Duration::ZERO).await;
    in_operator_windows(&pool, &handle, &[]).await;
    let none = card(&state, &handle).await;
    assert_eq!(
        none["start"],
        json!({"basis": "operator_slot", "at": null, "within_nanos": null}),
        "{none}"
    );
    assert_eq!(none["availability"], "limited");

    let hour = OffsetDateTime::now_utc()
        .replace_time(time::Time::MIDNIGHT)
        .saturating_add(Duration::days(2));
    in_operator_windows(&pool, &handle, &[hour, hour + Duration::hours(4)]).await;
    let first = card(&state, &handle).await;
    assert_eq!(first["start"]["basis"], "operator_slot", "{first}");
    assert_eq!(instant(&first["start"]["at"]), hour, "{first}");
    assert_eq!(first["availability"], "available");
}

/// A paused seller and one who lists nothing keep their card, and state no start.
#[tokio::test]
async fn a_paused_or_unlisted_seller_states_no_start() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.clone().expect("a pool");
    let paused = listed(&pool, "facts-paused", "human", Duration::ZERO).await;
    let mut conn = pool.acquire().await.expect("a connection");
    store::set_paused(&mut conn, &paused, true)
        .await
        .expect("a pause");
    let unlisted = unique("facts-unlisted");
    upsert_profile(
        &mut conn,
        &unlisted,
        &NewProfile::new("human", Some("Wren H."), None),
    )
    .await
    .expect("a card");
    drop(conn);
    let paused = card(&state, &paused).await;
    assert_eq!(paused["offer"]["paused"], true, "{paused}");
    let unlisted = card(&state, &unlisted).await;
    assert_eq!(unlisted["offer"], Value::Null, "{unlisted}");
    for card in [paused, unlisted] {
        assert_eq!(card["start"], Value::Null, "{card}");
        assert_eq!(card["availability"], "unavailable", "{card}");
    }
}

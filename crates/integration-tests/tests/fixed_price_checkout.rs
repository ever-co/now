// SPDX-License-Identifier: Apache-2.0
//! **A fixed-price purchase through the checkout** (spec 037 FR-009–FR-014, A1 and A3) — on the fake
//! rail, the path every purchase takes on a deployment with a payment rail.
//!
//! The quote is frozen on the checkout row when the checkout is created: list price, hours,
//! discount, price, buyer fee, total and start. The booking charges exactly that, even after the
//! seller has changed the discount (A3), while a checkout created after the edit gets the new price
//! (the control). The booked sale publishes `time.slot_won` version 2 with the four fixed-price
//! fields filled, validated strictly against the published schema, and the receipt itemises the
//! quote (FR-026).
//!
//! Requires Postgres; skips without `DATABASE_URL`, like every integration test here.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    clippy::too_many_lines,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ever_now_checkout::backend::FakeBackend;
use ever_now_checkout::prepare::{Accept, PrepareRefusal, PrepareRequest};
use ever_now_checkout::store::{Kind, Lane};
use ever_now_checkout::{CheckoutDeps, LEGAL_VERSIONS, notifications, prepare};
use ever_now_core::{Currency, Money};
use ever_now_db::{PgPool, apply as apply_migrations, connect, core_migration_set};
use ever_now_payments_api::{CheckoutRail as _, NotificationAudience, PaymentRail as _};
use ever_now_plugin_auction::engine;
use ever_now_plugin_auction::fixed::{HourOffer, ListingMode, Offer, Pricing};
use ever_now_plugin_host::MoneyScope;
use ever_now_plugin_payments_fake::{
    FAKE_SIGNATURE_HEADER, FAKE_SIGNATURE_VALID, FakeRail, FakeSettlement,
};
use ever_now_test_utils::event_schema;
use serde_json::Value;
use sqlx::Acquire as _;
use time::{Duration, OffsetDateTime};
use tower::ServiceExt as _;

fn unique(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.subsec_nanos())
        .unwrap_or_default();
    format!("{label}{nanos}x{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        eprintln!("SKIP fixed_price_checkout: DATABASE_URL is unset");
        return None;
    };
    let pool = connect(&url, 6).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    for set in ever_now_api::plugins::migration_sets() {
        apply_migrations(&pool, &set).await.expect("migrations");
    }
    Some(pool)
}

struct World {
    rail: Arc<FakeRail>,
    deps: CheckoutDeps,
    scope: MoneyScope,
}

fn world() -> World {
    // Padded: a stem minted in the first hundredth of a second is shorter than ten characters
    // (the same fix as `checkout_sale_event.rs`).
    let stem = format!("{:0>10}", unique(""));
    let name = ever_now_core::Rail::new(format!("fake-{}", &stem[stem.len() - 10..]))
        .expect("a valid rail key");
    let rail = Arc::new(FakeRail::named(name));
    let scope = MoneyScope::from_parts(None, Some(rail.rail().as_str())).expect("scope");
    World {
        deps: CheckoutDeps {
            backend: Arc::new(FakeBackend::new(Arc::clone(&rail))),
            scope: scope.clone(),
            web_url: "http://web.test".to_owned(),
        },
        rail,
        scope,
    }
}

/// $29/h, one-hour blocks, a 10-hour offer at `discount_bps`.
async fn list(pool: &PgPool, seller: &str, discount_bps: i32) {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    ever_now_plugin_auction::store::upsert_listing(
        &mut tx,
        seller,
        Duration::hours(1),
        Money::from_minor(2_900, Currency::Usd),
        Duration::ZERO,
        false,
    )
    .await
    .expect("a listing");
    ever_now_plugin_auction::store::set_pricing(
        &mut tx,
        seller,
        &Pricing {
            mode: ListingMode::FixedPrice,
            list_price: Some(Money::from_minor(2_900, Currency::Usd)),
            offers: vec![HourOffer {
                hours: 10,
                discount_bps,
            }],
            billing_mode: None,
        },
    )
    .await
    .expect("pricing");
    tx.commit().await.expect("commit");
}

fn request(seller: &str, email: &str, key: &str) -> PrepareRequest {
    PrepareRequest {
        kind: Kind::Purchase,
        seller: Some(seller.to_owned()),
        tag: None,
        market: None,
        locale: String::new(),
        handle: None,
        amount: None,
        email: Some(email.to_owned()),
        session: None,
        idempotency_key: key.to_owned(),
        accept: Accept {
            tos: LEGAL_VERSIONS.tos.to_owned(),
            privacy: LEGAL_VERSIONS.privacy.to_owned(),
        },
        client_ip: None,
        engagement_ref: None,
        return_to: None,
    }
}

async fn deliver(world: &World, pool: &PgPool, kind: &str, payment: &str) -> Value {
    let body = serde_json::json!({ "id": unique("evt"), "type": kind, "object": payment })
        .to_string()
        .into_bytes();
    let headers = vec![(
        FAKE_SIGNATURE_HEADER.to_owned(),
        FAKE_SIGNATURE_VALID.to_owned(),
    )];
    let answer = notifications::receive(
        pool,
        &world.deps,
        notifications::Delivery {
            entity: &world.scope.platform_entity,
            audience: NotificationAudience::Platform,
            headers: &headers,
            body: &body,
        },
        OffsetDateTime::now_utc(),
    )
    .await;
    assert_eq!(answer.status, 200, "{:?}", answer.body);
    answer.body
}

async fn ledger_balance(pool: &PgPool, account: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT COALESCE(SUM(p.amount_minor), 0)::bigint
         FROM ledger_posting p JOIN ledger_account a ON a.id = p.account_id
         WHERE a.key = $1",
    )
    .bind(account)
    .fetch_one(pool)
    .await
    .expect("balance")
}

/// A1 and A3 through the checkout. The quote — $290.00 + $14.50 = $304.50, ten hours, 0 % — is
/// frozen when the checkout is created; the seller then gives 10 % off; the booked sale is charged
/// the quote and the seller fee is fixed at settlement ($29.00, D115). The control: a checkout
/// created after the edit is quoted and charged $261.00 + $13.05 = $274.05. A replay of the first
/// checkout's key answers its frozen quote, and the same key with a different offer is refused.
#[tokio::test]
async fn a1_a3_the_checkout_charges_the_quote_it_froze_and_the_next_one_the_new_price() {
    let Some(pool) = pool().await else { return };
    let world = world();
    let seller = unique("fpco").to_lowercase();
    list(&pool, &seller, 0).await;

    let email = format!("{}@buyer.test", unique("b"));
    let key = unique("k");
    let prepared = prepare::prepare_offer(
        &pool,
        &world.deps,
        &request(&seller, &email, &key),
        Some(Offer::Hours(10)),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("quoted");
    let checkout = &prepared.checkout;
    assert_eq!(checkout.kind, Kind::Purchase);
    assert_eq!(checkout.amount.minor(), 29_000);
    assert_eq!(checkout.fee.minor(), 1_450);
    assert_eq!(checkout.charged.minor(), 30_450);
    assert_eq!(
        checkout.lane,
        Lane::Capture,
        "ten hours is a capture-lane block (D1)"
    );
    let quote = checkout.purchase_quote.clone().expect("a frozen quote");
    assert_eq!(quote["list_price_minor"], 2_900);
    assert_eq!(quote["hours"], 10);
    assert_eq!(quote["discount_bps"], 0);
    assert_eq!(quote["total_minor"], 30_450);
    assert!(
        quote["starts_at"].is_string(),
        "the start before payment (D36)"
    );
    assert!(
        prepared
            .disclosures
            .block_is_the_unit
            .as_deref()
            .is_some_and(|line| line.contains("the block is what you bought")),
        "D89's line on the quote (FR-014): {:?}",
        prepared.disclosures
    );

    // The seller gives 10 % off after the checkout exists.
    list(&pool, &seller, 1_000).await;

    // The same request replays the frozen quote; a different offer under the key is refused.
    let replay = prepare::prepare_offer(
        &pool,
        &world.deps,
        &request(&seller, &email, &key),
        Some(Offer::Hours(10)),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("replayed");
    assert!(replay.replayed);
    assert_eq!(replay.checkout.charged.minor(), 30_450);
    let conflict = prepare::prepare_offer(
        &pool,
        &world.deps,
        &request(&seller, &email, &key),
        Some(Offer::Block),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare");
    assert!(
        matches!(conflict, Err(PrepareRefusal::Conflict(_))),
        "{conflict:?}"
    );

    // The control: a checkout created now is quoted the new price.
    let fresh = prepare::prepare_offer(
        &pool,
        &world.deps,
        &request(
            &seller,
            &format!("{}@buyer.test", unique("c")),
            &unique("k"),
        ),
        Some(Offer::Hours(10)),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("quoted");
    assert_eq!(fresh.checkout.amount.minor(), 26_100);
    assert_eq!(fresh.checkout.fee.minor(), 1_305);
    assert_eq!(fresh.checkout.charged.minor(), 27_405);

    // The first books at its quote.
    let payment = checkout.rail_ref.clone().expect("a payment");
    world
        .rail
        .settle_intent(&payment, FakeSettlement::Captured)
        .expect("the payment exists");
    let answer = deliver(&world, &pool, "capture_succeeded", &payment).await;
    assert!(
        answer["outcome"]
            .as_str()
            .is_some_and(|outcome| outcome.starts_with("booked")),
        "{answer:?}"
    );
    let (amount, charged, hours): (i64, i64, f64) = sqlx::query_as(
        "SELECT amount_minor, charged_minor,
                EXTRACT(EPOCH FROM (end_at - start_at))::float8 / 3600
           FROM p_auction.slot WHERE seller = $1",
    )
    .bind(&seller)
    .fetch_one(&pool)
    .await
    .expect("the sale");
    assert_eq!(
        (amount, charged),
        (29_000, 30_450),
        "charged the frozen quote"
    );
    assert!((hours - 10.0).abs() < f64::EPSILON, "ten hours were sold");
    assert_eq!(
        ledger_balance(&pool, &format!("seller:{seller}")).await,
        -26_100,
        "the seller fee at settlement is $29.00"
    );

    // The sale event: version 2, strict, with the fixed-price fields filled.
    let sales: Vec<Value> = sqlx::query_scalar(
        "SELECT data FROM ever_now_outbox WHERE topic = $1 AND event_type = $2 ORDER BY id",
    )
    .bind(format!("seller/{seller}"))
    .bind(engine::SLOT_WON)
    .fetch_all(&pool)
    .await
    .expect("the outbox");
    assert_eq!(sales.len(), 1, "{sales:?}");
    let sale = &sales[0];
    let schema = event_schema::load(engine::SLOT_WON, 2).expect("the v2 schema");
    let problems = event_schema::validate(&schema, sale, true);
    assert!(problems.is_empty(), "{problems:?}\n{sale}");
    assert_eq!(sale["sale_type"], "buy_now");
    assert_eq!(sale["price"]["list_price_minor"], 2_900);
    assert_eq!(sale["price"]["discount_bps"], 0);
    assert_eq!(sale["price"]["buyer_fee_minor"], 1_450);
    assert_eq!(sale["block_hours"], 10);
    assert_eq!(sale["billing_mode"], Value::Null);

    // The receipt itemises the quote (FR-026's data; the page is phase B).
    let state = ever_now_api::AppState::new(ever_now_realtime::Hub::new()).with_pool(pool.clone());
    let response = ever_now_api::router(state)
        .oneshot(
            axum::http::Request::builder()
                .uri(format!(
                    "/v1/checkout/intents/{}/receipt?token={}",
                    checkout.id, checkout.public_token
                ))
                .body(axum::body::Body::empty())
                .expect("a request"),
        )
        .await
        .expect("the router");
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .expect("a body");
    let receipt: Value = serde_json::from_slice(&bytes).expect("JSON");
    let items = &receipt["items"];
    assert_eq!(items["list_price_minor"], 2_900, "{receipt}");
    assert_eq!(items["hours"], 10);
    assert_eq!(items["discount_bps"], 0);
    assert_eq!(items["price_minor"], 29_000);
    assert_eq!(items["buyer_fee_minor"], 1_450);
    assert_eq!(items["total_minor"], 30_450);

    // And the control books at ITS quote.
    let second = fresh.checkout.rail_ref.clone().expect("a payment");
    world
        .rail
        .settle_intent(&second, FakeSettlement::Captured)
        .expect("the payment exists");
    let answer = deliver(&world, &pool, "capture_succeeded", &second).await;
    assert!(
        answer["outcome"]
            .as_str()
            .is_some_and(|outcome| outcome.starts_with("booked")),
        "{answer:?}"
    );
    let charged: Vec<i64> = sqlx::query_scalar(
        "SELECT charged_minor FROM p_auction.slot WHERE seller = $1 ORDER BY charged_minor",
    )
    .bind(&seller)
    .fetch_all(&pool)
    .await
    .expect("sales");
    assert_eq!(charged, vec![27_405, 30_450]);
}

/// The one-block offer is a short block, so it rides the hold lane like a buy-now of an hour: the
/// checkout authorises, the booking captures the hold it adopted. The control: a purchase checkout
/// that names an amount is refused before anything is prepared — the seller sets the price.
#[tokio::test]
async fn a_one_block_purchase_books_on_the_hold_lane_and_an_amount_is_refused() {
    let Some(pool) = pool().await else { return };
    let world = world();
    let seller = unique("fphold").to_lowercase();
    list(&pool, &seller, 0).await;
    let prepared = prepare::prepare_offer(
        &pool,
        &world.deps,
        &request(
            &seller,
            &format!("{}@buyer.test", unique("h")),
            &unique("k"),
        ),
        Some(Offer::Block),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("quoted");
    assert_eq!(prepared.checkout.lane, Lane::Hold);
    assert_eq!(prepared.checkout.charged.minor(), 3_045);
    let payment = prepared.checkout.rail_ref.clone().expect("a payment");
    world
        .rail
        .settle_intent(&payment, FakeSettlement::Held)
        .expect("the payment exists");
    let answer = deliver(&world, &pool, "hold_placed", &payment).await;
    assert!(
        answer["outcome"]
            .as_str()
            .is_some_and(|outcome| outcome.starts_with("booked")),
        "{answer:?}"
    );

    let mut priced = request(
        &seller,
        &format!("{}@buyer.test", unique("a")),
        &unique("k"),
    );
    priced.amount = Some(Money::from_minor(100, Currency::Usd));
    let refused = prepare::prepare_offer(
        &pool,
        &world.deps,
        &priced,
        Some(Offer::Block),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare");
    assert!(
        matches!(&refused, Err(PrepareRefusal::Invalid(why)) if why.contains("priced by the seller")),
        "{refused:?}"
    );
}

/// A `bid` checkout on a fixed-price listing is refused at the quote, before
/// any payment exists. Quoting it at the stale auction floor would charge the buyer and refund
/// them only when the booking refused it. The control: the same seller's `purchase` checkout is quoted.
#[tokio::test]
async fn a_bid_checkout_on_a_fixed_price_listing_is_refused_before_any_payment() {
    let Some(pool) = pool().await else { return };
    let world = world();
    let seller = unique("fpbid").to_lowercase();
    list(&pool, &seller, 0).await;
    let mut bid = request(
        &seller,
        &format!("{}@buyer.test", unique("b")),
        &unique("k"),
    );
    bid.kind = Kind::Bid;
    bid.amount = Some(Money::from_minor(2_900, Currency::Usd));
    let refused = prepare::prepare(&pool, &world.deps, &bid, OffsetDateTime::now_utc())
        .await
        .expect("prepare");
    assert!(
        matches!(&refused, Err(PrepareRefusal::Invalid(reason)) if reason.contains("fixed price")),
        "{refused:?}"
    );
    let payments: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM checkout_intent WHERE seller = $1 AND rail_ref IS NOT NULL",
    )
    .bind(&seller)
    .fetch_one(&pool)
    .await
    .expect("count");
    assert_eq!(payments, 0, "no payment was prepared for the bid");

    let purchase = prepare::prepare_offer(
        &pool,
        &world.deps,
        &request(
            &seller,
            &format!("{}@buyer.test", unique("p")),
            &unique("k"),
        ),
        Some(Offer::Block),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare");
    assert!(
        purchase.is_ok(),
        "the control: a purchase is quoted, {purchase:?}"
    );
}

/// A paused listing sells nothing through the checkout, on either of its lanes.
///
/// The intent lane refuses at the quote: no checkout row, no payment at the rail. The hosted page
/// is the other way a checkout is paid, and it can only take over a checkout that exists — so the
/// case that matters is a checkout prepared BEFORE the seller was paused: the buyer moves to the
/// rail's page, pays there, and the booking — which decides the sale again under the listing's
/// lock — refuses it. Nothing is sold, and the control is the same seller, resumed.
#[tokio::test]
async fn a_paused_listing_sells_nothing_on_the_intent_lane_nor_through_a_hosted_page() {
    let Some(pool) = pool().await else { return };
    let world = world();
    let seller = unique("fppaused").to_lowercase();
    list(&pool, &seller, 0).await;
    let buy = || async {
        prepare::prepare_offer(
            &pool,
            &world.deps,
            &request(
                &seller,
                &format!("{}@buyer.test", unique("p")),
                &unique("k"),
            ),
            Some(Offer::Block),
            OffsetDateTime::now_utc(),
        )
        .await
        .expect("prepare")
    };
    let pause = |paused: bool| {
        let (pool, seller) = (&pool, &seller);
        async move {
            let mut conn = pool.acquire().await.expect("connection");
            ever_now_plugin_auction::store::set_paused(&mut conn, seller, paused)
                .await
                .expect("the pause");
        }
    };
    let sold = || async {
        let count: i64 =
            sqlx::query_scalar("SELECT count(*)::BIGINT FROM p_auction.slot WHERE seller = $1")
                .bind(&seller)
                .fetch_one(&pool)
                .await
                .expect("count");
        count
    };

    // A checkout prepared while the seller sells; then the seller is paused.
    let before_pause = buy().await.expect("quoted while selling");
    pause(true).await;

    // The intent lane: refused at the quote, and nothing was prepared at the rail for it.
    let refused = buy().await;
    assert!(
        matches!(&refused, Err(PrepareRefusal::Invalid(why)) if why.contains("not selling right now")),
        "{refused:?}"
    );
    let checkouts: i64 =
        sqlx::query_scalar("SELECT count(*)::BIGINT FROM checkout_intent WHERE seller = $1")
            .bind(&seller)
            .fetch_one(&pool)
            .await
            .expect("count");
    assert_eq!(checkouts, 1, "only the one prepared before the pause");

    // The hosted page takes that earlier checkout over, and the buyer pays there.
    let hosted = ever_now_checkout::sessions::start_hosted(
        &pool,
        &world.deps,
        &before_pause.checkout.id,
        &before_pause.checkout.public_token,
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("the fallback")
    .expect("a hosted page");
    let payment = world
        .rail
        .hosted_payment(&hosted.session.id)
        .expect("the payment behind the page");
    world
        .rail
        .settle_intent(&payment, FakeSettlement::Held)
        .expect("the payment exists");
    let answer = deliver(&world, &pool, "hosted_completed", &hosted.session.id).await;
    assert!(
        !answer["outcome"]
            .as_str()
            .is_some_and(|outcome| outcome.starts_with("booked")),
        "a paused seller's time was sold through the hosted page: {answer:?}"
    );
    assert!(
        answer.to_string().contains("not selling right now"),
        "the refusal is the pause: {answer:?}"
    );
    assert_eq!(sold().await, 0, "no slot was sold");

    // And the buyer's money. The page placed a hold; the booking that refused the sale did not
    // keep it and did not leave it to be given back by hand: in its own transaction it marked the
    // checkout refused and queued the hold's release, once.
    let state = || async {
        let state: String = sqlx::query_scalar("SELECT state FROM checkout_intent WHERE id = $1")
            .bind(&before_pause.checkout.id)
            .fetch_one(&pool)
            .await
            .expect("the checkout");
        state
    };
    assert_eq!(state().await, "refused");
    let queued: i64 = sqlx::query_scalar(
        "SELECT count(*)::BIGINT FROM ever_now_job
          WHERE kind = 'checkout.void' AND dedupe_key = $1
            AND payload->>'checkout_id' = $2 AND payload->>'rail_ref' = $3",
    )
    .bind(format!("checkout.void:{payment}"))
    .bind(&before_pause.checkout.id)
    .bind(&payment)
    .fetch_one(&pool)
    .await
    .expect("count");
    assert_eq!(queued, 1, "the refusal queues the hold's release");
    let held_at_the_rail = || async {
        world
            .rail
            .inspect(
                &world.scope.platform_entity,
                &ever_now_payments_api::RailRef::new(world.scope.rail.clone(), &payment),
            )
            .await
            .expect("inspect")
            .status
    };
    assert!(
        matches!(
            held_at_the_rail().await,
            ever_now_payments_api::InspectedStatus::Held
        ),
        "the control: until the job runs, the buyer's card is still authorised"
    );
    // The job's own body, as the worker runs it. The assertion is the rail's answer, not our
    // record of it: the hold is back with the buyer.
    let rail: Arc<dyn ever_now_payments_api::PaymentRail> = world.rail.clone();
    let released = ever_now_checkout::voids::run_void(
        &pool,
        &world.deps,
        &rail,
        &before_pause.checkout.id,
        &payment,
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("the void");
    assert_eq!(released, ever_now_checkout::voids::VoidReport::Released);
    assert!(
        matches!(
            held_at_the_rail().await,
            ever_now_payments_api::InspectedStatus::Cancelled
        ),
        "the refused buyer's hold must be released"
    );
    assert_eq!(state().await, "voided");

    // The control: resumed, the same seller's next checkout books.
    pause(false).await;
    let after = buy().await.expect("quoted once resumed");
    let payment = after.checkout.rail_ref.clone().expect("a payment");
    world
        .rail
        .settle_intent(&payment, FakeSettlement::Held)
        .expect("the payment exists");
    let answer = deliver(&world, &pool, "hold_placed", &payment).await;
    assert!(
        answer["outcome"]
            .as_str()
            .is_some_and(|outcome| outcome.starts_with("booked")),
        "{answer:?}"
    );
    assert_eq!(sold().await, 1);
}

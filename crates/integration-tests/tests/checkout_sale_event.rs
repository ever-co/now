// SPDX-License-Identifier: Apache-2.0
//! **A sale booked through the checkout publishes the whole `time.slot_won` version 2** (spec 033).
//!
//! On a deployment with a payment rail every purchase is booked by the checkout — the rail's
//! notification, verified and read back, books the bid (`ever_now_checkout::booking`) — and that is
//! the path a real buyer takes. The catalogue test drives the service calls and the API test the
//! direct bid route; this one books through the checkout against the fake rail and holds the row it
//! wrote to the published schema, strict, with the facts `sale_facts::fill` composes present. A
//! booking that skipped `fill` would still sell, and its row would lack `kind`, `managed_by`,
//! `workspace_id` and the rest, which the schema requires — so this goes red.
//!
//! It also holds the price to the checkout's own quote: the buyer fee on the event is the fee the
//! checkout froze (D115), not one recomputed at booking.
//!
//! And the checkout's opaque `ref` (spec 033 FR-009): stored on the intent, copied to the sale's
//! `engagement_ref`, and refused when it is not 1–64 of `[A-Za-z0-9-]` — by the checkout and, for a
//! writer that forgot to ask, by the table. A bid only leads at booking; the close writes its sale
//! later, from the round, and the `ref` reaches that sale too.
//!
//! Requires Postgres; skips without `DATABASE_URL`, like every integration test here.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ever_now_checkout::backend::FakeBackend;
use ever_now_checkout::prepare::{Accept, PrepareRequest};
use ever_now_checkout::store::Kind;
use ever_now_checkout::{CheckoutDeps, LEGAL_VERSIONS, notifications, prepare};
use ever_now_core::{Currency, Money};
use ever_now_db::{PgPool, apply as apply_migrations, connect, core_migration_set};
use ever_now_payments_api::{NotificationAudience, PaymentRail as _};
use ever_now_plugin_auction::{MANIFEST as AUCTION, engine, service};
use ever_now_plugin_host::MoneyScope;
use ever_now_plugin_payments_fake::{
    FAKE_SIGNATURE_HEADER, FAKE_SIGNATURE_VALID, FakeRail, FakeSettlement,
};
use ever_now_plugin_profiles::operated;
use ever_now_test_utils::event_schema;
use serde_json::{Value, json};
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
        eprintln!("SKIP checkout_sale_event: DATABASE_URL is unset");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    // Every plugin's set: the booking composes the sale's facts from the profiles plugin's tables.
    for set in ever_now_api::plugins::migration_sets() {
        apply_migrations(&pool, &set).await.expect("migrations");
    }
    Some(pool)
}

/// An operated agent listing one-hour blocks: the facts `fill` must put on its sale.
async fn operated_agent(pool: &PgPool, seller: &str) {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    ever_now_plugin_profiles::store::upsert_profile(
        &mut tx,
        seller,
        &ever_now_plugin_profiles::store::NewProfile::new("agent", Some("Booked"), None),
    )
    .await
    .expect("a card");
    operated::write(
        &mut tx,
        seller,
        &operated::Operated {
            managed_by: Some(operated::EVER_OPS.to_owned()),
            ever_ops_link: Some(operated::EverOpsLink {
                instance_url: "https://ops.example.test".to_owned(),
                kind: "agent".to_owned(),
                reference: "booked-agent".to_owned(),
                provider_ref: "booked-provider".to_owned(),
            }),
            automated: Some(false),
            ..operated::Operated::default()
        },
    )
    .await
    .expect("the operator link");
    ever_now_plugin_auction::store::upsert_listing(
        &mut tx,
        seller,
        Duration::hours(1),
        Money::from_minor(6_000, Currency::Usd),
        Duration::ZERO,
        false,
    )
    .await
    .expect("a listing");
    tx.commit().await.expect("commit");
}

/// A rail, a checkout over it and an operated seller of its own.
struct Desk {
    rail: Arc<FakeRail>,
    scope: MoneyScope,
    deps: CheckoutDeps,
    seller: String,
}

async fn desk(pool: &PgPool) -> Desk {
    // Padded: a stem minted in the first hundredth of a second is shorter than ten characters.
    let stem = format!("{:0>10}", unique(""));
    let name = ever_now_core::Rail::new(format!("fake-{}", &stem[stem.len() - 10..]))
        .expect("a valid rail key");
    let rail = Arc::new(FakeRail::named(name));
    let scope = MoneyScope::from_parts(None, Some(rail.rail().as_str())).expect("scope");
    let deps = CheckoutDeps {
        backend: Arc::new(FakeBackend::new(Arc::clone(&rail))),
        scope: scope.clone(),
        web_url: "http://web.test".to_owned(),
    };
    let seller = unique("cbook").to_lowercase();
    operated_agent(pool, &seller).await;
    Desk {
        rail,
        scope,
        deps,
        seller,
    }
}

fn bid(seller: &str, engagement_ref: Option<&str>) -> PrepareRequest {
    PrepareRequest {
        kind: Kind::Bid,
        seller: Some(seller.to_owned()),
        tag: None,
        market: None,
        locale: String::new(),
        handle: None,
        amount: Some(Money::from_minor(6_000, Currency::Usd)),
        email: Some(format!("{}@buyer.test", unique("b"))),
        session: None,
        idempotency_key: unique("k"),
        accept: Accept {
            tos: LEGAL_VERSIONS.tos.to_owned(),
            privacy: LEGAL_VERSIONS.privacy.to_owned(),
        },
        client_ip: None,
        engagement_ref: engagement_ref.map(str::to_owned),
        return_to: None,
    }
}

/// Prepares a buy-now, pays it on the fake rail and books it through the signed notification —
/// the path a real buyer's purchase takes. Returns the preparation and the seller's sale events.
async fn book(
    pool: &PgPool,
    desk: &Desk,
    engagement_ref: Option<&str>,
) -> (prepare::Prepared, Vec<Value>) {
    let prepared = prepare::prepare(
        pool,
        &desk.deps,
        &bid(&desk.seller, engagement_ref),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("quoted");
    let payment = prepared.checkout.rail_ref.clone().expect("a payment");
    desk.rail
        .settle_intent(&payment, FakeSettlement::Held)
        .expect("the payment exists");
    let body = serde_json::json!({ "id": unique("evt"), "type": "hold_placed", "object": payment })
        .to_string()
        .into_bytes();
    let headers = vec![(
        FAKE_SIGNATURE_HEADER.to_owned(),
        FAKE_SIGNATURE_VALID.to_owned(),
    )];
    let answer = notifications::receive(
        pool,
        &desk.deps,
        notifications::Delivery {
            entity: &desk.scope.platform_entity,
            audience: NotificationAudience::Platform,
            headers: &headers,
            body: &body,
        },
        OffsetDateTime::now_utc(),
    )
    .await;
    assert_eq!(answer.status, 200, "{:?}", answer.body);
    assert!(
        answer.body["outcome"]
            .as_str()
            .is_some_and(|outcome| outcome.starts_with("booked")),
        "the payment books the sale: {:?}",
        answer.body
    );
    let sales: Vec<Value> = sqlx::query_scalar(
        "SELECT data FROM ever_now_outbox WHERE topic = $1 AND event_type = $2 ORDER BY id",
    )
    .bind(format!("seller/{}", desk.seller))
    .bind(engine::SLOT_WON)
    .fetch_all(pool)
    .await
    .expect("the outbox");
    (prepared, sales)
}

#[tokio::test]
async fn a_sale_booked_through_the_checkout_publishes_the_whole_v2_sale() {
    let Some(pool) = pool().await else { return };
    let desk = desk(&pool).await;
    let (prepared, sales) = book(&pool, &desk, None).await;
    assert_eq!(sales.len(), 1, "one sale, one event: {sales:?}");
    let sale = &sales[0];
    let schema = event_schema::load(engine::SLOT_WON, 2).expect("the v2 schema");
    let problems = event_schema::validate(&schema, sale, true);
    assert!(problems.is_empty(), "{problems:?}\n{sale}");
    // The facts only `fill` can put there — the control a booking without it fails.
    assert_eq!(sale["kind"], "agent", "{sale}");
    assert_eq!(sale["managed_by"], "ever-ops", "{sale}");
    assert_eq!(sale["provider_ref"], "booked-provider", "{sale}");
    assert_eq!(sale["sale_type"], "buy_now");
    assert!(sale["slot_id"].is_string(), "{sale}");
    assert_eq!(sale["buyer_handle"], Value::Null);
    // No `ref` on the checkout, none on the sale.
    assert_eq!(sale["engagement_ref"], Value::Null, "{sale}");
    // The fee the checkout quoted and froze, carried rather than recomputed.
    assert_eq!(
        sale["price"]["buyer_fee_minor"],
        prepared.checkout.fee.minor(),
        "{sale}"
    );
}

/// Spec 033 FR-009: a "buy more" link's `ref` rides the checkout into the sale, unchanged, and a
/// `ref` that is not plain and short is refused before any payment exists.
#[tokio::test]
async fn a_checkout_s_ref_becomes_the_sale_s_engagement_ref() {
    let Some(pool) = pool().await else { return };
    let desk = desk(&pool).await;
    let reference = "eng-42-Atlas";
    let (prepared, sales) = book(&pool, &desk, Some(reference)).await;
    assert_eq!(
        prepared.checkout.engagement_ref.as_deref(),
        Some(reference),
        "stored on the intent"
    );
    assert_eq!(sales.len(), 1, "{sales:?}");
    assert_eq!(sales[0]["engagement_ref"], reference, "{}", sales[0]);
    let schema = event_schema::load(engine::SLOT_WON, 2).expect("the v2 schema");
    assert!(event_schema::validate(&schema, &sales[0], true).is_empty());

    // Refused before anything is prepared: too long, a space, markup, a separator.
    let long = "a".repeat(65);
    for refused in [long.as_str(), "eng 42", "<b>eng</b>", "eng/42"] {
        let answer = prepare::prepare(
            &pool,
            &desk.deps,
            &bid(&desk.seller, Some(refused)),
            OffsetDateTime::now_utc(),
        )
        .await
        .expect("prepare");
        assert!(
            matches!(answer, Err(prepare::PrepareRefusal::Invalid(ref why)) if why.contains("ref")),
            "`{refused}` was not refused as a ref: {answer:?}"
        );
    }
    // The control: the longest plain `ref` is taken, and an empty one is none.
    let longest = "A".repeat(64);
    assert_eq!(
        prepare::engagement_ref(Some(&longest)),
        Ok(Some(longest.clone()))
    );
    assert_eq!(prepare::engagement_ref(Some("")), Ok(None));
    // And the table refuses what a writer that forgot to ask would store.
    let stored = sqlx::query("UPDATE checkout_intent SET engagement_ref = $2 WHERE id = $1")
        .bind(&prepared.checkout.id)
        .bind("eng 42")
        .execute(&pool)
        .await;
    assert!(
        stored.is_err_and(|error| error
            .to_string()
            .contains("checkout_intent_engagement_ref_shape")),
        "the table took a ref with a space"
    );
}

/// The `ref` is part of the request. The same key under another `ref`
/// is refused as a different request rather than answered with the first preparation and the
/// second `ref` silently dropped; the control is the same request again, which replays.
#[tokio::test]
async fn a_key_spent_with_one_ref_refuses_another() {
    let Some(pool) = pool().await else { return };
    let desk = desk(&pool).await;
    let first = bid(&desk.seller, Some("eng-first"));
    let made = prepare::prepare(&pool, &desk.deps, &first, OffsetDateTime::now_utc())
        .await
        .expect("prepare")
        .expect("quoted");
    assert!(!made.replayed);

    let mut other = first.clone();
    other.engagement_ref = Some("eng-second".to_owned());
    let answer = prepare::prepare(&pool, &desk.deps, &other, OffsetDateTime::now_utc())
        .await
        .expect("prepare");
    assert!(
        matches!(answer, Err(prepare::PrepareRefusal::Conflict(_))),
        "another ref under a spent key was answered: {answer:?}"
    );
    let mut none = first.clone();
    none.engagement_ref = None;
    let answer = prepare::prepare(&pool, &desk.deps, &none, OffsetDateTime::now_utc())
        .await
        .expect("prepare");
    assert!(
        matches!(answer, Err(prepare::PrepareRefusal::Conflict(_))),
        "the ref dropped under a spent key was answered: {answer:?}"
    );

    // The control: the same request, ref and all, is the same preparation.
    let again = prepare::prepare(&pool, &desk.deps, &first, OffsetDateTime::now_utc())
        .await
        .expect("prepare")
        .expect("replayed");
    assert!(again.replayed);
    assert_eq!(again.checkout.id, made.checkout.id);
    assert_eq!(again.checkout.engagement_ref.as_deref(), Some("eng-first"));
    // Hygiene on a shared database: nothing pays this checkout, and an open one on a rail no other
    // test knows would sit in every later sweep's batch (`checkout_money_completion.rs`).
    sqlx::query(
        "UPDATE checkout_intent SET state = 'canceled' WHERE id = $1 AND state = 'pending'",
    )
    .bind(&made.checkout.id)
    .execute(&pool)
    .await
    .expect("close the test's checkout");
}

/// Closes `desk`'s open round now, as the worker's close job does — decide, compose the sale's
/// facts, apply — and returns the `time.slot_won` row the close wrote.
async fn close(pool: &PgPool, desk: &Desk) -> Value {
    sqlx::query(
        "UPDATE p_auction.round SET scheduled_close = now() - interval '1 minute'
          WHERE seller = $1 AND status = 'open'",
    )
    .bind(&desk.seller)
    .execute(pool)
    .await
    .expect("the close is due");
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let closed = service::close_due(&mut tx, &desk.seller, None)
        .await
        .expect("a close")
        .into_placed()
        .expect("the round was due");
    let effects = ever_now_checkout::sale_facts::fill(&mut tx, closed.effects)
        .await
        .expect("the sale's facts");
    ever_now_plugin_host::apply(
        &mut tx,
        AUCTION.id,
        AUCTION.capabilities,
        &desk.scope,
        &effects,
    )
    .await
    .expect("apply");
    tx.commit().await.expect("commit");
    let slot = closed.response["slot_id"]
        .as_str()
        .expect("the close sold")
        .to_owned();
    sqlx::query_scalar(
        "SELECT data FROM ever_now_outbox
          WHERE topic = $1 AND event_type = $2 AND data->>'slot_id' = $3",
    )
    .bind(format!("seller/{}", desk.seller))
    .bind(engine::SLOT_WON)
    .bind(&slot)
    .fetch_one(pool)
    .await
    .expect("the close's sale")
}

/// The one purchase on the dashboard of whoever paid for `checkout`.
async fn bought_with(pool: &PgPool, checkout: &str) -> Value {
    let buyer: String = sqlx::query_scalar("SELECT account_id FROM checkout_intent WHERE id = $1")
        .bind(checkout)
        .fetch_one(pool)
        .await
        .expect("the buyer's account");
    let mut conn = pool.acquire().await.expect("connection");
    let session = ever_now_auth::create_session(&mut conn, &buyer, OffsetDateTime::now_utc())
        .await
        .expect("a session");
    let state = ever_now_api::AppState::new(ever_now_realtime::Hub::new()).with_pool(pool.clone());
    let response = ever_now_api::router(state)
        .oneshot(
            axum::http::Request::builder()
                .uri("/v1/my/overview")
                .header("x-ever-now-session", session.raw)
                .body(axum::body::Body::empty())
                .expect("a request"),
        )
        .await
        .expect("the router");
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("a body");
    let overview: Value = serde_json::from_slice(&bytes).expect("JSON");
    let purchases = overview["purchases"].as_array().expect("purchases");
    assert_eq!(purchases.len(), 1, "{overview}");
    purchases[0].clone()
}

/// A purchase on its buyer's dashboard names the receipt of the checkout that paid for it, whether
/// it was bought now or won at the close, and the same keys open nothing for anybody else.
#[tokio::test]
async fn a_purchase_names_its_receipt_to_its_buyer_and_to_nobody_else() {
    let Some(pool) = pool().await else { return };
    let desk = desk(&pool).await;
    let (bought, _) = book(&pool, &desk, None).await;
    let (won, _) = book(&pool, &desk, None).await;
    close(&pool, &desk).await;

    for paid in [&bought.checkout, &won.checkout] {
        let row = bought_with(&pool, &paid.id).await;
        assert_eq!(
            row["receipt"],
            json!({ "id": paid.id, "token": paid.public_token }),
            "{row}"
        );
    }

    let keys = [
        bought.checkout.idempotency_key.clone(),
        won.checkout.idempotency_key.clone(),
    ];
    let mut conn = pool.acquire().await.expect("connection");
    let others = ever_now_checkout::store::receipt_links(&mut conn, "somebody-else", &keys)
        .await
        .expect("a read");
    assert_eq!(others, []);
}

/// A bid booked through the checkout only LEADS; the close sells it
/// later, from the round, in another transaction — and the checkout's `ref` still reaches that
/// sale. The control is the next round's winner, booked through the checkout without one: its sale
/// keeps `null`, so a close that lent any `ref` it could find to the winner fails here.
#[tokio::test]
async fn a_bid_s_ref_reaches_the_sale_its_close_writes() {
    let Some(pool) = pool().await else { return };
    let desk = desk(&pool).await;
    // The listing's first sale is a buy-now, and it opens the round the next bid stands in.
    let (_, sales) = book(&pool, &desk, None).await;
    assert_eq!(sales.len(), 1, "{sales:?}");

    let reference = "eng-close-7";
    let (leading, sales) = book(&pool, &desk, Some(reference)).await;
    assert_eq!(leading.checkout.engagement_ref.as_deref(), Some(reference));
    assert_eq!(sales.len(), 1, "a leading bid is not a sale yet: {sales:?}");
    let sale = close(&pool, &desk).await;
    let schema = event_schema::load(engine::SLOT_WON, 2).expect("the v2 schema");
    assert_eq!(sale["sale_type"], "auction", "{sale}");
    assert_eq!(sale["engagement_ref"], reference, "{sale}");
    let problems = event_schema::validate(&schema, &sale, true);
    assert!(
        problems.is_empty(),
        "{problems:?}
{sale}"
    );

    // The control: the next round's winner came through the checkout with no `ref`.
    let (plain, _) = book(&pool, &desk, None).await;
    assert_eq!(plain.checkout.engagement_ref, None);
    let sale = close(&pool, &desk).await;
    assert_eq!(sale["sale_type"], "auction", "{sale}");
    let winner: Option<String> =
        sqlx::query_scalar("SELECT account_id FROM checkout_intent WHERE id = $1")
            .bind(&plain.checkout.id)
            .fetch_one(&pool)
            .await
            .expect("the booked checkout");
    assert_eq!(
        sale["buyer"],
        json!(winner),
        "the checkout's buyer won: {sale}"
    );
    assert_eq!(sale["engagement_ref"], Value::Null, "{sale}");
    assert!(event_schema::validate(&schema, &sale, true).is_empty());
}

// SPDX-License-Identifier: Apache-2.0
//! The checkout end to end, against real Postgres and the fake rail.
//!
//! # What these tests are for
//!
//! A browser puts a card in front of a rail, an account is born from a payment, and the worker's
//! `authorize` can do more than CREATE a hold. This file is the proof that the three properties
//! the design rests on actually hold:
//!
//! 1. **The browser never states a money fact.** Every booking here comes from a notification the
//!    handler *verified* and then *read back at the rail* — and the load-bearing test
//!    [`a_notification_that_lies_about_a_payment_books_nothing`] delivers a correctly-signed body
//!    that claims a hold was placed on a payment nobody paid. If the handler believed bodies, it
//!    would book a bid for free.
//! 2. **One payment is adopted, never duplicated.** [`the_worker_adopts_the_checkouts_hold`]
//!    counts the rail's holds before and after the worker runs. A second hold would mean a buyer
//!    authorised twice for one bid.
//! 3. **Money never goes missing.** [`a_captured_payment_on_a_closed_checkout_is_refunded`] takes
//!    the path where answering "ignored" would drop somebody's money on the floor.
//!
//! # Isolation on a shared database
//!
//! `ever_now_test` is shared with every other test in the run. Global accounts (`refunds:pending`,
//! `rail:funds`) are therefore never asserted absolutely; every assertion is scoped to rows this
//! test created, by keys built from its own unique stems. Each test also gets its OWN fake rail
//! (`fake-<stem>`), because a rail answer is attributed back to its movement by `(rail, handle)`
//! and two `FakeRail`s both called `fake` mint colliding handles.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::Arc;

use ever_now_checkout::backend::FakeBackend;
use ever_now_checkout::prepare::{Accept, PrepareRefusal, PrepareRequest};
use ever_now_checkout::store::{Kind, Lane};
use ever_now_checkout::{CheckoutDeps, LEGAL_VERSIONS, notifications, prepare, quote, store};
use ever_now_core::{Currency, Money};
use ever_now_db::{apply as apply_migrations, connect, core_migration_set, rail_calls};
use ever_now_payments_api::{
    CheckoutRail, NotificationAudience, PaymentRail, RailOutcomes, RailRef,
};
use ever_now_plugin_api::MigrationSet;
use ever_now_plugin_auction::store as auction_store;
use ever_now_plugin_host::MoneyScope;
use ever_now_plugin_payments_fake::{
    FAKE_SIGNATURE_HEADER, FAKE_SIGNATURE_VALID, FakeRail, FakeSettlement,
};
use ever_now_worker::{RailContext, run_one};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};

const USD: Currency = Currency::Usd;

/// An hour-long block: `Lane::for_duration` splits at eight hours, so this is the **hold** lane —
/// authorise at the bid, capture at the win. It is the lane the adopt path exists for.
const HOLD_LANE_BLOCK: Duration = Duration::hours(1);
/// A week-long block is the **capture** lane: charged now, refunded in full if displaced.
const CAPTURE_LANE_BLOCK: Duration = Duration::days(7);

fn usd(minor: i64) -> Money {
    Money::from_minor(minor, USD)
}

fn unique(label: &str) -> String {
    // A clock alone is not unique. Tests in one binary run CONCURRENTLY, so two calls can read
    // the same nanosecond — and then two ids a test believes are distinct are one id, the second
    // insert fails on a key it believed was fresh, and the failure reads as a product defect.
    //
    // 🔴 The counter is a SEPARATE FIELD, not added to the clock. Adding it looked right and is
    // not: a sum is one number two different pairs can reach — a call at tick T with counter 5
    // and a call at tick T+2 with counter 3 render the same string. A concurrency test meets it
    // only by chance (2 in 2000), so it can pass a test written to prove it cannot happen.
    //
    // Rendered side by side the pair is injective, because the counter alone already is: every
    // caller gets its own value from one atomic. The clock is what keeps ids fresh across RUNS;
    // the counter is what keeps them distinct within one.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{label}{nanos}-{seq}")
}

/// A short unique lowercase-digit stem for a handle or tag that must stay under the 30-char cap.
///
/// The LOW-order digits of the nanosecond clock, which change every call — the HIGH-order ones
/// barely move within a run, so `unique("")[..6]` collided across tests seconds apart and one
/// test's handle became another's, which the handle hold then correctly refused. Ten digits is
/// sub-10ms resolution, and these tests take the queue lock in turn.
fn unique_stem() -> String {
    let u = unique("");
    u[u.len().saturating_sub(10)..].to_owned()
}

/// This test's own pool. Deliberately small, and deliberately NOT shared between tests: a
/// `PgPool` keeps background tasks on the runtime that created it and `#[tokio::test]` gives
/// every test its OWN runtime, so a pool cached in a `static` and reused by the next test is a
/// pool whose reaper died with the runtime that made it — after which every acquire times out.
///
/// Four connections, taken while this test holds the queue lock, so one pool exists at a time.
/// The Postgres here is shared with every other stack on this machine and its ceiling is 100.
async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — this file is the only \
             proof that a payment becomes a purchase without the browser being believed, and \
             skipping it silently is how that guarantee would rot"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    apply_migrations(
        &pool,
        &MigrationSet {
            schema: "p_auction",
            migrations: ever_now_plugin_auction::MIGRATIONS,
        },
    )
    .await
    .expect("auction migrations");
    apply_migrations(
        &pool,
        &MigrationSet {
            schema: "p_ranks",
            migrations: ever_now_plugin_ranks::MIGRATIONS,
        },
    )
    .await
    .expect("ranks migrations");
    Some(pool)
}

/// The job queue is one shared TABLE, and these tests drain it by claiming every due job. Two of
/// them running at once therefore each run the other's movements — against their own rail, which
/// knows nothing about them — and the symptom is a missing `ever_now_rail_call` row in whichever test
/// lost the race. Roughly one run in six.
///
/// That is a harness fact and not a product fact, so it is fixed in the harness: the tests in this
/// binary take a turn each. The alternative is a database per test, and the alternative to that is
/// a flake nobody can reproduce on purpose.
static QUEUE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// One test's world: its own rail, its own backend, its own scope.
struct World {
    rail: Arc<FakeRail>,
    /// The same backend `deps` holds, kept concretely so a test can read what was stored in it.
    /// Through `Arc<dyn CheckoutBackend>` it would only be assertable by its trait methods.
    backend: Arc<FakeBackend>,
    deps: CheckoutDeps,
    scope: MoneyScope,
}

fn world(stem: &str) -> World {
    let name = ever_now_core::Rail::new(format!("fake-{stem}")).expect("a valid rail key");
    let rail = Arc::new(FakeRail::named(name));
    let scope = MoneyScope::from_parts(None, Some(rail.rail().as_str())).expect("scope");
    let backend = Arc::new(FakeBackend::new(Arc::clone(&rail)));
    World {
        deps: CheckoutDeps {
            backend: Arc::clone(&backend) as Arc<dyn ever_now_checkout::backend::CheckoutBackend>,
            scope: scope.clone(),
            web_url: "http://web.test".to_owned(),
        },
        backend,
        rail,
        scope,
    }
}

impl World {
    fn context(&self) -> RailContext {
        RailContext {
            rail: Arc::clone(&self.rail) as Arc<dyn PaymentRail>,
            outcomes: vec![Arc::clone(&self.rail) as Arc<dyn RailOutcomes>],
            checkout: Some(self.deps.clone()),
        }
    }
}

async fn list_seller(pool: &PgPool, seller: &str, block: Duration, floor_minor: i64) {
    use sqlx::Acquire as _;
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    auction_store::upsert_listing(
        &mut tx,
        seller,
        block,
        usd(floor_minor),
        Duration::ZERO,
        false,
    )
    .await
    .expect("listing");
    tx.commit().await.expect("commit");
}

fn accept() -> Accept {
    Accept {
        tos: LEGAL_VERSIONS.tos.to_owned(),
        privacy: LEGAL_VERSIONS.privacy.to_owned(),
    }
}

fn bid_request(seller: &str, email: &str, minor: i64, key: &str) -> PrepareRequest {
    PrepareRequest {
        kind: Kind::Bid,
        seller: Some(seller.to_owned()),
        tag: None,
        market: None,
        locale: String::new(),
        handle: None,
        amount: Some(usd(minor)),
        email: Some(email.to_owned()),
        session: None,
        idempotency_key: key.to_owned(),
        accept: accept(),
        client_ip: None,
        engagement_ref: None,
        return_to: None,
    }
}

/// A signed-out rank claim: it names the tag it buys onto and the handle it is bought for, and
/// (payment-creates-the-account) an address, never a session.
fn claim_request(tag: &str, handle: &str, email: &str, minor: i64, key: &str) -> PrepareRequest {
    PrepareRequest {
        kind: Kind::Claim,
        seller: None,
        tag: Some(tag.to_owned()),
        market: Some("human".to_owned()),
        locale: String::new(),
        handle: Some(handle.to_owned()),
        amount: Some(usd(minor)),
        email: Some(email.to_owned()),
        session: None,
        idempotency_key: key.to_owned(),
        accept: accept(),
        client_ip: None,
        engagement_ref: None,
        return_to: None,
    }
}

/// Gives `account` (created from `email`) the handle `handle`, the way a settled first claim would
/// — so a later claim can be raced against a name that genuinely exists.
async fn seed_handle(pool: &PgPool, email: &str, handle: &str) {
    use sqlx::Acquire as _;
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let (account, _created) =
        ever_now_auth::find_or_create_account(&mut tx, &ever_now_auth::normalise_email(email))
            .await
            .expect("account");
    ever_now_auth::claim_handle(&mut tx, &account.id, handle)
        .await
        .expect("claim handle");
    tx.commit().await.expect("commit");
}

/// Delivers a correctly-signed notification, exactly as the HTTP route would.
async fn deliver(world: &World, pool: &PgPool, event_id: &str, kind: &str, object: &str) -> String {
    let body = serde_json::json!({ "id": event_id, "type": kind, "object": object })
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
    assert_eq!(
        answer.status, 200,
        "a signed delivery must be answered, not retried: {:?}",
        answer.body
    );
    // A replay answers with BOTH the marker and the outcome recorded the first time, so the
    // caller is told which it got rather than having to infer it from an outcome string that
    // looks identical to a fresh booking's.
    let outcome = answer.body["outcome"].as_str().unwrap_or("");
    if answer.body["replay"].as_bool().unwrap_or(false) {
        format!("replay:{outcome}")
    } else {
        outcome.to_owned()
    }
}

async fn checkout_state(pool: &PgPool, id: &str) -> String {
    let mut conn = pool.acquire().await.expect("connection");
    store::by_id(&mut conn, id)
        .await
        .expect("read")
        .expect("the checkout exists")
        .state
}

/// How many ledger entries name this reference — the scoped assertion this file uses instead of
/// touching a global balance.
async fn entries_for(pool: &PgPool, reference: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM ledger_entry WHERE reference = $1")
        .bind(reference)
        .fetch_one(pool)
        .await
        .expect("count")
}

/// How many PAYMENT legs this checkout's idempotency key produced.
///
/// A purchase books more than one entry — a buy-now books its capture and the settle that
/// allocates it — so "was it booked once?" is a question about the leg that moves money at the
/// rail, not about the entry count. `money.hold` and `money.captured` are the two shapes that
/// leg can take, and which one appears is the engine's business: a bid into an open round holds,
/// a bid on an idle listing buys it now. Counting either keeps the assertion about the property
/// that matters — one payment, once — rather than about which lane the engine chose.
///
/// Keys are unique per test, so this stays scoped on a shared database.
async fn payment_legs_for_key(pool: &PgPool, key: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM ledger_entry
          WHERE reference LIKE $1 AND kind IN ('money.hold', 'money.captured')",
    )
    .bind(format!("%{key}%"))
    .fetch_one(pool)
    .await
    .expect("count")
}

/// The account behind an address, once a payment has minted one.
async fn account_id(pool: &PgPool, email: &str) -> String {
    let mut conn = pool.acquire().await.expect("connection");
    ever_now_auth::account_by_email(&mut conn, &ever_now_auth::normalise_email(email))
        .await
        .expect("lookup")
        .expect("the payment minted an account")
        .id
}

async fn account_exists(pool: &PgPool, email: &str) -> bool {
    let mut conn = pool.acquire().await.expect("connection");
    ever_now_auth::account_by_email(&mut conn, &ever_now_auth::normalise_email(email))
        .await
        .expect("lookup")
        .is_some()
}

/// Runs every job the queue holds, so an assertion is about a settled world.
async fn drain_jobs(pool: &PgPool, world: &World) {
    let context = world.context();
    for _ in 0..20 {
        let ids: Vec<i64> = sqlx::query_scalar(
            "SELECT id FROM ever_now_job
              WHERE completed_at IS NULL AND parked_at IS NULL
                AND (run_at IS NULL OR run_at <= now())
              ORDER BY id",
        )
        .fetch_all(pool)
        .await
        .expect("jobs");
        if ids.is_empty() {
            return;
        }
        for id in ids {
            let _ = run_one(pool, &world.scope, &context, id).await;
        }
    }
}
// ── payment creates the account, and the worker ADOPTS the payment ───────────────────────────

/// The whole spine, in one test: a signed-out buyer pays, the notification mints the account and
/// books the bid through the same engine the direct lane uses, and the worker's `authorize`
/// **adopts** the payment the checkout created rather than making a second one.
///
/// # Why a round is opened first
///
/// A bid on an IDLE listing is a buy-now: it captures, and there is no hold to adopt. The adopt
/// path this test exists for only runs when a bid lands in an OPEN round — so a first buyer buys
/// the current slot now (which opens the auction for the next one), and the buyer under test bids
/// into that. Skipping this would leave `hold_count` at zero on both sides of the worker and the
/// central assertion would pass without ever exercising the thing it names.
#[tokio::test]
async fn a_signed_out_payment_mints_the_account_and_the_worker_adopts_the_hold() {
    let _queue = QUEUE.lock().await;
    let Some(pool) = pool().await else { return };
    let world = world("adopt");
    let seller = unique("seller");
    list_seller(&pool, &seller, HOLD_LANE_BLOCK, 1_000).await;

    // A first buyer takes the current slot, which opens the auction for the next one.
    let opener_email = format!("{}@buyer.test", unique("open"));
    let opener = prepare::prepare(
        &pool,
        &world.deps,
        &bid_request(&seller, &opener_email, 5_000, &unique("k")),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("quoted");
    let opener_payment = opener.checkout.rail_ref.clone().expect("a payment");
    // A hold-lane checkout prepares a manual-capture payment, so the buyer's card is AUTHORISED
    // even when the engine will treat the bid as a buy-now: the capture happens at the worker.
    world
        .rail
        .settle_intent(&opener_payment, FakeSettlement::Held)
        .expect("exists");
    let first_sale = deliver(
        &world,
        &pool,
        &unique("evt"),
        "hold_placed",
        &opener_payment,
    )
    .await;
    assert!(first_sale.starts_with("booked:"), "got: {first_sale}");

    // Now the buyer under test. This address is unknown; the control for that is at the end of
    // the test — the same query, after the payment, answering the other way.
    let email = format!("{}@buyer.test", unique("b"));
    assert!(
        !account_exists(&pool, &email).await,
        "the address must be unknown before the payment; otherwise 'it was minted' proves nothing"
    );

    let key = unique("k");
    let prepared = prepare::prepare(
        &pool,
        &world.deps,
        &bid_request(&seller, &email, 6_500, &key),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("quoted");
    assert_eq!(prepared.checkout.state, "pending");
    assert_eq!(
        prepared.checkout.lane,
        Lane::Hold,
        "an hour is the hold lane"
    );
    // D32 + D72 §2.6: 5% of $65.00 is $3.25, and the card is authorised for the sum.
    assert_eq!(prepared.checkout.fee, usd(325));
    assert_eq!(prepared.checkout.charged, usd(6_825));

    let payment = prepared
        .checkout
        .rail_ref
        .clone()
        .expect("a prepared payment");

    // The buyer's browser completes it. Nothing is booked yet — only the rail knows.
    world
        .rail
        .settle_intent(&payment, FakeSettlement::Held)
        .expect("the payment exists");
    assert_eq!(
        checkout_state(&pool, &prepared.checkout.id).await,
        "pending",
        "paying at the rail must not move the checkout; only a notification does"
    );

    let outcome = deliver(&world, &pool, &unique("evt"), "hold_placed", &payment).await;
    assert!(outcome.starts_with("booked:"), "got: {outcome}");
    assert_eq!(checkout_state(&pool, &prepared.checkout.id).await, "booked");

    // The account was minted from the address the SERVER recorded.
    assert!(
        account_exists(&pool, &email).await,
        "the payment must have created the account"
    );

    // ...and the bid is on the books, through the same engine the direct lane runs, under the
    // checkout's OWN idempotency key.
    assert_eq!(
        payment_legs_for_key(&pool, &key).await,
        1,
        "exactly one payment leg is booked, under the checkout's own idempotency key"
    );
    // The control for that count: a key nothing used has no entries, so the query can tell the
    // difference between "booked" and "matches everything".
    assert_eq!(
        payment_legs_for_key(&pool, &unique("never")).await,
        0,
        "an unrelated key must have no entries"
    );

    // The adopt. Count the rail's holds either side of the worker: the checkout's payment already
    // IS the hold, and the worker must not authorise a second one. The count is non-zero on both
    // sides, which is what makes this assertion mean something.
    let holds_before = world.rail.hold_count();
    assert!(
        holds_before > 0,
        "the buyer's payment must already be a hold at the rail, or there is nothing to adopt"
    );
    drain_jobs(&pool, &world).await;
    assert_eq!(
        world.rail.hold_count(),
        holds_before,
        "the worker must ADOPT the checkout's payment, never authorise a second one"
    );

    // The movement is recorded against the payment the CHECKOUT created. A row here under a
    // DIFFERENT handle would be the worker having minted its own — which is the defect the whole
    // adopt design exists to make impossible.
    let mut conn = pool.acquire().await.expect("connection");
    let call = rail_calls::by_rail_ref(&mut conn, world.scope.rail.as_str(), &payment)
        .await
        .expect("rail call query")
        .unwrap_or_else(|| panic!("no ever_now_rail_call row names the payment `{payment}`"));
    assert_eq!(call.state, "succeeded", "the adopt must have succeeded");
    assert_eq!(call.op, "authorize");
}

// ── the browser (and a lying delivery) never state a money fact ──────────────────────────────

/// The load-bearing test. A correctly-signed delivery claims a hold was placed on a payment
/// nobody ever paid. If the handler trusted bodies it would book a bid for free; because it
/// reads the payment back at the rail, it books nothing.
#[tokio::test]
async fn a_notification_that_lies_about_a_payment_books_nothing() {
    let _queue = QUEUE.lock().await;
    let Some(pool) = pool().await else { return };
    let world = world("liar");
    let seller = unique("seller");
    let email = format!("{}@buyer.test", unique("b"));
    list_seller(&pool, &seller, HOLD_LANE_BLOCK, 1_000).await;

    let key = unique("k");
    let prepared = prepare::prepare(
        &pool,
        &world.deps,
        &bid_request(&seller, &email, 6_500, &key),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("quoted");
    let payment = prepared.checkout.rail_ref.clone().expect("a payment");

    // NOT settled: the payment is still awaiting the payer. The body says otherwise.
    let outcome = deliver(&world, &pool, &unique("evt"), "hold_placed", &payment).await;
    assert_eq!(
        outcome, "pending",
        "a delivery that contradicts the rail must book nothing; got: {outcome}"
    );
    assert_eq!(
        checkout_state(&pool, &prepared.checkout.id).await,
        "pending"
    );
    assert_eq!(
        entries_for(&pool, &format!("auction:bid:{key}:hold")).await,
        0,
        "no hold may be booked for a payment the rail says was never made"
    );
    assert!(
        !account_exists(&pool, &email).await,
        "and no account may be minted by a delivery alone (D83 §3)"
    );

    // The control: settle the payment for real, deliver the SAME shape of body, and it books.
    // Without this, "it booked nothing" would be satisfied by a handler that never books at all.
    world
        .rail
        .settle_intent(&payment, FakeSettlement::Held)
        .expect("the payment exists");
    let outcome = deliver(&world, &pool, &unique("evt"), "hold_placed", &payment).await;
    assert!(
        outcome.starts_with("booked:"),
        "the same delivery must book once the rail agrees; got: {outcome}"
    );
    assert!(account_exists(&pool, &email).await);
}

/// A failed payment mints no account (D83 §3: the authority is the successful charge), and the
/// buyer may try another card on the same payment.
#[tokio::test]
async fn a_failed_payment_mints_no_account_and_leaves_the_checkout_open() {
    let _queue = QUEUE.lock().await;
    let Some(pool) = pool().await else { return };
    let world = world("failed");
    let seller = unique("seller");
    let email = format!("{}@buyer.test", unique("b"));
    list_seller(&pool, &seller, HOLD_LANE_BLOCK, 1_000).await;

    let prepared = prepare::prepare(
        &pool,
        &world.deps,
        &bid_request(&seller, &email, 6_500, &unique("k")),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("quoted");
    let payment = prepared.checkout.rail_ref.clone().expect("a payment");

    world
        .rail
        .settle_intent(&payment, FakeSettlement::Failed("card_declined".to_owned()))
        .expect("the payment exists");
    deliver(&world, &pool, &unique("evt"), "payment_failed", &payment).await;

    assert!(
        !account_exists(&pool, &email).await,
        "a declined card must not create an account"
    );
    assert_eq!(
        checkout_state(&pool, &prepared.checkout.id).await,
        "pending",
        "the buyer may retry another instrument on the same payment"
    );

    // The control: the same address, a payment that succeeds, and the account appears.
    world
        .rail
        .settle_intent(&payment, FakeSettlement::Held)
        .expect("the payment exists");
    deliver(&world, &pool, &unique("evt"), "hold_placed", &payment).await;
    assert!(
        account_exists(&pool, &email).await,
        "the success path is the control that proves the absence above was meaningful"
    );
}

// ── replay and ordering ─────────────────────────────────────────────────────────────────────

/// One event id twice is one of everything; two DIFFERENT event ids for one payment are also one
/// of everything, because the checkout row is locked and the second sees `booked`.
#[tokio::test]
async fn a_replayed_delivery_and_a_second_event_both_book_exactly_once() {
    let _queue = QUEUE.lock().await;
    let Some(pool) = pool().await else { return };
    let world = world("replay");
    let seller = unique("seller");
    let email = format!("{}@buyer.test", unique("b"));
    list_seller(&pool, &seller, HOLD_LANE_BLOCK, 1_000).await;

    let key = unique("k");
    let prepared = prepare::prepare(
        &pool,
        &world.deps,
        &bid_request(&seller, &email, 6_500, &key),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("quoted");
    let payment = prepared.checkout.rail_ref.clone().expect("a payment");
    world
        .rail
        .settle_intent(&payment, FakeSettlement::Held)
        .expect("the payment exists");

    let event = unique("evt");
    let first = deliver(&world, &pool, &event, "hold_placed", &payment).await;
    assert!(first.starts_with("booked:"), "got: {first}");

    // The SAME event id: the delivery guard answers replay without re-running anything.
    let replay = deliver(&world, &pool, &event, "hold_placed", &payment).await;
    assert!(
        replay.starts_with("replay"),
        "a redelivered event id must answer as a replay; got: {replay}"
    );

    // A DIFFERENT event id for the same payment: the checkout row's lock and its state are what
    // stop this one, and the answer says so rather than booking again.
    let second = deliver(&world, &pool, &unique("evt"), "hold_placed", &payment).await;
    assert_eq!(
        second, "already-booked",
        "a second event for one payment must confirm, not re-book; got: {second}"
    );

    assert_eq!(
        payment_legs_for_key(&pool, &key).await,
        1,
        "three deliveries, one payment leg on the books"
    );
}

/// A cancelled payment closes the checkout, and a hold notification arriving afterwards books
/// nothing — the handler acts on what the rail says NOW, so delivery order cannot matter.
#[tokio::test]
async fn a_late_hold_notification_after_a_cancellation_books_nothing() {
    let _queue = QUEUE.lock().await;
    let Some(pool) = pool().await else { return };
    let world = world("late");
    let seller = unique("seller");
    let email = format!("{}@buyer.test", unique("b"));
    list_seller(&pool, &seller, HOLD_LANE_BLOCK, 1_000).await;

    let key = unique("k");
    let prepared = prepare::prepare(
        &pool,
        &world.deps,
        &bid_request(&seller, &email, 6_500, &unique("k")),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("quoted");
    let payment = prepared.checkout.rail_ref.clone().expect("a payment");

    world
        .rail
        .void(
            &world.scope.platform_entity,
            &RailRef::new(world.scope.rail.clone(), &payment),
        )
        .await
        .expect("void");
    deliver(&world, &pool, &unique("evt"), "cancelled", &payment).await;
    assert_eq!(
        checkout_state(&pool, &prepared.checkout.id).await,
        "canceled"
    );

    // The late one. The rail says cancelled, so there is nothing to book.
    let late = deliver(&world, &pool, &unique("evt"), "hold_placed", &payment).await;
    assert!(
        !late.starts_with("booked:"),
        "a hold notification for a cancelled payment must not book; got: {late}"
    );
    assert_eq!(
        entries_for(&pool, &format!("auction:bid:{key}:hold")).await,
        0
    );
}

// ── money never goes missing ────────────────────────────────────────────────────────────────

/// The path that could drop money. A payment is CAPTURED at the rail on a checkout that is no
/// longer open; the handler must adopt the capture and refund it in full, not answer "ignored".
#[tokio::test]
async fn a_captured_payment_on_a_closed_checkout_is_adopted_and_refunded() {
    let _queue = QUEUE.lock().await;
    let Some(pool) = pool().await else { return };
    let world = world("stray");
    let seller = unique("seller");
    let email = format!("{}@buyer.test", unique("b"));
    list_seller(&pool, &seller, CAPTURE_LANE_BLOCK, 1_000).await;

    let key = unique("k");
    let prepared = prepare::prepare(
        &pool,
        &world.deps,
        &bid_request(&seller, &email, 6_500, &key),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("quoted");
    assert_eq!(
        prepared.checkout.lane,
        Lane::Capture,
        "a week is the capture lane"
    );
    let payment = prepared.checkout.rail_ref.clone().expect("a payment");

    // The checkout is closed while the payment is still in flight — the sweep expired it, or the
    // buyer walked away and it timed out.
    {
        use sqlx::Acquire as _;
        let mut conn = pool.acquire().await.expect("connection");
        let mut tx = conn.begin().await.expect("begin");
        store::transition(
            &mut tx,
            &prepared.checkout.id,
            &["pending"],
            "expired",
            OffsetDateTime::now_utc(),
        )
        .await
        .expect("expire");
        tx.commit().await.expect("commit");
    }

    // ...and THEN the payment succeeds. This is real money, taken, on a checkout that will never
    // become a purchase.
    world
        .rail
        .settle_intent(&payment, FakeSettlement::Captured)
        .expect("the payment exists");
    let outcome = deliver(&world, &pool, &unique("evt"), "capture_succeeded", &payment).await;

    assert!(
        outcome.starts_with("refused:refunding"),
        "captured money on a closed checkout must be adopted and returned, never ignored; got: \
         {outcome}"
    );
    assert_eq!(
        checkout_state(&pool, &prepared.checkout.id).await,
        "refunding"
    );

    // The books say the money moved and is coming back: a capture and a refund, both booked.
    drain_jobs(&pool, &world).await;
    let refunded: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ledger_entry WHERE kind = 'money.refund_committed' AND reference LIKE $1",
    )
    .bind(format!("%{key}%"))
    .fetch_one(&pool)
    .await
    .expect("count");
    assert_eq!(
        refunded, 1,
        "the full charge must be booked as a refund (D76: including the buyer fee)"
    );
}

/// The engine refusing AFTER the payer paid, in the hold lane: the checkout is refused and the
/// worker releases the hold at the rail. Nobody is left authorised for a bid they did not win.
#[tokio::test]
async fn an_engine_refusal_after_payment_releases_the_hold_at_the_rail() {
    let _queue = QUEUE.lock().await;
    let Some(pool) = pool().await else { return };
    let world = world("refuse");
    let seller = unique("seller");
    list_seller(&pool, &seller, HOLD_LANE_BLOCK, 1_000).await;

    // A leader at $100 is placed first, through the ordinary lane.
    let leader_email = format!("{}@buyer.test", unique("lead"));
    let leader_key = unique("k");
    let leader = prepare::prepare(
        &pool,
        &world.deps,
        &bid_request(&seller, &leader_email, 10_000, &leader_key),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("quoted");
    let leader_payment = leader.checkout.rail_ref.clone().expect("a payment");
    world
        .rail
        .settle_intent(&leader_payment, FakeSettlement::Held)
        .expect("exists");
    deliver(
        &world,
        &pool,
        &unique("evt"),
        "hold_placed",
        &leader_payment,
    )
    .await;

    // A second buyer quoted $65 BEFORE the leader existed, and pays afterwards. The engine now
    // refuses: they are below the standing bid.
    let late_email = format!("{}@buyer.test", unique("late"));
    let late_key = unique("k");
    let late = prepare::prepare(
        &pool,
        &world.deps,
        &bid_request(&seller, &late_email, 6_500, &late_key),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare");
    // The quote itself may already refuse — that is the honest outcome and the buyer never pays.
    let Ok(late) = late else {
        assert!(matches!(
            late.expect_err("refused"),
            PrepareRefusal::Invalid(_) | PrepareRefusal::NotFound(_) | PrepareRefusal::Conflict(_)
        ));
        return;
    };
    let late_payment = late.checkout.rail_ref.clone().expect("a payment");
    world
        .rail
        .settle_intent(&late_payment, FakeSettlement::Held)
        .expect("exists");
    let outcome = deliver(&world, &pool, &unique("evt"), "hold_placed", &late_payment).await;

    assert!(
        outcome.starts_with("refused:voiding"),
        "an outbid buyer's hold must be refused and released; got: {outcome}"
    );
    assert_eq!(
        entries_for(&pool, &format!("auction:bid:{late_key}:hold")).await,
        0,
        "no hold may be booked for a bid the engine refused"
    );
    // No account, either: an account with no purchase behind it is the case D93 rejected.
    assert!(
        !account_exists(&pool, &late_email).await,
        "a refused hold-lane bid must not leave an account behind (D93)"
    );

    // The worker releases it at the rail, and the checkout reaches `voided`.
    drain_jobs(&pool, &world).await;
    let inspected = world
        .rail
        .inspect(
            &world.scope.platform_entity,
            &RailRef::new(world.scope.rail.clone(), &late_payment),
        )
        .await
        .expect("inspect");
    assert!(
        matches!(
            inspected.status,
            ever_now_payments_api::InspectedStatus::Cancelled
        ),
        "the refused hold must be cancelled at the rail; got {:?}",
        inspected.status
    );
}

// ── identity rules ──────────────────────────────────────────────────────────────────────────

/// A signed-out checkout may only MINT. An address that already has an account is refused at the
/// quote — because an unverified email must not book onto somebody else's account, which D86
/// would then reveal to a seller.
#[tokio::test]
async fn a_signed_out_checkout_for_an_existing_address_is_refused() {
    let _queue = QUEUE.lock().await;
    let Some(pool) = pool().await else { return };
    let world = world("existing");
    let seller = unique("seller");
    let email = format!("{}@buyer.test", unique("b"));
    list_seller(&pool, &seller, HOLD_LANE_BLOCK, 1_000).await;

    // The address already belongs to somebody.
    {
        use sqlx::Acquire as _;
        let mut conn = pool.acquire().await.expect("connection");
        let mut tx = conn.begin().await.expect("begin");
        ever_now_auth::find_or_create_account(&mut tx, &ever_now_auth::normalise_email(&email))
            .await
            .expect("account");
        tx.commit().await.expect("commit");
    }

    let refusal = prepare::prepare(
        &pool,
        &world.deps,
        &bid_request(&seller, &email, 6_500, &unique("k")),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect_err("an existing address must be refused");
    assert_eq!(
        refusal,
        PrepareRefusal::SignIn,
        "the buyer must be sent to sign in, not silently given somebody else's account"
    );

    // The control: a fresh address on the same seller prepares fine, so the refusal is about the
    // ADDRESS and not about the checkout being broken.
    let fresh = format!("{}@buyer.test", unique("fresh"));
    prepare::prepare(
        &pool,
        &world.deps,
        &bid_request(&seller, &fresh, 6_500, &unique("k")),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("an unknown address prepares");
}

/// The idempotency contract: the same key returns the stored preparation (and the same browser
/// credential); the same key with a DIFFERENT request is a conflict.
#[tokio::test]
async fn a_replayed_key_returns_the_same_preparation_and_a_changed_one_conflicts() {
    let _queue = QUEUE.lock().await;
    let Some(pool) = pool().await else { return };
    let world = world("idem");
    let seller = unique("seller");
    let email = format!("{}@buyer.test", unique("b"));
    list_seller(&pool, &seller, HOLD_LANE_BLOCK, 1_000).await;

    let key = unique("k");
    let first = prepare::prepare(
        &pool,
        &world.deps,
        &bid_request(&seller, &email, 6_500, &key),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("quoted");
    assert!(!first.replayed);

    let again = prepare::prepare(
        &pool,
        &world.deps,
        &bid_request(&seller, &email, 6_500, &key),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("replayed");
    assert!(
        again.replayed,
        "the same request must replay, not re-prepare"
    );
    assert_eq!(
        again.checkout.id, first.checkout.id,
        "a replay must answer with the SAME checkout — a second row is a second payment"
    );
    assert_eq!(again.checkout.rail_ref, first.checkout.rail_ref);

    // A different amount under the same key is a conflict, not a silent second payment.
    let conflict = prepare::prepare(
        &pool,
        &world.deps,
        &bid_request(&seller, &email, 9_900, &key),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect_err("a changed request under a spent key must conflict");
    assert!(
        matches!(conflict, PrepareRefusal::Conflict(_)),
        "got: {conflict:?}"
    );
}

/// The activation SKU (D93): a platform charge that creates the account, captures the mandate, and
/// books Ever Now's own revenue — with no marketplace fee.
#[tokio::test]
async fn activation_books_platform_revenue_and_charges_no_fee() {
    let _queue = QUEUE.lock().await;
    let Some(pool) = pool().await else { return };
    let world = world("activate");
    let email = format!("{}@buyer.test", unique("b"));

    let key = unique("k");
    let prepared = prepare::prepare(
        &pool,
        &world.deps,
        &PrepareRequest {
            kind: Kind::Activation,
            seller: None,
            tag: None,
            market: None,
            locale: String::new(),
            handle: None,
            amount: None,
            email: Some(email.clone()),
            session: None,
            idempotency_key: key.clone(),
            accept: accept(),
            client_ip: None,
            engagement_ref: None,
            return_to: None,
        },
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("quoted");
    assert_eq!(
        prepared.checkout.fee,
        usd(0),
        "D93: no marketplace fee on Ever Now's own SKU"
    );
    assert_eq!(prepared.checkout.charged, prepared.checkout.amount);

    let payment = prepared.checkout.rail_ref.clone().expect("a payment");
    world
        .rail
        .settle_intent(&payment, FakeSettlement::Captured)
        .expect("exists");
    let outcome = deliver(&world, &pool, &unique("evt"), "capture_succeeded", &payment).await;
    assert!(outcome.starts_with("booked:"), "got: {outcome}");

    // The revenue is Ever Now's own, in its own account — not pooled with marketplace fees.
    let platform: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ledger_posting p
           JOIN ledger_entry e ON e.id = p.entry_id
           JOIN ledger_account a ON a.id = p.account_id
          WHERE a.key = 'revenue:ever_now:activation' AND e.reference LIKE $1",
    )
    .bind(format!("%{key}%"))
    .fetch_one(&pool)
    .await
    .expect("count");
    assert_eq!(
        platform, 1,
        "an activation must credit `revenue:ever_now:activation` exactly once"
    );

    // And the account is activated (D93), which is what stops a second one being sold.
    let mut conn = pool.acquire().await.expect("connection");
    let account =
        ever_now_auth::account_by_email(&mut conn, &ever_now_auth::normalise_email(&email))
            .await
            .expect("lookup")
            .expect("the payment created the account");
    assert!(
        ever_now_auth::activated_at(&mut conn, &account.id)
            .await
            .expect("read")
            .is_some(),
        "any first successful purchase activates the account (D93)"
    );
}

/// A stale legal version is refused before any payment is prepared: nobody may be bound to terms
/// the page did not show them (D81).
#[tokio::test]
async fn a_page_displaying_stale_terms_cannot_prepare_a_payment() {
    let _queue = QUEUE.lock().await;
    let Some(pool) = pool().await else { return };
    let world = world("terms");
    let seller = unique("seller");
    list_seller(&pool, &seller, HOLD_LANE_BLOCK, 1_000).await;

    let mut request = bid_request(
        &seller,
        &format!("{}@buyer.test", unique("b")),
        6_500,
        &unique("k"),
    );
    request.accept = Accept {
        tos: "1999-01-01".to_owned(),
        privacy: LEGAL_VERSIONS.privacy.to_owned(),
    };
    let refusal = prepare::prepare(&pool, &world.deps, &request, OffsetDateTime::now_utc())
        .await
        .expect("prepare")
        .expect_err("stale terms must be refused");
    assert!(
        matches!(refusal, PrepareRefusal::Invalid(_)),
        "got: {refusal:?}"
    );

    // The control: the current versions prepare. Otherwise "stale is refused" would be satisfied
    // by a checkout that refuses everything.
    request.accept = accept();
    prepare::prepare(&pool, &world.deps, &request, OffsetDateTime::now_utc())
        .await
        .expect("prepare")
        .expect("current terms prepare");
}

// ── the claim-flow integrity walls: reserved brand, confusables, the handle hold ───────────────

/// D97 §4 at the checkout intent: a handle confusable with one that already exists is refused, and
/// a genuinely distinct one is not. The refused name (`wren-hal1iday-…`, a digit `1` for the `l`)
/// folds to the same skeleton as a live `wren-halliday-…`; the control folds to nothing on the
/// table, so "confusables are refused" is not satisfied by a checkout that refuses every claim.
#[tokio::test]
async fn a_confusable_of_an_existing_handle_is_refused_and_a_distinct_one_is_not() {
    let _queue = QUEUE.lock().await;
    let Some(pool) = pool().await else { return };
    let world = world("confuse");
    let stem = unique_stem(); // six digits, identical on both sides so only l/1 differs
    let live = format!("wren-halliday-{stem}");
    let look_alike = format!("wren-hal1iday-{stem}");
    let distinct = format!("wren-barlow-{stem}");
    let tag = format!("rust-{stem}");

    // A real seller already holds the live handle.
    seed_handle(&pool, &format!("{}@buyer.test", unique("owner")), &live).await;

    // The confusable claim is refused before it can prepare a payment.
    let refusal = prepare::prepare(
        &pool,
        &world.deps,
        &claim_request(
            &tag,
            &look_alike,
            &format!("{}@buyer.test", unique("imp")),
            500,
            &unique("k"),
        ),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect_err("a confusable of a live handle must be refused");
    assert!(
        matches!(refusal, PrepareRefusal::Invalid(_)),
        "got: {refusal:?}"
    );

    // The control: a genuinely different handle on the same tag prepares fine. Without it the test
    // would pass for a wall that refuses every claim.
    prepare::prepare(
        &pool,
        &world.deps,
        &claim_request(
            &tag,
            &distinct,
            &format!("{}@buyer.test", unique("ok")),
            500,
            &unique("k"),
        ),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("a distinct handle prepares");
}

/// D84 categories 2-4 at the checkout intent: the brand (`evernow`) and a confusable of it (`evern0w`)
/// are refused as reserved, while an ordinary seller handle on the same board is not — the wall is
/// the brand's, not every name's.
#[tokio::test]
async fn the_brand_and_its_confusables_are_refused_at_the_claim_intent() {
    let _queue = QUEUE.lock().await;
    let Some(pool) = pool().await else { return };
    let world = world("brand");
    let stem = unique_stem();
    let tag = format!("rust-{stem}");

    for reserved in ["evernow", "evern0w"] {
        let refusal = prepare::prepare(
            &pool,
            &world.deps,
            &claim_request(
                &tag,
                reserved,
                &format!("{}@buyer.test", unique("b")),
                500,
                &unique("k"),
            ),
            OffsetDateTime::now_utc(),
        )
        .await
        .expect("prepare")
        .unwrap_err();
        assert!(
            matches!(refusal, PrepareRefusal::Invalid(_)),
            "`{reserved}` must be refused: {refusal:?}"
        );
    }

    // The control: an ordinary handle is claimable, so "the brand is reserved" is not a wall that
    // refuses everyone.
    prepare::prepare(
        &pool,
        &world.deps,
        &claim_request(
            &tag,
            &format!("wren-barlow-{stem}"),
            &format!("{}@buyer.test", unique("ok")),
            500,
            &unique("k"),
        ),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("an ordinary handle prepares");
}

/// The 15-minute handle hold (spec 007 US3), and the failure it closes: two pending claim intents
/// for ONE handle, both able to pay, the loser charged for a name they can never get.
///
/// A first guest's pending intent holds the handle; a second, unrelated guest is refused it while
/// the hold stands (409). Two controls: the SAME guest may still retry (the hold excludes their own
/// address), and once the window has passed the handle is free for the second guest — so the hold
/// is a hold, not a permanent lock.
#[tokio::test]
async fn a_pending_claim_holds_its_handle_against_a_second_guest_but_not_the_first() {
    let _queue = QUEUE.lock().await;
    let Some(pool) = pool().await else { return };
    let world = world("hold");
    let stem = unique_stem();
    let handle = format!("oskar-vestli-{stem}");
    let tag = format!("rust-{stem}");
    let first = format!("{}@buyer.test", unique("first"));
    let second = format!("{}@buyer.test", unique("second"));
    let now = OffsetDateTime::now_utc();

    // The first guest opens a checkout for the handle: it prepares, and holds the name.
    prepare::prepare(
        &pool,
        &world.deps,
        &claim_request(&tag, &handle, &first, 500, &unique("k")),
        now,
    )
    .await
    .expect("prepare")
    .expect("the first claim prepares and holds the handle");

    // A second, unrelated guest is refused the same handle while the hold stands.
    let refusal = prepare::prepare(
        &pool,
        &world.deps,
        &claim_request(&tag, &handle, &second, 500, &unique("k")),
        now,
    )
    .await
    .expect("prepare")
    .expect_err("a held handle refuses a second guest");
    match &refusal {
        PrepareRefusal::Conflict(why) => {
            assert!(why.contains("held"), "the message names the hold: {why}");
        }
        other => panic!("a held handle must be a 409 conflict, got: {other:?}"),
    }

    // Control 1 — the SAME guest may retry: the hold excludes their own address, so a fresh key
    // from the first guest still prepares (it is their handle to complete).
    prepare::prepare(
        &pool,
        &world.deps,
        &claim_request(&tag, &handle, &first, 500, &unique("k")),
        now,
    )
    .await
    .expect("prepare")
    .expect("the guest who placed the hold may still retry");

    // Control 2 — the hold expires: past the window, the second guest gets the handle. The clock is
    // an argument, so this asserts on the window rather than sleeping through it.
    prepare::prepare(
        &pool,
        &world.deps,
        &claim_request(&tag, &handle, &second, 500, &unique("k")),
        now + Duration::minutes(16),
    )
    .await
    .expect("prepare")
    .expect("once the hold has lapsed the handle is free again");
}

/// D90's sub-$5 refusals are quoted in MONEY, not raw minor units. The entry floor and the top-up
/// floor never read `500 minor units`; every buyer-facing surface says `$5.00`.
#[tokio::test]
async fn the_claim_floor_refusals_are_quoted_in_dollars() {
    use ever_now_plugin_ranks::{ClaimRequest, RankPolicy, day_of};
    let _queue = QUEUE.lock().await;
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let now = OffsetDateTime::now_utc();
    let stem = unique_stem();
    let seller = format!("wren-barlow-{stem}");
    let tag = format!("rust-{stem}");
    let policy = RankPolicy::defaults();

    // The entry floor (fresh board, standing == 0): a sub-$5 first claim is refused in dollars.
    let entry = ClaimRequest {
        seller: seller.clone(),
        payer: seller.clone(),
        tag: tag.clone(),
        locale: String::new(),
        market: "human".to_owned(),
        amount: usd(499),
        idempotency_key: unique("k"),
        rail_ref: None,
    };
    let refusal = quote::quote_claim(&mut conn, &entry, now, &policy)
        .await
        .expect("quote")
        .expect_err("a sub-$5 entry is refused");
    let quote::QuoteRefusal::Rejected(message) = refusal else {
        panic!("expected a rejection, got: {refusal:?}");
    };
    assert!(
        message.contains("$5.00") && !message.contains("minor units"),
        "the entry floor must read as money, not raw units: {message}"
    );

    // The top-up floor (standing board, standing > 0): seed a claim so the board stands, then a
    // sub-$5 climb is refused — and it, too, reads in dollars.
    sqlx::query(
        "INSERT INTO p_ranks.claim (seller, tag, locale, market, day, amount_minor, currency)
         VALUES ($1, $2, '', 'human', $3, 1000, 'USD')",
    )
    .bind(&seller)
    .bind(&tag)
    .bind(day_of(now))
    .execute(&mut *conn)
    .await
    .expect("seed a standing claim");

    let top_up = ClaimRequest {
        amount: usd(499),
        idempotency_key: unique("k"),
        ..entry
    };
    let refusal = quote::quote_claim(&mut conn, &top_up, now, &policy)
        .await
        .expect("quote")
        .expect_err("a sub-$5 top-up is refused");
    let quote::QuoteRefusal::Rejected(message) = refusal else {
        panic!("expected a rejection, got: {refusal:?}");
    };
    assert!(
        message.contains("standing claim") && message.contains("$5.00"),
        "the top-up floor must read as money, not `500 minor units`: {message}"
    );
    assert!(
        !message.contains("minor units"),
        "no surface should leak the raw unit count: {message}"
    );
}

/// FR-040's first input survives the journey from the rail's answer to the storage half.
///
/// # What this covers that nothing else can
///
/// The card's identity is carried by hand across three crates — the rail reports it on `Inspected`,
/// the booking hands it to `remember_payer`, the backend writes it beside the instrument. The store
/// that writes it has its own tests and the rail that reads it has its own; what neither can see is
/// the hop between them. A field that is threaded but silently dropped at any link looks exactly
/// like a field that was never populated, and the symptom — a linkage check that finds nothing —
/// is the same symptom as "these really are strangers". That is the shape of a defence that is
/// present in the code and absent in effect.
///
/// # Why the fake rail has to be TOLD the card
///
/// `set_card_identity` is deliberate rather than automatic. If the fake invented an identity per
/// payment, every pair of payments would be distinct by construction, and a linkage test would pass
/// by never finding a link. The test says which card was used, exactly as Stripe would.
#[tokio::test]
async fn the_card_behind_a_payment_reaches_the_backend() {
    let _queue = QUEUE.lock().await;
    let Some(pool) = pool().await else { return };
    let world = world("card");
    let seller = unique("seller");
    list_seller(&pool, &seller, CAPTURE_LANE_BLOCK, 1_000).await;

    // The buyer whose card the rail names.
    let named_email = format!("{}@buyer.test", unique("named"));
    let named = prepare::prepare(
        &pool,
        &world.deps,
        &bid_request(&seller, &named_email, 5_000, &unique("k")),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("quoted");
    let named_payment = named.checkout.rail_ref.clone().expect("a prepared payment");
    let card = format!("fp_{}", unique("card"));
    assert!(
        world.rail.set_card_identity(&named_payment, &card),
        "the rail must know the payment this test is about to settle"
    );
    world
        .rail
        .settle_intent(&named_payment, FakeSettlement::Captured)
        .expect("the payment exists");
    let outcome = deliver(
        &world,
        &pool,
        &unique("evt"),
        "capture_succeeded",
        &named_payment,
    )
    .await;
    assert!(outcome.starts_with("booked:"), "got: {outcome}");

    let named_account = account_id(&pool, &named_email).await;
    let (instrument, identity) = world
        .backend
        .instrument_of(
            &world.scope.platform_entity,
            ever_now_checkout::backend::PayerIdentity::Account(&named_account),
        )
        .expect("the booking must remember the instrument it was paid with");
    assert_eq!(
        identity.as_deref(),
        Some(card.as_str()),
        "the card the rail reported must be the card the storage half was handed — anything else \
         means the value was dropped somewhere between `Inspected` and `remember_payer`"
    );
    assert_ne!(
        instrument, card,
        "the instrument reference and the card's identity are different things, and a test that \
         passed because they were the same string would prove nothing about either"
    );

    // The control: a second buyer, everything else identical, whose card the rail does NOT name.
    // Its instrument is remembered and its identity is absent — so the assertion above is about
    // the value travelling, and not about the backend filling the field from anything it has.
    let blind_email = format!("{}@buyer.test", unique("blind"));
    let blind = prepare::prepare(
        &pool,
        &world.deps,
        &bid_request(&seller, &blind_email, 5_500, &unique("k")),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("quoted");
    let blind_payment = blind.checkout.rail_ref.clone().expect("a prepared payment");
    world
        .rail
        .settle_intent(&blind_payment, FakeSettlement::Captured)
        .expect("the payment exists");
    let outcome = deliver(
        &world,
        &pool,
        &unique("evt"),
        "capture_succeeded",
        &blind_payment,
    )
    .await;
    assert!(outcome.starts_with("booked:"), "got: {outcome}");

    let blind_account = account_id(&pool, &blind_email).await;
    let (_, blind_identity) = world
        .backend
        .instrument_of(
            &world.scope.platform_entity,
            ever_now_checkout::backend::PayerIdentity::Account(&blind_account),
        )
        .expect("the instrument is remembered even when the card is not named");
    assert_eq!(
        blind_identity, None,
        "an unnamed card must stay unnamed: UNKNOWN is not the same claim as 'a different card', \
         and a linkage rule that confuses them grants board credit for missing evidence"
    );
}

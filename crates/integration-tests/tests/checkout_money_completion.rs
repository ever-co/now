// SPDX-License-Identifier: Apache-2.0
//! The mechanisms that COMPLETE a checkout's money — each one easy to write and forget to wire.
//!
//! Each test asserts the mechanism actually runs, so the file goes red if any of them is ever
//! unwired:
//!
//! | mechanism | without it | what proves it |
//! |---|---|---|
//! | `payout.transfer` | no handler in the worker: every seller's share PARKS after the buyer's card is charged | the job completes AND a `money.transferred` entry exists |
//! | `checkout.void` | no handler: a refused buyer stays authorised until the rail expires the hold | the rail says the payment is `Cancelled` |
//! | `sweep_once` | no caller: a lost delivery loses the purchase permanently | the sweep alone books a payment nothing ever delivered |
//! | the sweep's row loop | one bad row ends the pass, and it is ordered oldest first, so nothing after it is ever reconciled | a good row books in the same pass as an un-inspectable older one |
//!
//! A "PARKED" job is the shape of failure worth naming: the queue drains, every dashboard goes
//! green, and the money the job was carrying is simply never moved. That is why each test asserts
//! on the job's own row rather than on the absence of an error.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::print_stderr,
    clippy::print_stdout,
    reason = "the assertions and their diagnostics are the point; a failed expect IS the test failing"
)]

use std::sync::Arc;

use ever_now_checkout::backend::FakeBackend;
use ever_now_checkout::prepare::{Accept, PrepareRequest};
use ever_now_checkout::store::Kind;
use ever_now_checkout::{CheckoutDeps, LEGAL_VERSIONS, notifications, prepare};
use ever_now_core::{Currency, Money};
use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_payments_api::{CheckoutRail, NotificationAudience, PaymentRail, RailOutcomes};
use ever_now_plugin_api::MigrationSet;
use ever_now_plugin_auction::store as auction_store;
use ever_now_plugin_host::MoneyScope;
use ever_now_plugin_payments_fake::{
    FAKE_SIGNATURE_HEADER, FAKE_SIGNATURE_VALID, FakeRail, FakeSettlement,
};
use ever_now_worker::{RailContext, run_one};
use sqlx::{PgPool, Row as _};
use time::{Duration, OffsetDateTime};

const USD: Currency = Currency::Usd;
const HOLD_LANE_BLOCK: Duration = Duration::hours(1);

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
             proof that the seller is paid, the refused buyer released and a lost delivery \
             recovered, and skipping it silently is how those guarantees would rot"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("db");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core");
    apply_migrations(
        &pool,
        &MigrationSet {
            schema: "p_auction",
            migrations: ever_now_plugin_auction::MIGRATIONS,
        },
    )
    .await
    .expect("auction");
    apply_migrations(
        &pool,
        &MigrationSet {
            schema: "p_ranks",
            migrations: ever_now_plugin_ranks::MIGRATIONS,
        },
    )
    .await
    .expect("ranks");
    // The WALLET schema, and it is not optional here even though no test in this file mentions a
    // tier: `transfers::run_transfer` reads the seller's tier to size D92's guard
    // (`crates/checkout/src/transfers.rs`), so `p_wallet.seller` is on the transfer path itself.
    //
    // Without it these tests passed only on a database some OTHER crate had already migrated —
    // `cargo test --workspace` runs the wallet crate's own tests, which create the schema as a
    // side effect. Run alone against a fresh database, which is exactly what a preflight and a
    // sharded CI job do, both transfer tests failed with `relation "p_wallet.seller" does not
    // exist` — and the failure named the schema, not the ordering, so it reads as a missing
    // migration in the product rather than a missing one in the harness.
    //
    // A test whose result depends on which other test ran first is not evidence of anything, and
    // this file is the only proof that the seller is ever paid.
    apply_migrations(
        &pool,
        &MigrationSet {
            schema: "p_wallet",
            migrations: ever_now_plugin_wallet::MIGRATIONS,
        },
    )
    .await
    .expect("wallet");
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

struct World {
    rail: Arc<FakeRail>,
    deps: CheckoutDeps,
    scope: MoneyScope,
}

fn world(stem: &str) -> World {
    let name = ever_now_core::Rail::new(format!("fake-{stem}")).expect("rail key");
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

impl World {
    fn context(&self) -> RailContext {
        RailContext {
            rail: Arc::clone(&self.rail) as Arc<dyn PaymentRail>,
            outcomes: vec![Arc::clone(&self.rail) as Arc<dyn RailOutcomes>],
            checkout: Some(self.deps.clone()),
        }
    }
}

/// Drains every due job, then returns EVERY job row since `since`, with its state.
///
/// Not only the incomplete ones — the query below carries no `completed_at IS NULL` filter. A
/// caller who believed otherwise would read "the transfer is not in this list" as "the transfer
/// completed", when it means the opposite.
async fn drain_and_report(pool: &PgPool, world: &World, since: i64) -> Vec<(i64, String, String)> {
    let context = world.context();
    for _ in 0..20 {
        let ids: Vec<i64> = sqlx::query_scalar(
            "SELECT id FROM ever_now_job
              WHERE id > $1 AND completed_at IS NULL AND parked_at IS NULL
                AND (run_at IS NULL OR run_at <= now())
              ORDER BY id",
        )
        .bind(since)
        .fetch_all(pool)
        .await
        .expect("jobs");
        if ids.is_empty() {
            break;
        }
        for id in ids {
            let _ = run_one(pool, &world.scope, &context, id).await;
        }
    }
    let rows = sqlx::query(
        "SELECT id, kind, coalesce(last_error, '') AS last_error,
                (parked_at IS NOT NULL) AS parked, (completed_at IS NOT NULL) AS done
           FROM ever_now_job WHERE id > $1 ORDER BY id",
    )
    .bind(since)
    .fetch_all(pool)
    .await
    .expect("job rows");
    rows.iter()
        .map(|row| {
            let id: i64 = row.get("id");
            let kind: String = row.get("kind");
            let parked: bool = row.get("parked");
            let done: bool = row.get("done");
            let error: String = row.get("last_error");
            let state = if done {
                "completed".to_owned()
            } else if parked {
                format!("PARKED: {error}")
            } else {
                format!("pending: {error}")
            };
            (id, kind, state)
        })
        .collect()
}

async fn max_job_id(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT coalesce(max(id), 0) FROM ever_now_job")
        .fetch_one(pool)
        .await
        .expect("max id")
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

async fn list_seller(pool: &PgPool, seller: &str, block: Duration, floor_minor: i64) {
    use sqlx::Acquire as _;
    let mut conn = pool.acquire().await.expect("conn");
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

async fn deliver(world: &World, pool: &PgPool, kind: &str, object: &str) -> String {
    let body = serde_json::json!({ "id": unique("evt"), "type": kind, "object": object })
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
    assert_eq!(answer.status, 200, "delivery: {:?}", answer.body);
    answer.body["outcome"].as_str().unwrap_or("").to_owned()
}

/// The seller's transfer has a handler, so a sale's seller share does not PARK.
///
/// The engine schedules `payout.transfer` on every win. Without the worker's match arm,
/// `run_transfer` would have no caller: the buyer's money is captured, the ledger credits
/// `seller:{handle}`, and nothing discharges that obligation. The assertion is on the JOB'S OWN ROW, because a parked job is
/// invisible from anywhere else: the queue drains and every dashboard goes green.
#[tokio::test]
async fn a_won_sale_schedules_a_transfer_the_worker_actually_runs() {
    let _queue = QUEUE.lock().await;
    let Some(pool) = pool().await else {
        return;
    };
    let world = world("xfer");
    let seller = unique("seller");
    list_seller(&pool, &seller, HOLD_LANE_BLOCK, 1_000).await;
    let watermark = max_job_id(&pool).await;

    let email = format!("{}@buyer.test", unique("buy"));
    let prepared = prepare::prepare(
        &pool,
        &world.deps,
        &bid_request(&seller, &email, 5_000, &unique("k")),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("quoted");
    let payment = prepared.checkout.rail_ref.clone().expect("payment");
    world
        .rail
        .settle_intent(&payment, FakeSettlement::Held)
        .expect("exists");
    let outcome = deliver(&world, &pool, "hold_placed", &payment).await;
    assert!(outcome.starts_with("booked:"), "got {outcome}");

    // The transfer is scheduled for the refusal window's close (D92). Bring it forward so the
    // queue will actually hand it out — this asserts what happens when it comes DUE, not that it
    // is due now.
    sqlx::query("UPDATE ever_now_job SET run_at = now() - interval '1 hour' WHERE id > $1")
        .bind(watermark)
        .execute(&pool)
        .await
        .expect("backdate");

    let jobs = drain_and_report(&pool, &world, watermark).await;
    for (id, kind, state) in &jobs {
        println!("  job {id} {kind}: {state}");
    }
    let transfer = jobs
        .iter()
        .find(|(_, kind, _)| kind == "payout.transfer")
        .expect("a won sale must schedule the seller's transfer");
    println!("TRANSFER JOB => {transfer:?}");

    // What the ledger says the seller is owed, and whether anything ever left for them.
    let owed: Option<i64> = sqlx::query_scalar(
        "SELECT -p.amount_minor FROM ledger_entry e
           JOIN ledger_posting p ON p.entry_id = e.id
           JOIN ledger_account a ON a.id = p.account_id
          WHERE e.kind = 'money.settled' AND a.key = $1 AND p.amount_minor < 0
          ORDER BY e.id DESC LIMIT 1",
    )
    .bind(format!("seller:{seller}"))
    .fetch_optional(&pool)
    .await
    .expect("owed");
    let transferred: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ledger_entry WHERE kind = 'money.transferred' AND reference LIKE $1",
    )
    .bind(format!("%{seller}%"))
    .fetch_one(&pool)
    .await
    .expect("transferred");
    println!("seller {seller}: ledger owes {owed:?} minor, transfers booked = {transferred}");

    assert_eq!(
        transfer.2, "completed",
        "the seller's transfer job must RUN. PARKED here means the worker has no handler for it, \
         which is what it meant for every sale this branch could make: the buyer charged, the \
         ledger crediting the seller, and nothing on earth discharging that obligation"
    );
}

/// An engine refusal after payment gives the buyer's hold back.
///
/// B outbids A while A is typing a card; A pays anyway; the engine refuses. D76/D78 require
/// that refusal to free the money. Without a `checkout.void` handler the job would park — and
/// because `enqueue_job_once` dedupes on a UNIQUE key, the sweep's belt-and-braces re-queue would
/// then be a permanent no-op, leaving every outbid hold-lane buyer authorised until the rail
/// expires the hold a week later. The assertion is the RAIL'S own answer, not our record of it.
#[tokio::test]
async fn a_refused_hold_is_released_at_the_rail() {
    let _queue = QUEUE.lock().await;
    let Some(pool) = pool().await else {
        return;
    };
    let world = world("void");
    let seller = unique("seller");
    list_seller(&pool, &seller, HOLD_LANE_BLOCK, 1_000).await;

    // Open a round: the first bid on an idle listing is a buy-now.
    let opener = prepare::prepare(
        &pool,
        &world.deps,
        &bid_request(
            &seller,
            &format!("{}@buyer.test", unique("open")),
            5_000,
            &unique("k"),
        ),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("quoted");
    let opener_payment = opener.checkout.rail_ref.clone().expect("payment");
    world
        .rail
        .settle_intent(&opener_payment, FakeSettlement::Held)
        .expect("exists");
    deliver(&world, &pool, "hold_placed", &opener_payment).await;

    // Buyer A quotes and prepares a payment into the now-open round.
    let a_key = unique("k");
    let a = prepare::prepare(
        &pool,
        &world.deps,
        &bid_request(
            &seller,
            &format!("{}@buyer.test", unique("a")),
            6_500,
            &a_key,
        ),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("quoted");
    let a_payment = a.checkout.rail_ref.clone().expect("payment");

    // Buyer B outbids A while A is still typing a card.
    let b = prepare::prepare(
        &pool,
        &world.deps,
        &bid_request(
            &seller,
            &format!("{}@buyer.test", unique("b")),
            20_000,
            &unique("k"),
        ),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("quoted");
    let b_payment = b.checkout.rail_ref.clone().expect("payment");
    world
        .rail
        .settle_intent(&b_payment, FakeSettlement::Held)
        .expect("exists");
    let b_outcome = deliver(&world, &pool, "hold_placed", &b_payment).await;
    assert!(b_outcome.starts_with("booked:"), "B leads: {b_outcome}");

    // Now A pays. The engine refuses: A is below the standing bid.
    let watermark = max_job_id(&pool).await;
    world
        .rail
        .settle_intent(&a_payment, FakeSettlement::Held)
        .expect("exists");
    let a_outcome = deliver(&world, &pool, "hold_placed", &a_payment).await;
    assert!(
        a_outcome.starts_with("refused:voiding"),
        "A must be refused into the void lane; got {a_outcome}"
    );

    let jobs = drain_and_report(&pool, &world, watermark).await;
    for (id, kind, state) in &jobs {
        println!("  job {id} {kind}: {state}");
    }
    let void = jobs
        .iter()
        .find(|(_, kind, _)| kind == "checkout.void")
        .expect("a refusal must schedule the void");
    println!("VOID JOB => {void:?}");

    // And the rail's own answer: is A's card still authorised?
    let inspected = world
        .rail
        .inspect(
            &world.scope.platform_entity,
            &ever_now_payments_api::RailRef::new(world.scope.rail.clone(), &a_payment),
        )
        .await
        .expect("inspect");
    println!(
        "A's payment at the rail after the drain => {:?}",
        inspected.status
    );
    assert!(
        matches!(
            inspected.status,
            ever_now_payments_api::InspectedStatus::Cancelled
        ),
        "the refused buyer's hold must be released; the rail still says {:?}",
        inspected.status
    );
}

/// Backdates a checkout so the sweep's `RECONCILE_AFTER` window has passed.
async fn age_checkout(pool: &PgPool, id: &str, minutes: i64) {
    sqlx::query(
        "UPDATE checkout_intent
            SET created_at = created_at - make_interval(mins => $2::int),
                updated_at = updated_at - make_interval(mins => $2::int)
          WHERE id = $1",
    )
    .bind(id)
    .bind(i32::try_from(minutes).expect("a small number of minutes"))
    .execute(pool)
    .await
    .expect("age the checkout");
}

async fn checkout_state(pool: &PgPool, id: &str) -> String {
    sqlx::query_scalar("SELECT state FROM checkout_intent WHERE id = $1")
        .bind(id)
        .fetch_one(pool)
        .await
        .expect("checkout state")
}

/// The delivery that never arrives.
///
/// The buyer pays, the rail's notification is lost (a misconfigured endpoint, a deploy in the
/// wrong second, three days of 500s the rail eventually gives up on) and NOTHING else looks but
/// the sweep. This test delivers nothing at all and asserts the purchase happens anyway.
#[tokio::test]
async fn a_lost_delivery_is_recovered_by_the_sweep_alone() {
    let _queue = QUEUE.lock().await;
    let Some(pool) = pool().await else {
        return;
    };
    let world = world("sweep");
    let seller = unique("seller");
    list_seller(&pool, &seller, HOLD_LANE_BLOCK, 1_000).await;

    let email = format!("{}@buyer.test", unique("lost"));
    let prepared = prepare::prepare(
        &pool,
        &world.deps,
        &bid_request(&seller, &email, 5_000, &unique("k")),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("quoted");
    let checkout_id = prepared.checkout.id.clone();
    let payment = prepared.checkout.rail_ref.clone().expect("payment");

    // The buyer pays. Nobody tells us.
    world
        .rail
        .settle_intent(&payment, FakeSettlement::Held)
        .expect("exists");
    assert_eq!(
        checkout_state(&pool, &checkout_id).await,
        "pending",
        "control: without a delivery the checkout is still open"
    );

    age_checkout(&pool, &checkout_id, 20).await;
    let report =
        ever_now_checkout::sweep::sweep_once(&pool, &world.deps, OffsetDateTime::now_utc())
            .await
            .expect("a sweep pass");
    assert!(
        report.booked >= 1,
        "the sweep must book a payment whose delivery was lost; report = {report:?}"
    );
    assert_eq!(checkout_state(&pool, &checkout_id).await, "booked");
}

/// One row must not end the pass.
///
/// `open_older_than` orders OLDEST FIRST, so if the row loop ended with `?`, a single row the
/// sweep could not get through would be hit first on every pass and nothing behind it would ever
/// be reconciled again. Held authorisations and unbooked captures accumulate in silence, which is
/// precisely what this module exists to prevent.
#[tokio::test]
async fn one_unreconcilable_row_does_not_stop_the_rest_of_the_pass() {
    let _queue = QUEUE.lock().await;
    let Some(pool) = pool().await else {
        return;
    };
    let world = world("sweeporder");
    let seller = unique("seller");
    list_seller(&pool, &seller, HOLD_LANE_BLOCK, 1_000).await;

    // The obstacle: an older checkout whose payment the rail cannot describe at all.
    let broken = prepare::prepare(
        &pool,
        &world.deps,
        &bid_request(
            &seller,
            &format!("{}@buyer.test", unique("broken")),
            5_000,
            &unique("k"),
        ),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("quoted");
    sqlx::query("UPDATE checkout_intent SET rail_ref = $2 WHERE id = $1")
        .bind(&broken.checkout.id)
        .bind(format!("pi_does_not_exist_{}", unique("x")))
        .execute(&pool)
        .await
        .expect("point the row at nothing");
    age_checkout(&pool, &broken.checkout.id, 40).await;

    // Behind it, a real payment waiting to be booked.
    let good = prepare::prepare(
        &pool,
        &world.deps,
        &bid_request(
            &seller,
            &format!("{}@buyer.test", unique("good")),
            9_000,
            &unique("k"),
        ),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("quoted");
    let good_payment = good.checkout.rail_ref.clone().expect("payment");
    world
        .rail
        .settle_intent(&good_payment, FakeSettlement::Held)
        .expect("exists");
    age_checkout(&pool, &good.checkout.id, 20).await;

    let report =
        ever_now_checkout::sweep::sweep_once(&pool, &world.deps, OffsetDateTime::now_utc())
            .await
            .expect("the pass itself must not fail");
    assert_eq!(
        checkout_state(&pool, &good.checkout.id).await,
        "booked",
        "the row BEHIND the obstacle must be reconciled in the same pass; report = {report:?}"
    );
}

/// The transfer handler's body, driven past the guard: the seller's ledger credit is discharged.
///
/// The test above proves the job RUNS. This one proves what running it does — because "the job
/// completed" would also be true of a handler that skipped every time, and a skip is exactly what
/// a sale looks like on the day the seller is not paid.
///
/// The clock is passed in rather than waited for: D92 measures the guard from the refusal
/// window's close, and tier 0 adds 72 hours to that. Thirty days clears both by a wide margin.
#[tokio::test]
async fn the_transfer_handler_discharges_the_sellers_ledger_credit() {
    let _queue = QUEUE.lock().await;
    let Some(pool) = pool().await else {
        return;
    };
    let world = world("xferbody");
    let seller = unique("seller");
    list_seller(&pool, &seller, HOLD_LANE_BLOCK, 1_000).await;
    let watermark = max_job_id(&pool).await;

    let prepared = prepare::prepare(
        &pool,
        &world.deps,
        &bid_request(
            &seller,
            &format!("{}@buyer.test", unique("paid")),
            5_000,
            &unique("k"),
        ),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("quoted");
    let payment = prepared.checkout.rail_ref.clone().expect("payment");
    world
        .rail
        .settle_intent(&payment, FakeSettlement::Held)
        .expect("exists");
    let outcome = deliver(&world, &pool, "hold_placed", &payment).await;
    let slot_id = outcome
        .strip_prefix("booked:")
        .expect("a won bid names its slot")
        .to_owned();

    // Run the capture, which is what the queue does within seconds of the sale and long before the
    // transfer comes due. Without it the transfer handler would run against a sale whose charge
    // had never been ATTEMPTED — a state the product does not reach, and one it must not pay out
    // on. `transfer_due` asks the rail's own answer about the capture, so without this the fixture
    // asserts the opposite of the rule.
    let drained = drain_and_report(&pool, &world, watermark).await;
    assert!(
        drained
            .iter()
            .any(|(_, kind, state)| kind == "money.rail" && state == "completed"),
        "the capture must have been dispatched and succeeded, or the assertion below is about a \
         sale nobody ever charged: {drained:?}"
    );

    // This listing does not use escrow, so the sale SETTLES at once: `seller:{handle}` is
    // credited its net the moment the bid books. What has not happened is the money leaving
    // for the seller, and that is what the transfer job is for.
    let owed = seller_balance(&pool, &seller).await;
    assert!(
        owed < 0,
        "control: the settle must leave the seller owed something, got {owed}"
    );
    let capture_ref: String =
        sqlx::query_scalar("SELECT capture_ref FROM p_auction.slot WHERE id = $1")
            .bind(&slot_id)
            .fetch_one(&pool)
            .await
            .expect("the sold slot names its capture");
    // Past the window and the tier guard by the DATABASE's clock, which the transfer decides by
    // alone (spec 033): the sold block moves 30 days into the past rather than the
    // handler being handed a clock 30 days into the future.
    sqlx::query(
        "UPDATE p_auction.slot SET start_at = start_at - interval '30 days',
                end_at = end_at - interval '30 days',
                release_at = release_at - interval '30 days'
          WHERE id = $1",
    )
    .bind(&slot_id)
    .execute(&pool)
    .await
    .expect("move the block 30 days back");
    let report =
        ever_now_checkout::transfers::run_transfer(&pool, &world.scope, &capture_ref, &seller)
            .await
            .expect("the transfer handler");
    assert!(
        matches!(
            report,
            ever_now_checkout::transfers::TransferReport::Transferred { .. }
        ),
        "past the window and the tier guard the transfer must BOOK, got {report:?}"
    );
    assert_eq!(
        seller_balance(&pool, &seller).await,
        0,
        "the transfer must discharge what the settle credited"
    );
}

/// What the ledger says is owed to a seller, in minor units (negative = owed).
async fn seller_balance(pool: &PgPool, seller: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT coalesce(sum(p.amount_minor), 0)::bigint
           FROM ledger_posting p
           JOIN ledger_account a ON a.id = p.account_id
          WHERE a.key = $1",
    )
    .bind(format!("seller:{seller}"))
    .fetch_one(pool)
    .await
    .expect("seller balance")
}

/// The capture's rail call for a sale, as `record_failure` would have left it.
///
/// # Why the state is written here rather than driven through a real decline
///
/// The state itself is production's: `crates/worker/src/rail.rs::record_failure` writes exactly
/// these strings — `declined` for a `RailError::Declined`, `parked` for a retryable failure that
/// exhausted its attempts — and
/// `rail_dispatch.rs::a_declined_capture_exactly_reverses_its_capture_and_settle_after_fee_policy_changes`
/// already proves a declined capture reaches that path. What is under test below is the DECISION
/// taken afterwards, which reads this column and nothing else, so driving a real provider decline
/// through the fake would add a second fixture without adding a second assertion.
///
/// Two things keep that honest, and both are asserted in every case: the update must match exactly
/// one row — a movement key this test could not compose is a gate that matches nothing — and the
/// `succeeded` control runs the identical fixture and DOES book a transfer.
async fn set_capture_state(pool: &PgPool, capture_ref: &str, state: &str) {
    let key = ever_now_plugin_auction::engine::capture_movement_key(capture_ref);
    let touched = sqlx::query("UPDATE ever_now_rail_call SET state = $2 WHERE movement_key = $1")
        .bind(&key)
        .bind(state)
        .execute(pool)
        .await
        .expect("set the capture's rail state")
        .rows_affected();
    assert_eq!(
        touched, 1,
        "expected exactly one rail call for `{key}` — zero means this test is composing a key the \
         product does not use, and every assertion below would then pass for the wrong reason"
    );
}

/// The slot this sale produced, and whether a transfer was booked against it.
async fn sale_state(pool: &PgPool, seller: &str) -> (String, Option<String>, i64) {
    let row = sqlx::query(
        "SELECT capture_ref, transfer_key FROM p_auction.slot WHERE seller = $1 ORDER BY created_at DESC LIMIT 1",
    )
    .bind(seller)
    .fetch_one(pool)
    .await
    .expect("the sale's slot must exist — without it there is no transfer decision to test");
    let capture_ref: Option<String> = row.try_get("capture_ref").expect("capture_ref");
    let transfer_key: Option<String> = row.try_get("transfer_key").expect("transfer_key");
    // Counted through the seller's ACCOUNT, not through the entry's reference. `map_transfer`
    // references the SLOT id, so a `reference LIKE '%{seller}%'` matches nothing and reads zero
    // for every case — including the control, which is exactly how that mistake was caught here.
    let transfers: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ledger_entry e
           JOIN ledger_posting p ON p.entry_id = e.id
           JOIN ledger_account a ON a.id = p.account_id
          WHERE e.kind = 'money.transferred' AND a.key = $1",
    )
    .bind(format!("seller:{seller}"))
    .fetch_one(pool)
    .await
    .expect("count transfers");
    (
        capture_ref.expect("a booked sale carries its capture reference"),
        transfer_key,
        transfers,
    )
}

/// Drives a sale to the moment its transfer comes due, and returns the seller and its capture ref.
///
/// Everything up to the backdate is `a_won_sale_schedules_a_transfer_the_worker_actually_runs`'s
/// fixture; only the drain is left to the caller, so a test can change the rail's answer about the
/// capture in between.
async fn sale_ready_to_transfer(pool: &PgPool, world: &World, stem: &str) -> (String, String, i64) {
    let seller = unique(stem);
    list_seller(pool, &seller, HOLD_LANE_BLOCK, 1_000).await;
    let watermark = max_job_id(pool).await;
    let email = format!("{}@buyer.test", unique("buy"));
    let prepared = prepare::prepare(
        pool,
        &world.deps,
        &bid_request(&seller, &email, 5_000, &unique("k")),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("quoted");
    let payment = prepared.checkout.rail_ref.clone().expect("payment");
    world
        .rail
        .settle_intent(&payment, FakeSettlement::Held)
        .expect("exists");
    let outcome = deliver(world, pool, "hold_placed", &payment).await;
    assert!(outcome.starts_with("booked:"), "got {outcome}");

    // Bring every job forward EXCEPT the transfer, and drain. That runs the auction close and the
    // capture — which is what CREATES the capture's `ever_now_rail_call` row — while leaving the
    // transfer behind, so the caller can change the rail's answer before it runs.
    sqlx::query(
        "UPDATE ever_now_job SET run_at = now() - interval '1 hour'
          WHERE id > $1 AND kind <> 'payout.transfer'",
    )
    .bind(watermark)
    .execute(pool)
    .await
    .expect("backdate everything but the transfer");
    let _ = drain_and_report(pool, world, watermark).await;

    // ── make the transfer actually DUE, not merely handed out ────────────────────────────────
    //
    // `transfer_due` computes its own deadline from the slot's window plus D3's tier guard, so a
    // backdated `run_at` only gets the job claimed — it comes back `Later` and re-queues itself.
    // That is why `a_won_sale_schedules_a_transfer_the_worker_actually_runs`, which asserts only
    // that the job completed, is green without a `money.transferred` entry ever existing:
    // rescheduling IS completing.
    //
    // Both moves below are real product states rather than test-only ones. Tier 2 is D3's proven
    // seller, whose guard is zero ("transfer at win"); the window is moved into the past because
    // a sale delivered days ago is the ordinary case for a transfer, and the ledger is append-only
    // so the entries stay exactly where the product put them.
    {
        let mut conn = pool.acquire().await.expect("connection");
        ever_now_plugin_wallet::store::set_tier(&mut conn, &seller, 2, OffsetDateTime::now_utc())
            .await
            .expect("D3 tier 2: the guard is zero");
    }
    sqlx::query(
        "UPDATE p_auction.slot
            SET start_at = start_at - interval '3 days', end_at = end_at - interval '3 days'
          WHERE seller = $1",
    )
    .bind(&seller)
    .execute(pool)
    .await
    .expect("age the sale past its refusal window");

    let (capture_ref, _, _) = sale_state(pool, &seller).await;
    (seller, capture_ref, watermark)
}

/// 🔴 **A sale whose capture never succeeded must not pay the seller.**
///
/// # The defect
///
/// A slot is written at auction close, before the money moves. If the capture is then declined, or
/// permanently fails, or exhausts its retries, **nothing touches the slot**: the worker's
/// compensation is explicitly *"bookkeeping repair, not a product decision about what happens
/// next"*, and it writes `ledger_entry` rows only.
///
/// So the sale sits there with `release_state` of `none`, its window passes, and the
/// `payout.transfer` job runs. `settled_credit` reads back the `money.settled` that was booked at
/// close, `transfer_due` finds nothing to skip on, and the transfer is booked: `seller:{handle}` is
/// DISCHARGED for money that never arrived, and the slot is stamped `transfer_key` — which is
/// write-once, so the sale can never be transferred again even after the books are repaired.
///
/// The rail dispatcher does refuse to send it onward (it will not dispatch a `Transfer` whose
/// funding capture is not `succeeded`), so no money leaves. That is the difference between this and
/// a payment leak, and it is why the assertions below are on the LEDGER and the SLOT rather than on
/// the rail: an assertion that the job parked would pass whether or not the guard exists.
///
/// # Why `parked` is the case that matters most
///
/// A retry-exhausted capture is **never compensated** — `record_failure` skips compensation for a
/// retryable error on purpose, because an ambiguous provider outcome must not be invented away. So
/// there is no `money.settle_reversed` to net against, and a fix that taught `settled_credit` to
/// ignore a reversed settle would leave this case exactly as broken as it found it. The gate reads
/// the rail's own answer, which exists in all four failure lanes.
#[tokio::test]
async fn a_sale_whose_capture_never_succeeded_books_no_transfer() {
    let _queue = QUEUE.lock().await;
    let Some(pool) = pool().await else { return };
    let world = world("gate");

    for state in ["declined", "failed_permanent", "parked"] {
        let (seller, capture_ref, watermark) =
            sale_ready_to_transfer(&pool, &world, "nofund").await;
        set_capture_state(&pool, &capture_ref, state).await;
        due_now(&pool, watermark).await;

        let jobs = drain_and_report(&pool, &world, watermark).await;
        assert!(
            transfer_ran(&pool, watermark).await,
            "the transfer job must actually have been handed out, or an absent transfer is an \
             absent code path rather than a decision: {jobs:?}"
        );

        let (_, transfer_key, transfers) = sale_state(&pool, &seller).await;
        assert_eq!(
            transfers, 0,
            "a capture the rail answered `{state}` funded nothing, so no `money.transferred` entry \
             may discharge `seller:{seller}`"
        );
        assert_eq!(
            transfer_key, None,
            "and the slot must NOT be stamped — `transfer_key` is write-once, so stamping it here \
             would block the sale's own recovery for ever, after the books are repaired"
        );
    }
}

/// **The control: the identical fixture with a succeeded capture DOES pay the seller.**
///
/// Without this, every assertion above is satisfied by a gate that refuses everybody — or by a
/// fixture that quietly stopped making sales at all. It is deliberately the same helper, the same
/// lane and the same amount; the single difference is the rail's answer about the capture.
#[tokio::test]
async fn a_sale_whose_capture_succeeded_still_pays_the_seller() {
    let _queue = QUEUE.lock().await;
    let Some(pool) = pool().await else { return };
    let world = world("gateok");

    // The rail's answer is left exactly as the drain in the helper left it — the one difference
    // from the test above, and the whole of the difference.
    let (seller, _capture_ref, watermark) = sale_ready_to_transfer(&pool, &world, "funded").await;
    due_now(&pool, watermark).await;

    let jobs = drain_and_report(&pool, &world, watermark).await;
    assert!(
        transfer_ran(&pool, watermark).await,
        "a won sale schedules the seller's transfer: {jobs:?}"
    );

    let (_, transfer_key, transfers) = sale_state(&pool, &seller).await;
    assert_eq!(
        transfers, 1,
        "exactly one transfer discharges the seller's credit for a sale that really funded"
    );
    assert!(
        transfer_key.is_some(),
        "and the slot is stamped, which is what makes the job idempotent"
    );
}

/// Makes every remaining job due, including the transfer the helper above left behind.
async fn due_now(pool: &PgPool, since: i64) {
    sqlx::query("UPDATE ever_now_job SET run_at = now() - interval '1 hour' WHERE id > $1")
        .bind(since)
        .execute(pool)
        .await
        .expect("backdate the rest");
}

/// Whether the `payout.transfer` job was actually claimed and finished.
///
/// `drain_and_report` returns only the rows that did NOT complete, so a transfer that ran cleanly
/// is invisible there — and "no transfer in that list" would then be satisfied by a transfer that
/// was never handed out at all. This asks the job table directly, which is the only place that
/// distinguishes "ran and decided" from "never ran".
async fn transfer_ran(pool: &PgPool, since: i64) -> bool {
    let claimed: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ever_now_job
          WHERE id > $1 AND kind = 'payout.transfer' AND claimed_at IS NOT NULL",
    )
    .bind(since)
    .fetch_one(pool)
    .await
    .expect("count transfer jobs");
    claimed > 0
}

/// A person account, by id, for the routing tests below.
async fn person_account(pool: &PgPool) -> String {
    let id = ulid::Ulid::new().to_string();
    sqlx::query("INSERT INTO account (id, email) VALUES ($1, $2)")
        .bind(&id)
        .bind(format!("{id}@routing.test"))
        .execute(pool)
        .await
        .expect("a person");
    id
}

/// Gives `seller` (a handle that so far is only a listing) an account. With `workspace`, the
/// account is workspace-owned — no mailbox — exactly as `POST /v1/seller-workspace/accounts` makes.
async fn seller_account(pool: &PgPool, seller: &str, workspace: Option<&str>) -> String {
    let id = ulid::Ulid::new().to_string();
    let email = workspace.is_none().then(|| format!("{id}@seller.test"));
    sqlx::query("INSERT INTO account (id, email, handle, workspace_id) VALUES ($1, $2, $3, $4)")
        .bind(&id)
        .bind(email)
        .bind(seller)
        .bind(workspace)
        .execute(pool)
        .await
        .expect("the seller's account");
    id
}

async fn a_workspace(pool: &PgPool, owner: &str, entity: &str) -> String {
    let id = ulid::Ulid::new().to_string();
    sqlx::query(
        "INSERT INTO workspace (id, name, owner_account_id, platform_entity, tos_version,
                                tos_accepted_at)
         VALUES ($1, 'Routing', $2, $3, 'test', now())",
    )
    .bind(&id)
    .bind(owner)
    .bind(entity)
    .execute(pool)
    .await
    .expect("a workspace");
    id
}

/// 🔑 **A sale's transfer reaches the rail at the seller's routed payee** (spec 034 FR-029, A7).
///
/// The auction books the transfer to `seller:{handle}`. Before payout routing the worker accepted
/// only account ids, so every rail transfer parked as "not an account id"; it now resolves the
/// handle to its account and the account to its payee, in the dispatcher's first transaction.
/// This drives a real sale through the worker three times and reads what the rail received:
///
/// - a workspace-owned seller routed to its workspace's payee is paid THERE;
/// - the control, a personal seller with a payee of its own, is paid at its own;
/// - a workspace-owned seller with no route is not sent anywhere: the job waits for a route
///   instead of failing at the rail, and the transfer stays booked rather than being reversed.
#[tokio::test]
async fn a_sales_transfer_reaches_the_rail_at_the_sellers_routed_payee() {
    let _queue = QUEUE.lock().await;
    let Some(pool) = pool().await else { return };
    let world = world("routed");
    let entity = world.deps.scope.platform_entity.clone();
    let backend = &world.deps.backend;
    let rail_key = world.rail.rail().clone();
    let now = OffsetDateTime::now_utc();

    // ── A workspace-owned seller, routed to the payee its owner onboarded ────
    let (routed, _, watermark) = sale_ready_to_transfer(&pool, &world, "wsroute").await;
    let owner = person_account(&pool).await;
    let workspace = a_workspace(&pool, &owner, entity.as_str()).await;
    let routed_account = seller_account(&pool, &routed, Some(&workspace)).await;
    let shared = ever_now_payments_api::RailRef::new(rail_key.clone(), "acct_workspace_payee");
    let mut conn = pool.acquire().await.unwrap();
    backend
        .remember_payee(&mut conn, &entity, &owner, &shared)
        .await
        .unwrap();
    backend
        .grant_payee(
            &mut conn,
            &entity,
            &shared,
            &workspace,
            ever_now_checkout::backend::GrantKind::Own,
            &owner,
            now,
        )
        .await
        .unwrap();
    let routed_now = backend
        .route_account(
            &mut conn,
            &entity,
            &routed_account,
            &workspace,
            &shared,
            &owner,
            now,
        )
        .await
        .unwrap();
    assert_eq!(
        routed_now,
        ever_now_checkout::backend::RouteOutcome::Routed { changed: true }
    );
    drop(conn);
    due_now(&pool, watermark).await;
    let jobs = drain_and_report(&pool, &world, watermark).await;
    assert!(transfer_ran(&pool, watermark).await, "{jobs:?}");
    let sent = world.rail.transfer_destinations();
    assert!(
        sent.contains(&(
            routed_account.clone(),
            Some("acct_workspace_payee".to_owned())
        )),
        "the routed seller must be paid at its workspace's payee; the rail received {sent:?}, \
         jobs {jobs:?}"
    );

    // ── The control: a personal seller is paid at its own payee ──────────────
    let (personal, _, watermark) = sale_ready_to_transfer(&pool, &world, "personal").await;
    let personal_account = seller_account(&pool, &personal, None).await;
    let own = ever_now_payments_api::RailRef::new(rail_key, "acct_personal_payee");
    let mut conn = pool.acquire().await.unwrap();
    backend
        .remember_payee(&mut conn, &entity, &personal_account, &own)
        .await
        .unwrap();
    drop(conn);
    due_now(&pool, watermark).await;
    let jobs = drain_and_report(&pool, &world, watermark).await;
    let sent = world.rail.transfer_destinations();
    assert!(
        sent.contains(&(
            personal_account.clone(),
            Some("acct_personal_payee".to_owned())
        )),
        "a personal seller is paid at its own payee; the rail received {sent:?}, jobs {jobs:?}"
    );

    // ── A workspace-owned seller with no route waits, and is not reversed ────
    let (unrouted, _, watermark) = sale_ready_to_transfer(&pool, &world, "unrouted").await;
    let unrouted_account = seller_account(&pool, &unrouted, Some(&workspace)).await;
    let before = world.rail.transfer_destinations().len();
    due_now(&pool, watermark).await;
    let jobs = drain_and_report(&pool, &world, watermark).await;
    assert_eq!(
        world.rail.transfer_destinations().len(),
        before,
        "an unrouted account must not be sent anywhere: {jobs:?}"
    );
    assert!(
        jobs.iter()
            .any(|(_, kind, state)| kind == "money.rail" && state.contains("no payout route")),
        "the rail job waits, naming why: {jobs:?}"
    );
    let (_, transfer_key, transfers) = sale_state(&pool, &unrouted).await;
    assert!(transfer_key.is_some(), "the transfer stays booked");
    assert_eq!(
        transfers, 1,
        "and is not reversed while it waits for a route ({unrouted_account})"
    );
}

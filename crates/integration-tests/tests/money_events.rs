// SPDX-License-Identifier: Apache-2.0
//! **A refund reaches the seller of the sale it returns; a payout reconciles with the ledger**
//! (spec 033 FR-013, FR-014, FR-016; acceptance A5, A6; SC-003, SC-004).
//!
//! Both are money facts, written by the rail dispatcher in the transaction that records the rail's
//! answer, so both are driven here through the REAL dispatcher against a fake rail of each test's
//! own: a sale captured, a refund booked by a cancellation or an upheld refusal and dispatched, its
//! settlement resolved from the rail's own fact; a transfer booked by the transfer job and
//! dispatched. Nothing is published by hand.
//!
//! - **A5**: a sold slot's refund is written twice — the payer's copy on `money/{buyer}` and the
//!   seller's on `seller/{handle}`, one body, in one transaction — for `money.refund_started` and
//!   `money.refund_settled`, each naming the slot, the sale and the reason; both reach the
//!   endpoints that own those topics. The control: a displaced bidder's refund has a payer's copy
//!   and no seller copy.
//! - **SC-003**: the buyer is mailed once per refund fact although two rows carry it (the control:
//!   both rows are there).
//! - Constitution VII for the copies: the amount they state is the ledger's refund, to the cent; a
//!   re-delivered rail fact publishes nothing new; two resolutions racing publish one pair.
//! - What the rail ANSWERS decides what is told: a refund it refuses at once
//!   is told failed and never started — no "on its way" mail — and one it settles at once is told
//!   started then settled; either way the rail's own later fact resolves as a replay.
//! - **A6 / SC-004**: each transfer the rail accepts publishes one `payout.paid` whose lines sum to
//!   its amount, whose amount is the `money.transferred` posting on the seller's position and
//!   whose id is that entry's; the sum over a seller's payouts is the ledger's sum. The control: a
//!   line dropped breaks the sum. A transfer re-run publishes nothing; a workspace's account is
//!   paid on the workspace topic once per transfer.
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

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ever_now_auth::Account;
use ever_now_core::{Currency, Money};
use ever_now_db::{PgPool, apply as apply_migrations, connect, core_migration_set};
use ever_now_payments_api::{PaymentRail, RailEventKind, RailOutcomes};
use ever_now_plugin_auction::engine::{self, AuctionPolicy, BidRequest};
use ever_now_plugin_auction::{MANIFEST as AUCTION, service, store};
use ever_now_plugin_host::MoneyScope;
use ever_now_plugin_payments_fake::FakeRail;
use ever_now_plugin_webhooks::store::{Owner, fan_out, register_for};
use ever_now_test_utils::event_schema;
use ever_now_worker::payout_events::{PAYOUT_PAID, lines_reconcile};
use ever_now_worker::refund_events::{REFUND_FAILED, REFUND_SETTLED, REFUND_STARTED};
use ever_now_worker::{RailContext, run_one};
use serde_json::{Value, json};
use sqlx::{Acquire as _, Row as _};
use time::{Duration, OffsetDateTime};
use ulid::Ulid;

/// Blocks this long sell on the capture lane: the buyer is charged at the sale, so a cancellation
/// and an upheld refusal are refunds that reach the rail.
const CAPTURE_LANE_BLOCK: Duration = Duration::days(7);

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — the seller's refund \
             copies and the payout's reconciliation are money-path facts and must not be skipped \
             silently"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 8).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    for set in ever_now_api::plugins::migration_sets() {
        apply_migrations(&pool, &set).await.expect("migrations");
    }
    Some(pool)
}

fn unique(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.subsec_nanos())
        .unwrap_or_default();
    format!("{label}{nanos}x{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// A rail of the test's own: fake rails mint handles from 1, so two tests sharing one would make a
/// rail answer ambiguous to attribute.
fn test_rail(stem: &str) -> Arc<FakeRail> {
    let tail = &stem[stem.len().saturating_sub(12)..];
    let name = ever_now_core::Rail::new(format!("fake-{tail}")).expect("a valid rail key");
    Arc::new(FakeRail::named(name))
}

fn scope_for(rail: &Arc<FakeRail>) -> MoneyScope {
    MoneyScope::from_parts(None, Some(rail.rail().as_str())).expect("a valid rail key")
}

fn rail_context(rail: &Arc<FakeRail>) -> RailContext {
    RailContext {
        rail: Arc::clone(rail) as Arc<dyn PaymentRail>,
        outcomes: vec![Arc::clone(rail) as Arc<dyn RailOutcomes>],
        checkout: None,
    }
}

/// A person with a mailbox, holding `handle` when given one.
async fn person(pool: &PgPool, label: &str, handle: Option<&str>) -> Account {
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let issued = ever_now_auth::issue_login(
        &mut tx,
        &format!("{}@example.test", unique(label)),
        "http://web.test/login/verify",
        now,
    )
    .await
    .expect("a login");
    let account = ever_now_auth::verify_login(&mut tx, &issued.raw, now)
        .await
        .expect("a verification");
    if let Some(handle) = handle {
        ever_now_auth::claim_handle(&mut tx, &account.id, handle)
            .await
            .expect("a handle");
    }
    tx.commit().await.expect("commit");
    account
}

/// A seller workspace owning one agent account. Returns the workspace and the agent's handle.
async fn workspace_seller(pool: &PgPool) -> (String, String) {
    let now = OffsetDateTime::now_utc();
    let owner = person(pool, "owner", None).await;
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let workspace = ever_now_auth::workspace::create_workspace(
        &mut tx,
        &owner,
        "Money events",
        MoneyScope::launch_defaults().platform_entity.as_str(),
        "terms",
        now,
    )
    .await
    .expect("a workspace")
    .id;
    let seller = unique("mwagent");
    ever_now_auth::workspace::create_owned_account(
        &mut tx, &workspace, &seller, "agent", &seller, now,
    )
    .await
    .expect("an owned account");
    tx.commit().await.expect("commit");
    (workspace, seller)
}

/// A capture-lane listing at $60.
async fn list(pool: &PgPool, seller: &str, escrow: bool, lead: Duration) {
    let mut conn = pool.acquire().await.expect("connection");
    store::upsert_listing(
        &mut conn,
        seller,
        CAPTURE_LANE_BLOCK,
        Money::from_minor(6_000, Currency::Usd),
        lead,
        escrow,
    )
    .await
    .expect("a listing");
}

/// One bid as the API runs it — decide, compose the sale's facts, apply — on the test's rail.
async fn bid(
    pool: &PgPool,
    scope: &MoneyScope,
    seller: &str,
    bidder: &str,
    minor: i64,
    key: &str,
) -> Value {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let placed = service::place_bid(
        &mut tx,
        seller,
        &BidRequest {
            bidder: bidder.to_owned(),
            amount: Money::from_minor(minor, Currency::Usd),
            idempotency_key: key.to_owned(),
            rail_hold: None,
            buyer_fee: None,
        },
        OffsetDateTime::now_utc(),
        &AuctionPolicy::defaults(),
    )
    .await
    .expect("a bid");
    let effects = ever_now_checkout::sale_facts::fill(&mut tx, placed.effects)
        .await
        .expect("the sale's facts");
    apply(&mut tx, scope, &effects).await;
    tx.commit().await.expect("commit");
    placed.response
}

async fn apply(
    tx: &mut sqlx::PgConnection,
    scope: &MoneyScope,
    effects: &ever_now_plugin_api::Effects,
) {
    ever_now_plugin_host::apply(tx, AUCTION.id, AUCTION.capabilities, scope, effects)
        .await
        .expect("apply");
}

/// Runs this test's own `money.rail` jobs, in queue order, through the real worker.
async fn run_rail_jobs(pool: &PgPool, rail: &Arc<FakeRail>, stem: &str) {
    run_rail_jobs_on(pool, rail, &rail_context(rail), stem).await;
}

/// [`run_rail_jobs`] with the worker wired to `context` — a scripted rail over the test's own.
async fn run_rail_jobs_on(pool: &PgPool, rail: &Arc<FakeRail>, context: &RailContext, stem: &str) {
    let jobs: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM ever_now_job
          WHERE kind = 'money.rail' AND payload->>'movement_key' LIKE $1
            AND completed_at IS NULL AND parked_at IS NULL
          ORDER BY id",
    )
    .bind(format!("%{stem}%"))
    .fetch_all(pool)
    .await
    .expect("the rail jobs");
    for id in jobs {
        let report = run_one(pool, &scope_for(rail), context, id)
            .await
            .expect("the worker runs");
        assert_eq!(report.parked, 0, "a rail job parked: {report:?}");
    }
}

/// The rail's own facts about what it was asked, resolved by the worker as a webhook would be.
async fn resolve(pool: &PgPool, rail: &Arc<FakeRail>) -> usize {
    let events = rail.pending().await;
    ever_now_worker::rail::resolve_events(pool, &scope_for(rail), rail.rail(), events).await
}

/// Every row of `event_type` naming `movement` in its body, as `(topic, data)`, oldest first.
async fn copies(pool: &PgPool, event_type: &str, movement: &str) -> Vec<(String, Value)> {
    sqlx::query_as(
        "SELECT topic, data FROM ever_now_outbox
          WHERE event_type = $1 AND data->>'movement_key' = $2 ORDER BY id",
    )
    .bind(event_type)
    .bind(movement)
    .fetch_all(pool)
    .await
    .expect("the outbox")
}

/// A refund copy validates strict against the current schema.
fn valid(event_type: &str, data: &Value) {
    let entry = ever_now_plugin_webhooks::catalogue::entry(event_type).expect("catalogued");
    assert_eq!(data["schema_version"], json!(entry.latest), "{data}");
    let schema = event_schema::load(event_type, entry.latest).expect("its schema");
    let problems = event_schema::validate(&schema, data, true);
    assert!(problems.is_empty(), "{event_type}: {problems:?}\n{data}");
}

/// `refunds:pending` across this refund's own ledger entries: the commitment (its reference names
/// the capture) and the settlement (its reference ends in the refund call's ledger ULID). The
/// account is global, so the scope is what makes the number about this refund.
async fn refunds_pending(pool: &PgPool, capture: &str, movement: &str) -> i64 {
    let ulid: Option<String> =
        sqlx::query_scalar("SELECT entry_ulid FROM ever_now_rail_call WHERE movement_key = $1")
            .bind(movement)
            .fetch_optional(pool)
            .await
            .expect("the refund's call");
    let mut patterns = vec![format!("%{capture}%")];
    patterns.extend(ulid.map(|ulid| format!("%{ulid}")));
    sqlx::query_scalar(
        "SELECT COALESCE(SUM(p.amount_minor), 0)::BIGINT
           FROM ledger_posting p
           JOIN ledger_account a ON a.id = p.account_id
           JOIN ledger_entry e ON e.id = p.entry_id
          WHERE a.key = 'refunds:pending' AND e.reference LIKE ANY($1)",
    )
    .bind(&patterns)
    .fetch_one(pool)
    .await
    .expect("the balance")
}

async fn capture_of(pool: &PgPool, slot: &str) -> (String, i64) {
    let row = sqlx::query("SELECT capture_ref, charged_minor FROM p_auction.slot WHERE id = $1")
        .bind(slot)
        .fetch_one(pool)
        .await
        .expect("the sold slot");
    (row.get("capture_ref"), row.get("charged_minor"))
}

async fn disable(pool: &PgPool, endpoints: &[&str]) {
    for endpoint in endpoints {
        sqlx::query("UPDATE p_webhooks.endpoint SET disabled_at = now() WHERE id = $1")
            .bind(endpoint)
            .execute(pool)
            .await
            .expect("disable the test's endpoint");
    }
}

/// `(event type, topic)` of every delivery addressed to `endpoint`.
async fn delivered(pool: &PgPool, endpoint: &str) -> BTreeSet<(String, String)> {
    let mut conn = pool.acquire().await.expect("connection");
    fan_out(&mut conn, 500).await.expect("the fan-out");
    sqlx::query_as(
        "SELECT o.event_type, o.topic FROM p_webhooks.delivery d
           JOIN ever_now_outbox o ON o.id = d.outbox_id
          WHERE d.endpoint_id = $1",
    )
    .bind(endpoint)
    .fetch_all(&mut *conn)
    .await
    .expect("the deliveries")
    .into_iter()
    .collect()
}

/// A cancelled sale of a workspace's account, its refund dispatched and settled. Everything the
/// refund tests read.
struct Cancelled {
    rail: Arc<FakeRail>,
    buyer: Account,
    seller: String,
    slot: String,
    capture: String,
    charged: i64,
    movement: String,
    seller_endpoint: String,
    buyer_endpoint: String,
}

async fn cancelled_sale(pool: &PgPool) -> Cancelled {
    cancelled_sale_with(pool, 6_000, false).await
}

/// [`cancelled_sale`] bought at `minor` — whose charge's last digits script the fake rail's answer
/// to its refund (`…998` refuses it at once) — and, with `settle_at_once`, refunded through a rail
/// that answers the refund settled rather than pending.
async fn cancelled_sale_with(pool: &PgPool, minor: i64, settle_at_once: bool) -> Cancelled {
    let stem = unique("rfc");
    let rail = test_rail(&stem);
    let scope = scope_for(&rail);
    let (workspace, seller) = workspace_seller(pool).await;
    let buyer = person(pool, "buyer", None).await;
    // Escrowed: a sale that settled when it was made cannot be cancelled.
    list(pool, &seller, true, Duration::hours(1)).await;
    let mut conn = pool.acquire().await.expect("connection");
    let seller_endpoint = register_for(
        &mut conn,
        Owner::Workspace(&workspace),
        "https://hooks.example.test/seller",
        &[],
    )
    .await
    .expect("the workspace's endpoint")
    .endpoint
    .id;
    let buyer_endpoint = register_for(
        &mut conn,
        Owner::Account(&buyer.id),
        "https://hooks.example.test/buyer",
        &[],
    )
    .await
    .expect("the buyer's endpoint")
    .endpoint
    .id;
    drop(conn);

    let won = bid(
        pool,
        &scope,
        &seller,
        &buyer.id,
        minor,
        &format!("{stem}-buy"),
    )
    .await;
    assert_eq!(won["outcome"], "won", "{won}");
    let slot = won["slot_id"].as_str().expect("a slot").to_owned();
    let (capture, charged) = capture_of(pool, &slot).await;
    run_rail_jobs(pool, &rail, &stem).await;

    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let cancelled = service::cancel_before_start(&mut tx, &slot, &buyer.id)
        .await
        .expect("cancelled before its start");
    apply(&mut tx, &scope, &cancelled.effects).await;
    let pending = store::lock_slot(&mut tx, &slot)
        .await
        .expect("read")
        .expect("the slot");
    let movement = engine::cancellation_refund_money(&pending.pending).movement_key();
    tx.commit().await.expect("commit");

    // Nothing is told before the rail has the refund.
    assert!(copies(pool, REFUND_STARTED, &movement).await.is_empty());
    let scripted = Arc::new(Scripted::new(&rail, false));
    scripted
        .settle_refunds
        .store(settle_at_once, Ordering::SeqCst);
    run_rail_jobs_on(pool, &rail, &scripted.context(), &stem).await;
    Cancelled {
        rail,
        buyer,
        seller,
        slot,
        capture,
        charged,
        movement,
        seller_endpoint,
        buyer_endpoint,
    }
}

/// A5: a cancelled sale's refund reaches its seller (here through the workspace's endpoint) and
/// its buyer, both copies one body naming the slot, the sale and why — and states the ledger's
/// refund to the cent.
#[tokio::test]
async fn a_cancelled_sale_s_refund_reaches_its_seller_and_its_buyer() {
    let Some(pool) = pool().await else { return };
    let sale = cancelled_sale(&pool).await;

    // Started: the rail took the refund. Booked and not landed, so it is still owed.
    assert_eq!(
        refunds_pending(&pool, &sale.capture, &sale.movement).await,
        -sale.charged,
        "the committed refund stands as a liability until the rail confirms it"
    );
    assert!(
        resolve(&pool, &sale.rail).await >= 1,
        "the rail's settlement fact resolves"
    );
    assert_eq!(
        refunds_pending(&pool, &sale.capture, &sale.movement).await,
        0,
        "settled: the refund's liability nets to zero"
    );

    for event_type in [REFUND_STARTED, REFUND_SETTLED] {
        let rows = copies(&pool, event_type, &sale.movement).await;
        let topics: BTreeSet<&str> = rows.iter().map(|(topic, _)| topic.as_str()).collect();
        assert_eq!(
            topics,
            BTreeSet::from([
                format!("money/{}", sale.buyer.id).as_str(),
                format!("seller/{}", sale.seller).as_str(),
            ]),
            "{event_type}: one copy for the payer and one for the seller: {rows:?}"
        );
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert_eq!(rows[0].1, rows[1].1, "the two copies are one body");
        let data = &rows[0].1;
        valid(event_type, data);
        assert_eq!(data["slot_id"], json!(sale.slot));
        assert_eq!(data["sale"], json!(sale.capture));
        assert_eq!(data["seller"], json!(sale.seller));
        assert_eq!(data["buyer"], json!(sale.buyer.id));
        assert_eq!(data["payer"], json!(sale.buyer.id));
        assert_eq!(data["reason"], "cancellation");
        assert_eq!(data["minutes_refunded"], Value::Null);
        // The ledger's refund, to the cent: the whole charge, fee included (D74 §2.10).
        assert_eq!(data["amount_minor"], json!(sale.charged));
        assert_eq!(data["currency"], "USD");
        assert!(
            !data.to_string().contains("@example.test"),
            "a refund copy carries an e-mail: {data}"
        );
    }

    // Both copies reach the endpoints that own their topics: the workspace's (it owns its
    // account's seller topic) and the buyer's own.
    let seller_heard = delivered(&pool, &sale.seller_endpoint).await;
    let buyer_heard = delivered(&pool, &sale.buyer_endpoint).await;
    for event_type in [REFUND_STARTED, REFUND_SETTLED] {
        assert!(
            seller_heard.contains(&(event_type.to_owned(), format!("seller/{}", sale.seller))),
            "the seller's endpoint missed {event_type}: {seller_heard:?}"
        );
        assert!(
            buyer_heard.contains(&(event_type.to_owned(), format!("money/{}", sale.buyer.id))),
            "the buyer's endpoint missed {event_type}: {buyer_heard:?}"
        );
        // Tenancy: neither hears the other's copy.
        assert!(
            !seller_heard.contains(&(event_type.to_owned(), format!("money/{}", sale.buyer.id))),
            "the seller was sent the buyer's copy"
        );
    }

    // Idempotency: the rail re-delivering its fact publishes nothing new.
    resolve(&pool, &sale.rail).await;
    assert_eq!(copies(&pool, REFUND_SETTLED, &sale.movement).await.len(), 2);
    assert_eq!(copies(&pool, REFUND_STARTED, &sale.movement).await.len(), 2);
    disable(&pool, &[&sale.seller_endpoint, &sale.buyer_endpoint]).await;
}

/// A5 for the other refund a sale can owe: a refusal upheld names `dispute_upheld`, and a
/// personal seller's own endpoint hears it.
#[tokio::test]
async fn an_upheld_refusal_s_refund_is_told_to_the_seller_as_dispute_upheld() {
    let Some(pool) = pool().await else { return };
    let stem = unique("rfd");
    let rail = test_rail(&stem);
    let scope = scope_for(&rail);
    let seller = unique("mwsolo");
    let seller_account = person(&pool, "seller", Some(&seller)).await;
    let buyer = person(&pool, "buyer", None).await;
    list(&pool, &seller, true, Duration::ZERO).await;
    let mut conn = pool.acquire().await.expect("connection");
    let endpoint = register_for(
        &mut conn,
        Owner::Account(&seller_account.id),
        "https://hooks.example.test/solo",
        &[],
    )
    .await
    .expect("the seller's endpoint")
    .endpoint
    .id;
    drop(conn);

    let won = bid(
        &pool,
        &scope,
        &seller,
        &buyer.id,
        6_000,
        &format!("{stem}-buy"),
    )
    .await;
    let slot = won["slot_id"].as_str().expect("a slot").to_owned();
    let (capture, charged) = capture_of(&pool, &slot).await;
    run_rail_jobs(&pool, &rail, &stem).await;
    sqlx::query(
        "UPDATE p_auction.slot SET start_at = now() - interval '8 days',
                end_at = now() - interval '10 minutes' WHERE id = $1",
    )
    .bind(&slot)
    .execute(&pool)
    .await
    .expect("the block is over");

    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let refused =
        service::dispute_release(&mut tx, &slot, &buyer.id, None, OffsetDateTime::now_utc())
            .await
            .expect("a refusal");
    apply(&mut tx, &scope, &refused.effects).await;
    let upheld = service::resolve_dispute(&mut tx, &slot, true, OffsetDateTime::now_utc())
        .await
        .expect("upheld");
    apply(&mut tx, &scope, &upheld.effects).await;
    let pending = store::lock_slot(&mut tx, &slot)
        .await
        .expect("read")
        .expect("the slot");
    let movement = engine::resolution_refund_money(&pending.pending).movement_key();
    tx.commit().await.expect("commit");
    run_rail_jobs(&pool, &rail, &stem).await;

    let rows = copies(&pool, REFUND_STARTED, &movement).await;
    assert_eq!(rows.len(), 2, "{rows:?}");
    let seller_copy = rows
        .iter()
        .find(|(topic, _)| *topic == format!("seller/{seller}"))
        .map(|(_, data)| data)
        .expect("the seller's copy");
    valid(REFUND_STARTED, seller_copy);
    assert_eq!(seller_copy["reason"], "dispute_upheld");
    assert_eq!(seller_copy["slot_id"], json!(slot));
    assert_eq!(seller_copy["sale"], json!(capture));
    assert_eq!(seller_copy["amount_minor"], json!(charged));
    assert!(
        delivered(&pool, &endpoint)
            .await
            .contains(&(REFUND_STARTED.to_owned(), format!("seller/{seller}"))),
        "the seller's own endpoint missed the refund"
    );
    disable(&pool, &[&endpoint]).await;
}

/// A5's control: a displaced leader's refund returns money that never bought a slot. The payer is
/// told — the copy that proves the refund was published at all — and the seller is not.
#[tokio::test]
async fn an_outbid_refund_is_told_to_its_payer_and_not_to_the_seller() {
    let Some(pool) = pool().await else { return };
    let stem = unique("rfo");
    let rail = test_rail(&stem);
    let scope = scope_for(&rail);
    let seller = unique("mwauction");
    list(&pool, &seller, false, Duration::ZERO).await;
    let opener = bid(
        &pool,
        &scope,
        &seller,
        &Ulid::new().to_string(),
        6_000,
        &format!("{stem}-open"),
    )
    .await;
    assert_eq!(
        opener["outcome"], "won",
        "the opener wins outright: {opener}"
    );
    let displaced = Ulid::new().to_string();
    let led = bid(
        &pool,
        &scope,
        &seller,
        &displaced,
        7_000,
        &format!("{stem}-lead"),
    )
    .await;
    assert_eq!(led["outcome"], "leading", "{led}");
    let won = bid(
        &pool,
        &scope,
        &seller,
        &Ulid::new().to_string(),
        8_000,
        &format!("{stem}-win"),
    )
    .await;
    assert_eq!(won["outcome"], "leading", "{won}");
    run_rail_jobs(&pool, &rail, &stem).await;
    resolve(&pool, &rail).await;

    let refunds: Vec<(String, String, Value)> = sqlx::query_as(
        "SELECT topic, event_type, data FROM ever_now_outbox
          WHERE event_type = ANY($1) AND data->>'movement_key' LIKE $2 ORDER BY id",
    )
    .bind(vec![REFUND_STARTED, REFUND_SETTLED])
    .bind(format!("%{stem}-lead%"))
    .fetch_all(&pool)
    .await
    .expect("the outbox");
    let started: Vec<_> = refunds
        .iter()
        .filter(|(_, event_type, _)| event_type == REFUND_STARTED)
        .collect();
    assert_eq!(started.len(), 1, "the payer's copy, alone: {refunds:?}");
    assert_eq!(started[0].0, format!("money/{displaced}"));
    valid(REFUND_STARTED, &started[0].2);
    assert_eq!(started[0].2["slot_id"], Value::Null);
    assert_eq!(started[0].2["reason"], Value::Null);
    assert!(
        refunds
            .iter()
            .all(|(topic, _, _)| !topic.starts_with("seller/")),
        "an outbid refund was told to the seller: {refunds:?}"
    );
}

/// SC-003: two rows carry each refund fact, and the buyer is mailed once for each.
#[tokio::test]
async fn the_buyer_is_mailed_once_for_each_refund_fact_though_two_rows_carry_it() {
    let Some(pool) = pool().await else { return };
    let sale = cancelled_sale(&pool).await;
    resolve(&pool, &sale.rail).await;
    let mut ids = Vec::new();
    for event_type in [REFUND_STARTED, REFUND_SETTLED] {
        let rows: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM ever_now_outbox WHERE event_type = $1 AND data->>'movement_key' = $2",
        )
        .bind(event_type)
        .bind(&sale.movement)
        .fetch_all(&pool)
        .await
        .expect("the outbox");
        // The control: there really are two rows a careless fan-out would mail twice.
        assert_eq!(rows.len(), 2, "{event_type}: {rows:?}");
        ids.extend(rows);
    }

    let mut conn = pool.acquire().await.expect("connection");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    loop {
        let done: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM p_notify.done WHERE outbox_id = ANY($1)")
                .bind(&ids)
                .fetch_one(&mut *conn)
                .await
                .expect("the markers");
        if done == 4 {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the notify fan-out never reached the refund rows ({done} of 4)"
        );
        ever_now_plugin_notify::notify_pass(&mut conn, "http://web.test", 500)
            .await
            .expect("a notify pass");
    }
    let email = sale.buyer.email.clone().expect("a mailbox");
    let subjects: Vec<String> =
        sqlx::query_scalar("SELECT subject FROM mail_outbox WHERE to_email = $1 ORDER BY id")
            .bind(&email)
            .fetch_all(&mut *conn)
            .await
            .expect("the mail");
    let refund_mail: Vec<&String> = subjects
        .iter()
        .filter(|subject| subject.contains("refund"))
        .collect();
    assert_eq!(
        refund_mail.len(),
        2,
        "one mail per refund fact — started, settled — not one per row: {subjects:?}"
    );
    let notified: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM p_notify.notification WHERE source_key LIKE $1 AND recipient = $2",
    )
    .bind(format!("{}#%", sale.movement))
    .bind(&email)
    .fetch_one(&mut *conn)
    .await
    .expect("the notifications");
    assert_eq!(notified, 2, "one notification per fact and recipient");
    disable(&pool, &[&sale.seller_endpoint, &sale.buyer_endpoint]).await;
}

/// Constitution VII: two workers resolving the same rail fact at once publish ONE pair of copies —
/// the resolution's claim serialises them and the loser publishes nothing.
#[tokio::test]
async fn two_resolutions_of_one_refund_fact_publish_one_pair() {
    let Some(pool) = pool().await else { return };
    let sale = cancelled_sale(&pool).await;
    let events = sale.rail.pending().await;
    let scope = scope_for(&sale.rail);
    let (one, two) = tokio::join!(
        ever_now_worker::rail::resolve_events(&pool, &scope, sale.rail.rail(), events.clone()),
        ever_now_worker::rail::resolve_events(&pool, &scope, sale.rail.rail(), events),
    );
    assert!(one + two >= 1, "the fact resolved");
    let rows = copies(&pool, REFUND_SETTLED, &sale.movement).await;
    assert_eq!(
        rows.len(),
        2,
        "one payer copy and one seller copy, once: {rows:?}"
    );
    assert_eq!(
        refunds_pending(&pool, &sale.capture, &sale.movement).await,
        0,
        "settled once"
    );
    disable(&pool, &[&sale.seller_endpoint, &sale.buyer_endpoint]).await;
}

/// The rows of `event_type` for `movement` on `topic`, as their per-topic positions.
async fn positions(pool: &PgPool, topic: &str, event_type: &str, movement: &str) -> Vec<i64> {
    sqlx::query_scalar(
        "SELECT seq FROM ever_now_outbox
          WHERE topic = $1 AND event_type = $2 AND data->>'movement_key' = $3 ORDER BY seq",
    )
    .bind(topic)
    .bind(event_type)
    .bind(movement)
    .fetch_all(pool)
    .await
    .expect("the outbox")
}

/// A refund the rail REFUSES in its answer is told failed — to the payer and
/// the seller — and never started: the money did not leave, and `money.refund_started` is the fact
/// that mails the buyer "your refund is on its way". The rail's own later fact for the same refund
/// resolves as a replay and adds nothing. (The fake refuses any refund whose amount ends 998.)
#[tokio::test]
async fn a_refund_the_rail_refuses_at_once_is_told_failed_and_never_started() {
    let Some(pool) = pool().await else { return };
    // $85.69 + 5% = $89.98 charged, and a cancellation refunds the whole charge.
    let sale = cancelled_sale_with(&pool, 8_569, false).await;
    assert_eq!(sale.charged, 8_998);

    assert_eq!(
        copies(&pool, REFUND_STARTED, &sale.movement).await,
        Vec::new(),
        "a refund the rail refused was told as on its way"
    );
    let failed = copies(&pool, REFUND_FAILED, &sale.movement).await;
    let topics: BTreeSet<&str> = failed.iter().map(|(topic, _)| topic.as_str()).collect();
    assert_eq!(
        topics,
        BTreeSet::from([
            format!("money/{}", sale.buyer.id).as_str(),
            format!("seller/{}", sale.seller).as_str(),
        ]),
        "{failed:?}"
    );
    assert_eq!(failed.len(), 2, "{failed:?}");
    valid(REFUND_FAILED, &failed[0].1);
    assert_eq!(failed[0].1["reason"], "cancellation");
    assert_eq!(failed[0].1["amount_minor"], json!(sale.charged));
    assert_eq!(
        refunds_pending(&pool, &sale.capture, &sale.movement).await,
        0,
        "refused: nothing is on its way, and the obligation is the buyer's again"
    );

    // The rail delivers the same fact again — the control that there is one to replay — and it
    // resolves as a replay: no second failure, and still no start.
    assert!(
        sale.rail
            .pending()
            .await
            .iter()
            .any(|event| matches!(event.kind, RailEventKind::RefundFailed { .. })),
        "the fake reports its refusal as a fact too"
    );
    assert!(resolve(&pool, &sale.rail).await >= 1, "the fact resolves");
    assert_eq!(copies(&pool, REFUND_FAILED, &sale.movement).await.len(), 2);
    assert!(
        copies(&pool, REFUND_STARTED, &sale.movement)
            .await
            .is_empty()
    );

    // And the buyer is mailed that it failed, once, and never that it is on its way.
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM ever_now_outbox WHERE event_type = $1 AND data->>'movement_key' = $2",
    )
    .bind(REFUND_FAILED)
    .bind(&sale.movement)
    .fetch_all(&pool)
    .await
    .expect("the outbox");
    let mut conn = pool.acquire().await.expect("connection");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    loop {
        let done: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM p_notify.done WHERE outbox_id = ANY($1)")
                .bind(&ids)
                .fetch_one(&mut *conn)
                .await
                .expect("the markers");
        if done == 2 {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the notify fan-out never reached the refund rows ({done} of 2)"
        );
        ever_now_plugin_notify::notify_pass(&mut conn, "http://web.test", 500)
            .await
            .expect("a notify pass");
    }
    let email = sale.buyer.email.clone().expect("a mailbox");
    let subjects: Vec<String> =
        sqlx::query_scalar("SELECT subject FROM mail_outbox WHERE to_email = $1 ORDER BY id")
            .bind(&email)
            .fetch_all(&mut *conn)
            .await
            .expect("the mail");
    let refund_mail: Vec<&String> = subjects
        .iter()
        .filter(|subject| subject.contains("refund"))
        .collect();
    assert_eq!(refund_mail.len(), 1, "{subjects:?}");
    assert!(
        refund_mail[0].contains("could not be returned"),
        "{subjects:?}"
    );
    assert!(
        subjects
            .iter()
            .all(|subject| !subject.contains("on its way")),
        "the buyer was told a refused refund is on its way: {subjects:?}"
    );
    disable(&pool, &[&sale.seller_endpoint, &sale.buyer_endpoint]).await;
}

/// A refund the rail SETTLES in its answer is told started, then settled — in
/// the transaction that records the answer, before any webhook — and claims its resolution there,
/// so the rail's own later fact for it resolves as a replay that publishes nothing and books
/// nothing.
#[tokio::test]
async fn a_refund_the_rail_settles_at_once_is_told_started_then_settled_once() {
    let Some(pool) = pool().await else { return };
    let sale = cancelled_sale_with(&pool, 6_000, true).await;

    for event_type in [REFUND_STARTED, REFUND_SETTLED] {
        let rows = copies(&pool, event_type, &sale.movement).await;
        assert_eq!(rows.len(), 2, "{event_type} before any webhook: {rows:?}");
        valid(event_type, &rows[0].1);
        assert_eq!(rows[0].1["amount_minor"], json!(sale.charged));
    }
    for topic in [
        format!("money/{}", sale.buyer.id),
        format!("seller/{}", sale.seller),
    ] {
        let started = positions(&pool, &topic, REFUND_STARTED, &sale.movement).await;
        let settled = positions(&pool, &topic, REFUND_SETTLED, &sale.movement).await;
        assert!(
            started.len() == 1 && settled.len() == 1 && started[0] < settled[0],
            "{topic}: started {started:?} must precede settled {settled:?}"
        );
    }
    assert_eq!(
        refunds_pending(&pool, &sale.capture, &sale.movement).await,
        0,
        "settled in the answer: the refund's liability nets to zero"
    );

    // The rail's own fact — the control that there is one — resolves as a replay.
    assert!(
        sale.rail
            .pending()
            .await
            .iter()
            .any(|event| matches!(event.kind, RailEventKind::RefundSettled)),
        "the fake reports the settlement as a fact too"
    );
    assert!(resolve(&pool, &sale.rail).await >= 1, "the fact resolves");
    assert_eq!(copies(&pool, REFUND_SETTLED, &sale.movement).await.len(), 2);
    assert_eq!(copies(&pool, REFUND_STARTED, &sale.movement).await.len(), 2);
    assert_eq!(
        refunds_pending(&pool, &sale.capture, &sale.movement).await,
        0,
        "settled once"
    );
    disable(&pool, &[&sale.seller_endpoint, &sale.buyer_endpoint]).await;
}

/// Sells one capture-lane block of `seller` to a fresh buyer — the first by buy-now, every later
/// one by closing the auction the sale before it opened — lands its capture, and makes its
/// transfer due. Returns the slot and its capture.
async fn sold_and_due(
    pool: &PgPool,
    rail: &Arc<FakeRail>,
    stem: &str,
    seller: &str,
    n: u32,
) -> (String, String) {
    let scope = scope_for(rail);
    let buyer = Ulid::new().to_string();
    let placed = bid(
        pool,
        &scope,
        seller,
        &buyer,
        6_000 + i64::from(n) * 100,
        &format!("{stem}-buy{n}"),
    )
    .await;
    let slot = match placed["outcome"].as_str() {
        Some("won") => placed["slot_id"].as_str().expect("a slot").to_owned(),
        Some("leading") => {
            sqlx::query(
                "UPDATE p_auction.round SET scheduled_close = now() - interval '1 minute'
                  WHERE seller = $1 AND status = 'open'",
            )
            .bind(seller)
            .execute(pool)
            .await
            .expect("the close is due");
            let mut conn = pool.acquire().await.expect("connection");
            let mut tx = conn.begin().await.expect("begin");
            let closed = service::close_due(&mut tx, seller, None)
                .await
                .expect("a close")
                .into_placed()
                .expect("the round was due");
            let effects = ever_now_checkout::sale_facts::fill(&mut tx, closed.effects)
                .await
                .expect("the sale's facts");
            apply(&mut tx, &scope, &effects).await;
            tx.commit().await.expect("commit");
            closed.response["slot_id"]
                .as_str()
                .expect("the close sold")
                .to_owned()
        }
        _ => panic!("neither won nor leading: {placed}"),
    };
    let (capture, _) = capture_of(pool, &slot).await;
    run_rail_jobs(pool, rail, stem).await;
    // Past the refusal window and the newest seller's guard (D92).
    sqlx::query(
        "UPDATE p_auction.slot SET start_at = now() - interval '37 days',
                end_at = now() - interval '30 days' WHERE id = $1",
    )
    .bind(&slot)
    .execute(pool)
    .await
    .expect("the block is long over");
    (slot, capture)
}

/// The `money.transferred` entry for a capture, and what it moved on the seller's position.
async fn transferred(pool: &PgPool, seller: &str, capture: &str) -> (i64, i64) {
    let row = sqlx::query(
        "SELECT e.id, p.amount_minor
           FROM ledger_entry e
           JOIN ledger_posting p ON p.entry_id = e.id
           JOIN ledger_account a ON a.id = p.account_id
          WHERE e.kind = 'money.transferred' AND e.reference LIKE $1 AND a.key = $2",
    )
    .bind(format!("%{capture}%"))
    .bind(format!("seller:{seller}"))
    .fetch_one(pool)
    .await
    .expect("the transfer's entry");
    (row.get("id"), row.get("amount_minor"))
}

async fn payouts_on(pool: &PgPool, topic: &str, after: &str) -> Vec<Value> {
    sqlx::query_scalar(
        "SELECT data FROM ever_now_outbox WHERE topic = $1 AND event_type = $2 AND id > $3 ORDER BY id",
    )
    .bind(topic)
    .bind(PAYOUT_PAID)
    .bind(after)
    .fetch_all(pool)
    .await
    .expect("the outbox")
}

/// A6 and SC-004: each transfer the rail accepts is one `payout.paid` whose lines sum to its amount,
/// whose amount is the ledger's transfer to the cent and whose id is that entry's.
#[tokio::test]
async fn each_transfer_the_rail_accepts_is_one_payout_that_reconciles_with_the_ledger() {
    let Some(pool) = pool().await else { return };
    let stem = unique("pay");
    let rail = test_rail(&stem);
    let scope = scope_for(&rail);
    let seller = unique("mwpaid");
    let account = person(&pool, "payee", Some(&seller)).await;
    list(&pool, &seller, false, Duration::ZERO).await;
    let before = Ulid::new().to_string();
    let topic = format!("money/{}", account.id);
    let sales = [
        sold_and_due(&pool, &rail, &stem, &seller, 1).await,
        sold_and_due(&pool, &rail, &stem, &seller, 2).await,
    ];

    for (_, capture) in &sales {
        let report = ever_now_checkout::transfers::run_transfer(&pool, &scope, capture, &seller)
            .await
            .expect("the transfer job");
        assert!(
            matches!(
                report,
                ever_now_checkout::transfers::TransferReport::Transferred { .. }
            ),
            "{report:?}"
        );
    }
    // Booked, not yet accepted by the rail: nothing is announced.
    assert!(
        payouts_on(&pool, &topic, &before).await.is_empty(),
        "a payout before the rail took it"
    );
    run_rail_jobs(&pool, &rail, &stem).await;

    let paid = payouts_on(&pool, &topic, &before).await;
    assert_eq!(paid.len(), 2, "one payout per transfer: {paid:?}");
    let mut ledger_total = 0;
    for (slot, capture) in &sales {
        let (entry, moved) = transferred(&pool, &seller, capture).await;
        ledger_total += moved;
        let payout = paid
            .iter()
            .find(|data| data["lines"][0]["slot_id"] == json!(slot))
            .unwrap_or_else(|| panic!("no payout names {slot}: {paid:?}"));
        valid(PAYOUT_PAID, payout);
        assert!(lines_reconcile(payout), "the lines do not sum: {payout}");
        assert_eq!(
            payout["payout_id"],
            json!(entry.to_string()),
            "the transfer's entry"
        );
        assert_eq!(
            payout["amount_minor"],
            json!(moved),
            "the ledger's amount, to the cent"
        );
        assert_eq!(payout["lines"][0]["kind"], "sale");
        assert_eq!(payout["lines"][0]["sale"], json!(capture));
        assert_eq!(payout["payee_account"], json!(account.id));
        assert_eq!(payout["workspace_id"], Value::Null);
        assert_eq!(
            payout["platform_entity"],
            json!(scope.platform_entity.as_str())
        );
        assert!(
            !payout.to_string().contains("tr_") && !payout.to_string().contains("acct_"),
            "a rail id on the wire: {payout}"
        );

        // A6's control: the same payout with a line dropped does not reconcile.
        let mut dropped = payout.clone();
        dropped["lines"] = json!([]);
        assert!(!lines_reconcile(&dropped));
        let mut short = payout.clone();
        short["lines"][0]["amount_minor"] = json!(moved - 1);
        assert!(!lines_reconcile(&short), "a line a cent short reconciled");
    }
    // SC-004: the payouts' sum is the ledger's.
    let announced: i64 = paid
        .iter()
        .map(|data| data["amount_minor"].as_i64().unwrap_or(0))
        .sum();
    assert_eq!(announced, ledger_total);

    // Idempotency: the transfer job re-run books nothing and announces nothing.
    for (_, capture) in &sales {
        let again = ever_now_checkout::transfers::run_transfer(&pool, &scope, capture, &seller)
            .await
            .expect("the transfer job again");
        assert!(
            matches!(
                again,
                ever_now_checkout::transfers::TransferReport::Skipped(_)
            ),
            "{again:?}"
        );
    }
    run_rail_jobs(&pool, &rail, &stem).await;
    assert_eq!(payouts_on(&pool, &topic, &before).await.len(), 2);
}

/// US5.2: a workspace's account is paid on the workspace topic once per transfer — not also on its
/// money topic, which the same endpoint owns (two rows would be two event ids for one transfer).
#[tokio::test]
async fn a_workspace_account_s_payout_reaches_the_workspace_topic_once() {
    let Some(pool) = pool().await else { return };
    let stem = unique("pws");
    let rail = test_rail(&stem);
    let scope = scope_for(&rail);
    let (workspace, seller) = workspace_seller(&pool).await;
    let account: String = sqlx::query_scalar("SELECT id FROM account WHERE handle = $1")
        .bind(&seller)
        .fetch_one(&pool)
        .await
        .expect("the account");
    list(&pool, &seller, false, Duration::ZERO).await;
    let mut conn = pool.acquire().await.expect("connection");
    let endpoint = register_for(
        &mut conn,
        Owner::Workspace(&workspace),
        "https://hooks.example.test/workspace-payouts",
        &[PAYOUT_PAID.to_owned()],
    )
    .await
    .expect("the workspace's endpoint")
    .endpoint
    .id;
    drop(conn);
    let before = Ulid::new().to_string();
    let (slot, capture) = sold_and_due(&pool, &rail, &stem, &seller, 1).await;
    ever_now_checkout::transfers::run_transfer(&pool, &scope, &capture, &seller)
        .await
        .expect("the transfer job");
    run_rail_jobs(&pool, &rail, &stem).await;

    let on_workspace = payouts_on(&pool, &format!("workspace/{workspace}"), &before).await;
    assert_eq!(on_workspace.len(), 1, "{on_workspace:?}");
    valid(PAYOUT_PAID, &on_workspace[0]);
    assert_eq!(on_workspace[0]["workspace_id"], json!(workspace));
    assert_eq!(on_workspace[0]["payee_account"], json!(account));
    assert_eq!(on_workspace[0]["lines"][0]["slot_id"], json!(slot));
    assert!(
        payouts_on(&pool, &format!("money/{account}"), &before)
            .await
            .is_empty(),
        "the same transfer was also written on the account's money topic"
    );
    let heard: Vec<(String, String)> = delivered(&pool, &endpoint)
        .await
        .into_iter()
        .filter(|(event_type, _)| event_type == PAYOUT_PAID)
        .collect();
    assert_eq!(
        heard,
        vec![(PAYOUT_PAID.to_owned(), format!("workspace/{workspace}"))],
        "the workspace's endpoint is posted the payout once"
    );
    disable(&pool, &[&endpoint]).await;
}

// ── Claims, payees and transfers ───────────────────────────────────────────────────────────────────────────

/// A rail that forwards to a fake one, except for the transfers a test scripts: the first one
/// waits at a gate until released, or every one gets a fixed answer.
struct Scripted {
    inner: Arc<FakeRail>,
    entered: Arc<tokio::sync::Notify>,
    release: Arc<tokio::sync::Notify>,
    gate: bool,
    gated: std::sync::atomic::AtomicBool,
    answer: std::sync::Mutex<Option<ever_now_payments_api::RailError>>,
    /// Answers every refund `Settled` at once, as a rail that settles synchronously does.
    settle_refunds: std::sync::atomic::AtomicBool,
}

impl Scripted {
    fn new(inner: &Arc<FakeRail>, gate: bool) -> Self {
        Self {
            inner: Arc::clone(inner),
            entered: Arc::new(tokio::sync::Notify::new()),
            release: Arc::new(tokio::sync::Notify::new()),
            gate,
            gated: std::sync::atomic::AtomicBool::new(false),
            answer: std::sync::Mutex::new(None),
            settle_refunds: std::sync::atomic::AtomicBool::new(false),
        }
    }

    fn answering(inner: &Arc<FakeRail>, error: ever_now_payments_api::RailError) -> Self {
        let scripted = Self::new(inner, false);
        *scripted.answer.lock().expect("lock") = Some(error);
        scripted
    }

    fn context(self: &Arc<Self>) -> RailContext {
        RailContext {
            rail: Arc::clone(self) as Arc<dyn PaymentRail>,
            outcomes: Vec::new(),
            checkout: None,
        }
    }
}

#[async_trait::async_trait]
impl PaymentRail for Scripted {
    fn rail(&self) -> &ever_now_core::Rail {
        self.inner.rail()
    }
    async fn authorize(
        &self,
        request: ever_now_payments_api::AuthorizeRequest,
    ) -> Result<ever_now_payments_api::RailHold, ever_now_payments_api::RailError> {
        self.inner.authorize(request).await
    }
    async fn capture(
        &self,
        request: ever_now_payments_api::CaptureRequest,
    ) -> Result<ever_now_payments_api::RailCapture, ever_now_payments_api::RailError> {
        self.inner.capture(request).await
    }
    async fn release(
        &self,
        request: ever_now_payments_api::ReleaseRequest,
    ) -> Result<(), ever_now_payments_api::RailError> {
        self.inner.release(request).await
    }
    async fn refund(
        &self,
        request: ever_now_payments_api::RefundRequest,
    ) -> Result<ever_now_payments_api::RailRefund, ever_now_payments_api::RailError> {
        let mut refund = self.inner.refund(request).await?;
        if self.settle_refunds.load(Ordering::SeqCst) {
            refund.status = ever_now_payments_api::RefundStatus::Settled;
        }
        Ok(refund)
    }
    async fn transfer(
        &self,
        request: ever_now_payments_api::TransferRequest,
    ) -> Result<ever_now_payments_api::RailTransfer, ever_now_payments_api::RailError> {
        let scripted = self.answer.lock().expect("lock").clone();
        if let Some(error) = scripted {
            return Err(error);
        }
        if self.gate && !self.gated.swap(true, Ordering::SeqCst) {
            self.entered.notify_one();
            self.release.notified().await;
        }
        self.inner.transfer(request).await
    }
    async fn payout(
        &self,
        request: ever_now_payments_api::PayoutRequest,
    ) -> Result<ever_now_payments_api::RailPayout, ever_now_payments_api::RailError> {
        self.inner.payout(request).await
    }
}

/// The waiting transfer job of `capture`.
async fn transfer_job(pool: &PgPool, capture: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT id FROM ever_now_job
          WHERE kind = 'money.rail' AND payload->>'op' = 'transfer'
            AND payload->>'movement_key' LIKE $1 AND completed_at IS NULL
          ORDER BY id DESC LIMIT 1",
    )
    .bind(format!("%{capture}%"))
    .fetch_one(pool)
    .await
    .expect("the transfer's rail job")
}

/// A personal seller with a capture-lane listing, and one sale of it whose transfer is booked.
/// Returns the seller's account, its handle, the slot, the capture and the transfer's rail job.
async fn transfer_booked(
    pool: &PgPool,
    rail: &Arc<FakeRail>,
    stem: &str,
) -> (Account, String, String, String, i64) {
    let seller = unique("mwrace");
    let account = person(pool, "payee", Some(&seller)).await;
    list(pool, &seller, false, Duration::ZERO).await;
    let (slot, capture) = sold_and_due(pool, rail, stem, &seller, 1).await;
    let report =
        ever_now_checkout::transfers::run_transfer(pool, &scope_for(rail), &capture, &seller)
            .await
            .expect("the transfer job");
    assert!(
        matches!(
            report,
            ever_now_checkout::transfers::TransferReport::Transferred { .. }
        ),
        "{report:?}"
    );
    let job = transfer_job(pool, &capture).await;
    (account, seller, slot, capture, job)
}

/// A rail job whose claim is taken over while it waits on the rail — the
/// takeover calls the rail under the same key, records the transfer and announces it — writes
/// NOTHING when it comes back: one `payout.paid`, one completion. The control is the takeover's
/// own run, which announces the payout once.
#[tokio::test]
async fn a_rail_job_taken_over_mid_call_announces_its_payout_once() {
    let Some(pool) = pool().await else { return };
    let stem = unique("prace");
    let rail = test_rail(&stem);
    let scope = scope_for(&rail);
    let (account, _, _, _, job) = transfer_booked(&pool, &rail, &stem).await;
    let topic = format!("money/{}", account.id);
    let before = Ulid::new().to_string();

    // Worker A claims the job and stops at the rail.
    let gated = Arc::new(Scripted::new(&rail, true));
    let first = {
        let (pool, scope, context) = (pool.clone(), scope.clone(), gated.context());
        tokio::spawn(async move { run_one(&pool, &scope, &context, job).await })
    };
    tokio::time::timeout(std::time::Duration::from_secs(30), gated.entered.notified())
        .await
        .expect("worker A reached the rail");
    // Five minutes pass in A's call: its claim is stale, and worker B takes the job over.
    sqlx::query(
        "UPDATE ever_now_job SET claimed_at = claimed_at - interval '6 minutes' WHERE id = $1",
    )
    .bind(job)
    .execute(&pool)
    .await
    .expect("A's claim goes stale");
    let takeover = run_one(&pool, &scope, &rail_context(&rail), job)
        .await
        .expect("worker B runs");
    assert_eq!(takeover.completed, 1, "{takeover:?}");
    assert_eq!(
        payouts_on(&pool, &topic, &before).await.len(),
        1,
        "the takeover announces the payout"
    );

    // A's call returns — the rail replays the same transfer under the same key.
    gated.release.notify_one();
    let late = first.await.expect("worker A").expect("worker A runs");
    assert_eq!(
        (late.completed, late.parked),
        (0, 0),
        "the slow run completed or parked a job it no longer held: {late:?}"
    );
    let paid = payouts_on(&pool, &topic, &before).await;
    assert_eq!(
        paid.len(),
        1,
        "the slow run announced the payout again: {paid:?}"
    );
    let completions: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM ever_now_job WHERE id = $1 AND completed_at IS NOT NULL",
    )
    .bind(job)
    .fetch_one(&pool)
    .await
    .expect("the job");
    assert_eq!(completions, 1);
}

/// A transfer whose payee is an account id with no account row is still paid
/// by the dispatcher (it treats a well-formed id as the account), so its payout is announced on
/// that id's money topic, with no workspace.
#[tokio::test]
async fn a_transfer_to_an_account_id_with_no_row_is_announced_to_that_id() {
    let Some(pool) = pool().await else { return };
    let stem = unique("pbare");
    let rail = test_rail(&stem);
    let scope = scope_for(&rail);
    let seller = unique("mwbare");
    person(&pool, "bareseller", Some(&seller)).await;
    list(&pool, &seller, false, Duration::ZERO).await;
    let (slot, capture) = sold_and_due(&pool, &rail, &stem, &seller, 1).await;
    let payee = Ulid::new().to_string();
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    apply(
        &mut tx,
        &scope,
        &ever_now_plugin_api::Effects::none().money(ever_now_core::MoneyCommand::Transfer {
            payee: payee.clone(),
            amount: Money::from_minor(1_000, Currency::Usd),
            source_capture: capture.clone(),
            idempotency_key: format!("{stem}-bare"),
        }),
    )
    .await;
    tx.commit().await.expect("commit");
    run_rail_jobs(&pool, &rail, &stem).await;

    let paid = payouts_on(&pool, &format!("money/{payee}"), "").await;
    assert_eq!(paid.len(), 1, "{paid:?}");
    valid(PAYOUT_PAID, &paid[0]);
    assert_eq!(paid[0]["payee_account"], json!(payee));
    assert_eq!(paid[0]["workspace_id"], Value::Null);
    assert_eq!(paid[0]["amount_minor"], 1_000);
    assert_eq!(paid[0]["lines"][0]["slot_id"], json!(slot));
    assert!(lines_reconcile(&paid[0]));
}

/// A transfer the rail declines, fails for good, or leaves unanswered at the
/// attempt cap (parked) announces no payout. The control: the same seller's next transfer, which
/// the rail accepts, announces exactly one.
#[tokio::test]
async fn a_transfer_the_rail_does_not_accept_announces_no_payout() {
    use ever_now_payments_api::RailError;
    let Some(pool) = pool().await else { return };
    let stem = unique("prefused");
    let rail = test_rail(&stem);
    let scope = scope_for(&rail);
    let seller = unique("mwrefused");
    let account = person(&pool, "refused", Some(&seller)).await;
    list(&pool, &seller, false, Duration::ZERO).await;
    let topic = format!("money/{}", account.id);
    let before = Ulid::new().to_string();

    let cases = [
        (
            RailError::Declined {
                reason: "the payee's account refused it".to_owned(),
            },
            ever_now_db::rail_calls::STATE_DECLINED,
        ),
        (
            RailError::Permanent {
                message: "the payee cannot receive".to_owned(),
            },
            ever_now_db::rail_calls::STATE_FAILED_PERMANENT,
        ),
        (
            RailError::Retryable {
                message: "the rail is down".to_owned(),
            },
            ever_now_db::rail_calls::STATE_PARKED,
        ),
    ];
    for (n, (answer, state)) in (1_u32..).zip(cases) {
        let (_, capture) = sold_and_due(&pool, &rail, &stem, &seller, n).await;
        ever_now_checkout::transfers::run_transfer(&pool, &scope, &capture, &seller)
            .await
            .expect("the transfer job");
        let job = transfer_job(&pool, &capture).await;
        let refusing = Arc::new(Scripted::answering(&rail, answer.clone()));
        if matches!(answer, RailError::Retryable { .. }) {
            // The last attempt the cap allows: unanswered again, it parks.
            let first = run_one(&pool, &scope, &refusing.context(), job)
                .await
                .expect("a run");
            assert_eq!(first.released, 1, "{first:?}");
            sqlx::query(
                "UPDATE ever_now_rail_call SET attempts = $2
                  WHERE movement_key = (SELECT payload->>'movement_key' FROM ever_now_job WHERE id = $1)",
            )
            .bind(job)
            .bind(ever_now_worker::rail::MAX_ATTEMPTS - 1)
            .execute(&pool)
            .await
            .expect("near the cap");
            sqlx::query("UPDATE ever_now_job SET run_at = now(), claimed_at = NULL WHERE id = $1")
                .bind(job)
                .execute(&pool)
                .await
                .expect("due again");
        }
        let report = run_one(&pool, &scope, &refusing.context(), job)
            .await
            .expect("a run");
        assert_eq!(report.parked, 1, "{answer:?}: {report:?}");
        let recorded: String = sqlx::query_scalar(
            "SELECT state FROM ever_now_rail_call
              WHERE movement_key = (SELECT payload->>'movement_key' FROM ever_now_job WHERE id = $1)",
        )
        .bind(job)
        .fetch_one(&pool)
        .await
        .expect("the call");
        assert_eq!(recorded, state, "{answer:?}");
        assert!(
            payouts_on(&pool, &topic, &before).await.is_empty(),
            "a transfer the rail did not accept was announced ({answer:?})"
        );
    }

    // The control: accepted, announced once.
    let (_, capture) = sold_and_due(&pool, &rail, &stem, &seller, 4).await;
    ever_now_checkout::transfers::run_transfer(&pool, &scope, &capture, &seller)
        .await
        .expect("the transfer job");
    run_rail_jobs(&pool, &rail, &stem).await;
    assert_eq!(payouts_on(&pool, &topic, &before).await.len(), 1);
}

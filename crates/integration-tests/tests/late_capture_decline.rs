// SPDX-License-Identifier: Apache-2.0
//! A capture the rail ACCEPTED and then declined.
//!
//! On Ever Pay's direct pipe the capture call is answered when the sale's flow is opened: the
//! money is authorized on the seller's account only when the slot starts, and a card that refuses
//! then is learnt by webhook, after the sale booked its capture and its settle (Ever Now's fees among
//! them). This drives the worker's resolution of that late fact through the real dispatcher and
//! ledger: the capture's rail call becomes `declined`, its optimistic entries — the settle with it —
//! are reversed, and the block is voided and cancelled, once. A redelivered fact changes nothing.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ever_now_core::{Currency, Money};
use ever_now_db::{PgPool, apply as apply_migrations, connect, core_migration_set};
use ever_now_payments_api::{PaymentRail, RailEvent, RailEventKind, RailOutcomes, RailRef};
use ever_now_plugin_auction::{MANIFEST as AUCTION, engine, service, store};
use ever_now_plugin_host::MoneyScope;
use ever_now_plugin_payments_fake::FakeRail;
use ever_now_worker::{RailContext, run_one};
use sqlx::Acquire as _;
use time::{Duration, OffsetDateTime};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn unique(label: &str) -> String {
    format!(
        "{label}-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        eprintln!("SKIP late_capture_decline: DATABASE_URL is unset");
        return None;
    };
    // With a database named, every failure is a FAILURE: a migration that does not apply must
    // not turn the test into a silent skip.
    let pool = connect(&url, 4)
        .await
        .expect("DATABASE_URL is set but unreachable");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations apply");
    for set in ever_now_api::plugins::migration_sets() {
        apply_migrations(&pool, &set)
            .await
            .unwrap_or_else(|error| panic!("plugin migrations `{}` apply: {error}", set.schema));
    }
    Some(pool)
}

/// A sale on the ordinary lane — settled at the sale, so Ever Now's fees are booked with it — under a
/// rail of the test's own, and its slot id and capture reference.
async fn a_settled_sale(pool: &PgPool, scope: &MoneyScope, seller: &str) -> (String, String) {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    store::upsert_listing(
        &mut tx,
        seller,
        Duration::hours(1),
        Money::from_minor(6_000, Currency::Usd),
        Duration::ZERO,
        false,
    )
    .await
    .expect("listing");
    tx.commit().await.expect("commit");
    let mut tx = conn.begin().await.expect("begin");
    let placed = service::place_bid(
        &mut tx,
        seller,
        &engine::BidRequest {
            bidder: ulid::Ulid::new().to_string(),
            amount: Money::from_minor(6_000, Currency::Usd),
            idempotency_key: unique("k"),
            rail_hold: None,
            buyer_fee: None,
        },
        OffsetDateTime::now_utc(),
        &engine::AuctionPolicy::defaults(),
    )
    .await
    .expect("bid");
    ever_now_plugin_host::apply(
        &mut tx,
        AUCTION.id,
        AUCTION.capabilities,
        scope,
        &placed.effects,
    )
    .await
    .expect("apply");
    tx.commit().await.expect("commit");
    let slot_id = placed.response["slot_id"]
        .as_str()
        .expect("slot id")
        .to_owned();
    let capture_ref: String =
        sqlx::query_scalar("SELECT capture_ref FROM p_auction.slot WHERE id = $1")
            .bind(&slot_id)
            .fetch_one(&mut *conn)
            .await
            .expect("capture ref");
    (slot_id, capture_ref)
}

/// What the ledger says the seller is owed for their sales — the settle's credit, net of the fee.
async fn seller_owed(pool: &PgPool, seller: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT COALESCE(SUM(-p.amount_minor), 0)::BIGINT
           FROM ledger_posting p JOIN ledger_account a ON a.id = p.account_id
          WHERE a.key = $1",
    )
    .bind(format!("seller:{seller}"))
    .fetch_one(pool)
    .await
    .expect("the seller's balance")
}

async fn capture_call(pool: &PgPool, capture_ref: &str) -> (String, Option<String>) {
    sqlx::query_as("SELECT state, rail_ref FROM ever_now_rail_call WHERE movement_key = $1")
        .bind(engine::capture_movement_key(capture_ref))
        .fetch_one(pool)
        .await
        .expect("the capture's rail call")
}

async fn cancellations(pool: &PgPool, slot_id: &str) -> Vec<serde_json::Value> {
    sqlx::query_scalar(
        "SELECT data FROM ever_now_outbox WHERE event_type = $1 AND data->>'slot_id' = $2",
    )
    .bind(engine::SLOT_CANCELLED)
    .bind(slot_id)
    .fetch_all(pool)
    .await
    .expect("cancellations")
}

#[tokio::test]
async fn a_capture_declined_after_the_rail_accepted_it_voids_the_block_and_reverses_the_fees() {
    let Some(pool) = pool().await else { return };
    let name = ever_now_core::Rail::new(format!("fake-{}", unique("late"))).expect("a rail key");
    let rail = Arc::new(FakeRail::named(name.clone()));
    let scope = MoneyScope::from_parts(None, Some(name.as_str())).expect("a scope");
    let context = RailContext {
        rail: Arc::clone(&rail) as Arc<dyn PaymentRail>,
        outcomes: vec![Arc::clone(&rail) as Arc<dyn RailOutcomes>],
        checkout: None,
    };
    let seller = unique("wlate");
    let (slot_id, capture_ref) = a_settled_sale(&pool, &scope, &seller).await;

    // The capture is dispatched and the rail ACCEPTS it — as Ever Pay does when it opens the flow.
    let job: i64 = sqlx::query_scalar(
        "SELECT id FROM ever_now_job WHERE kind = 'money.rail' AND payload->>'movement_key' = $1",
    )
    .bind(engine::capture_movement_key(&capture_ref))
    .fetch_one(&pool)
    .await
    .expect("the capture's rail job");
    let report = run_one(&pool, &scope, &context, job)
        .await
        .expect("the dispatcher runs");
    assert_eq!(report.completed, 1, "{report:?}");
    let (state, rail_ref) = capture_call(&pool, &capture_ref).await;
    assert_eq!(state, "succeeded");
    // The control the reversal is measured against: the settle booked the seller's net.
    let owed = seller_owed(&pool, &seller).await;
    assert!(owed > 0, "the sale booked nothing for the seller: {owed}");

    // The slot starts and the card refuses: the late fact reaches the worker.
    let fact = RailEvent {
        reference: RailRef::new(name.clone(), rail_ref.expect("the rail's handle")),
        kind: RailEventKind::CaptureFailed {
            reason: "card_declined".to_owned(),
        },
        occurred_at: OffsetDateTime::now_utc(),
        raw: serde_json::json!({}),
    };
    let resolved =
        ever_now_worker::rail::resolve_event_batch(&pool, &scope, &name, vec![fact.clone()]).await;
    assert_eq!(resolved.len(), 1, "the fact was not resolved");
    assert_eq!(capture_call(&pool, &capture_ref).await.0, "declined");
    assert_eq!(
        seller_owed(&pool, &seller).await,
        0,
        "the settle — the seller's net and Ever Now's fees — was not reversed"
    );

    // The block's end job was made due by the decline: running it voids and cancels the block.
    let ended: i64 = sqlx::query_scalar(
        "SELECT id FROM ever_now_job WHERE kind = $1 AND payload->>'capture_ref' = $2
           AND completed_at IS NULL ORDER BY id DESC LIMIT 1",
    )
    .bind(engine::ENDED_JOB)
    .bind(&capture_ref)
    .fetch_one(&pool)
    .await
    .expect("the block's end job");
    let report = run_one(&pool, &MoneyScope::launch_defaults(), &context, ended)
        .await
        .expect("the worker runs");
    assert_eq!(
        report.completed, 1,
        "the end job was not due at once: {report:?}"
    );
    let cancelled = cancellations(&pool, &slot_id).await;
    assert_eq!(cancelled.len(), 1, "{cancelled:?}");
    assert_eq!(cancelled[0]["why"], "capture_declined");
    let window = &cancelled[0]["slot_window"];
    assert!(
        window["start"].is_string() && window["end"].is_string(),
        "the mail to both sides has no hour to name: {window}"
    );

    // A redelivered fact is a replay: acknowledged, and nothing reversed twice.
    let again = ever_now_worker::rail::resolve_event_batch(&pool, &scope, &name, vec![fact]).await;
    assert_eq!(again.len(), 1, "a replay is acknowledged");
    assert_eq!(seller_owed(&pool, &seller).await, 0);
    assert_eq!(cancellations(&pool, &slot_id).await.len(), 1);
}

/// A `failed` fact for a capture whose call is ALREADY declined —
/// refused by another path first — is acknowledged as done, not refused on every redelivery, and
/// it reverses nothing a second time.
#[tokio::test]
async fn a_failed_fact_for_an_already_declined_capture_is_acknowledged_once_and_moves_nothing() {
    let Some(pool) = pool().await else { return };
    let name = ever_now_core::Rail::new(format!("fake-{}", unique("gone"))).expect("a rail key");
    let rail = Arc::new(FakeRail::named(name.clone()));
    let scope = MoneyScope::from_parts(None, Some(name.as_str())).expect("a scope");
    let context = RailContext {
        rail: Arc::clone(&rail) as Arc<dyn PaymentRail>,
        outcomes: vec![Arc::clone(&rail) as Arc<dyn RailOutcomes>],
        checkout: None,
    };
    let seller = unique("wgone");
    let (_slot_id, capture_ref) = a_settled_sale(&pool, &scope, &seller).await;
    let job: i64 = sqlx::query_scalar(
        "SELECT id FROM ever_now_job WHERE kind = 'money.rail' AND payload->>'movement_key' = $1",
    )
    .bind(engine::capture_movement_key(&capture_ref))
    .fetch_one(&pool)
    .await
    .expect("the capture's rail job");
    run_one(&pool, &scope, &context, job)
        .await
        .expect("the dispatcher runs");
    let (_, rail_ref) = capture_call(&pool, &capture_ref).await;
    // Another path refused the capture first: its call is `declined`.
    sqlx::query("UPDATE ever_now_rail_call SET state = 'declined' WHERE movement_key = $1")
        .bind(engine::capture_movement_key(&capture_ref))
        .execute(&pool)
        .await
        .expect("decline the call");
    let owed = seller_owed(&pool, &seller).await;

    let fact = RailEvent {
        reference: RailRef::new(name.clone(), rail_ref.expect("the rail's handle")),
        kind: RailEventKind::CaptureFailed {
            reason: "card_declined".to_owned(),
        },
        occurred_at: OffsetDateTime::now_utc(),
        raw: serde_json::json!({}),
    };
    for _ in 0..2 {
        let resolved =
            ever_now_worker::rail::resolve_event_batch(&pool, &scope, &name, vec![fact.clone()])
                .await;
        assert_eq!(
            resolved.len(),
            1,
            "the fact must be acknowledged, not refused"
        );
    }
    assert_eq!(capture_call(&pool, &capture_ref).await.0, "declined");
    assert_eq!(
        seller_owed(&pool, &seller).await,
        owed,
        "an already-declined capture's fact must move nothing"
    );
}

/// An escrowed sale whose block starts hours later, its capture ACCEPTED by the rail, and the
/// buyer's cancellation applied: the refund's rail job is queued, not yet run.
struct Cancelled {
    name: ever_now_core::Rail,
    scope: MoneyScope,
    context: RailContext,
    buyer: String,
    seller: String,
    capture_ref: String,
    rail_ref: String,
    refund: String,
}

async fn rail_job(pool: &PgPool, movement_key: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT id FROM ever_now_job WHERE kind = 'money.rail' AND payload->>'movement_key' = $1",
    )
    .bind(movement_key)
    .fetch_one(pool)
    .await
    .unwrap_or_else(|error| panic!("no rail job for `{movement_key}`: {error}"))
}

async fn a_cancelled_sale(pool: &PgPool, label: &str) -> Cancelled {
    let name = ever_now_core::Rail::new(format!("fake-{}", unique(label))).expect("a rail key");
    let rail = Arc::new(FakeRail::named(name.clone()));
    let scope = MoneyScope::from_parts(None, Some(name.as_str())).expect("a scope");
    let context = RailContext {
        rail: Arc::clone(&rail) as Arc<dyn PaymentRail>,
        outcomes: vec![Arc::clone(&rail) as Arc<dyn RailOutcomes>],
        checkout: None,
    };
    let seller = unique(&format!("w{label}"));
    let buyer = ulid::Ulid::new().to_string();

    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    store::upsert_listing(
        &mut tx,
        &seller,
        Duration::hours(4),
        Money::from_minor(6_000, Currency::Usd),
        Duration::hours(3),
        true,
    )
    .await
    .expect("listing");
    tx.commit().await.expect("commit");
    let mut tx = conn.begin().await.expect("begin");
    let placed = service::place_bid(
        &mut tx,
        &seller,
        &engine::BidRequest {
            bidder: buyer.clone(),
            amount: Money::from_minor(6_000, Currency::Usd),
            idempotency_key: unique("k"),
            rail_hold: None,
            buyer_fee: None,
        },
        OffsetDateTime::now_utc(),
        &engine::AuctionPolicy::defaults(),
    )
    .await
    .expect("bid");
    ever_now_plugin_host::apply(
        &mut tx,
        AUCTION.id,
        AUCTION.capabilities,
        &scope,
        &placed.effects,
    )
    .await
    .expect("apply");
    tx.commit().await.expect("commit");
    let slot_id = placed.response["slot_id"]
        .as_str()
        .expect("slot id")
        .to_owned();
    let capture_ref: String =
        sqlx::query_scalar("SELECT capture_ref FROM p_auction.slot WHERE id = $1")
            .bind(&slot_id)
            .fetch_one(&mut *conn)
            .await
            .expect("capture ref");
    drop(conn);

    // The rail accepts the capture (as Ever Pay does when it opens the flow).
    let job = rail_job(pool, &engine::capture_movement_key(&capture_ref)).await;
    let report = run_one(pool, &scope, &context, job)
        .await
        .expect("the dispatcher runs");
    assert_eq!(report.completed, 1, "{report:?}");
    let (state, rail_ref) = capture_call(pool, &capture_ref).await;
    assert_eq!(state, "succeeded");

    // The buyer cancels before the start: the refund is queued.
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let cancelled = service::cancel_before_start(&mut tx, &slot_id, &buyer)
        .await
        .expect("cancelled before its start");
    ever_now_plugin_host::apply(
        &mut tx,
        AUCTION.id,
        AUCTION.capabilities,
        &scope,
        &cancelled.effects,
    )
    .await
    .expect("apply");
    let pending = store::lock_slot(&mut tx, &slot_id)
        .await
        .expect("read")
        .expect("the slot");
    let refund = engine::cancellation_refund_money(&pending.pending).movement_key();
    tx.commit().await.expect("commit");
    Cancelled {
        name,
        scope,
        context,
        buyer,
        seller,
        capture_ref,
        rail_ref: rail_ref.expect("the rail's handle"),
        refund,
    }
}

/// This sale's postings: the buyer's and the seller's accounts only, so other tests' entries in a
/// shared database do not count.
async fn postings(pool: &PgPool, sale: &Cancelled) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM ledger_posting p JOIN ledger_account a ON a.id = p.account_id
          WHERE strpos(a.key, $1) > 0 OR strpos(a.key, $2) > 0",
    )
    .bind(&sale.buyer)
    .bind(&sale.seller)
    .fetch_one(pool)
    .await
    .expect("this sale's postings")
}

fn late_decline(sale: &Cancelled) -> RailEvent {
    RailEvent {
        reference: RailRef::new(sale.name.clone(), sale.rail_ref.clone()),
        kind: RailEventKind::CaptureFailed {
            reason: "card_declined".to_owned(),
        },
        occurred_at: OffsetDateTime::now_utc(),
        raw: serde_json::json!({}),
    }
}

async fn resolve_late_decline(pool: &PgPool, sale: &Cancelled) -> usize {
    ever_now_worker::rail::resolve_event_batch(
        pool,
        &sale.scope,
        &sale.name,
        vec![late_decline(sale)],
    )
    .await
    .len()
}

async fn set_state(pool: &PgPool, movement_key: &str, state: &str) {
    sqlx::query("UPDATE ever_now_rail_call SET state = $2 WHERE movement_key = $1")
        .bind(movement_key)
        .bind(state)
        .execute(pool)
        .await
        .expect("set the call's state");
}

/// The card is refused at the slot's start, the `charge.failed` delivery
/// waits, and meanwhile the buyer cancels and is REFUNDED in full. When the late fact arrives, the
/// refund has already returned the money: the worker acknowledges it and reverses nothing on top
/// (otherwise the buyer is credited twice — once by the refund, once by the reversal).
#[tokio::test]
async fn a_late_decline_for_a_capture_a_refund_already_returned_moves_nothing() {
    let Some(pool) = pool().await else { return };
    let sale = a_cancelled_sale(&pool, "refd").await;
    let job = rail_job(&pool, &sale.refund).await;
    let report = run_one(&pool, &sale.scope, &sale.context, job)
        .await
        .expect("the refund runs");
    assert_eq!(
        report.completed, 1,
        "the control: the refund went through: {report:?}"
    );

    let before = postings(&pool, &sale).await;
    assert_eq!(resolve_late_decline(&pool, &sale).await, 1, "acknowledged");
    assert_eq!(
        postings(&pool, &sale).await,
        before,
        "the refunded capture was reversed a second time"
    );
    assert_eq!(capture_call(&pool, &sale.capture_ref).await.0, "succeeded");
}

/// A refund still being decided (in flight at the rail) is waited for —
/// the late decline is not resolved and moves nothing — and once the refund has returned the money
/// the decline is acknowledged with nothing more moved.
#[tokio::test]
async fn a_late_decline_waits_for_a_refund_still_being_decided() {
    let Some(pool) = pool().await else { return };
    let sale = a_cancelled_sale(&pool, "undc").await;
    let job = rail_job(&pool, &sale.refund).await;
    run_one(&pool, &sale.scope, &sale.context, job)
        .await
        .expect("the refund runs");
    // As if the refund's answer had not come back yet.
    set_state(&pool, &sale.refund, "in_flight").await;
    let before = postings(&pool, &sale).await;
    assert_eq!(
        resolve_late_decline(&pool, &sale).await,
        0,
        "a decline resolved while a refund of the same capture was undecided"
    );
    assert_eq!(postings(&pool, &sale).await, before);
    assert_eq!(capture_call(&pool, &sale.capture_ref).await.0, "succeeded");

    set_state(&pool, &sale.refund, "succeeded").await;
    assert_eq!(resolve_late_decline(&pool, &sale).await, 1);
    assert_eq!(
        postings(&pool, &sale).await,
        before,
        "nothing reversed on top of the refund"
    );
}

/// The decline's side: while a refund's phase one holds the capture's row
/// (FOR SHARE) and records the refund, the late decline WAITS for it — and then sees the refund it
/// recorded, instead of deciding from what was committed before and reversing the capture under
/// the refund (the buyer credited twice).
#[tokio::test]
async fn a_late_decline_waits_while_a_refund_of_its_capture_is_being_recorded() {
    let Some(pool) = pool().await else { return };
    let sale = a_cancelled_sale(&pool, "lkdc").await;
    let job = rail_job(&pool, &sale.refund).await;
    run_one(&pool, &sale.scope, &sale.context, job)
        .await
        .expect("the refund runs");
    // Before: as far as anything committed says, no refund of this capture stands.
    set_state(&pool, &sale.refund, "declined").await;
    let capture = engine::capture_movement_key(&sale.capture_ref);
    let before = postings(&pool, &sale).await;

    // A refund's phase one: the capture held FOR SHARE while the refund is recorded.
    let mut phase_one = pool.begin().await.expect("begin");
    sqlx::query("SELECT 1 FROM ever_now_rail_call WHERE movement_key = $1 FOR SHARE")
        .bind(&capture)
        .execute(&mut *phase_one)
        .await
        .expect("hold the capture as a refund's phase one does");
    sqlx::query("UPDATE ever_now_rail_call SET state = 'in_flight' WHERE movement_key = $1")
        .bind(&sale.refund)
        .execute(&mut *phase_one)
        .await
        .expect("the refund is recorded");
    let decline = tokio::spawn({
        let (pool, scope, name, event) = (
            pool.clone(),
            sale.scope.clone(),
            sale.name.clone(),
            late_decline(&sale),
        );
        async move {
            ever_now_worker::rail::resolve_event_batch(&pool, &scope, &name, vec![event])
                .await
                .len()
        }
    });
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    phase_one.commit().await.expect("phase one commits");
    let resolved = decline.await.expect("the decline task");
    assert_eq!(
        resolved, 0,
        "the decline decided from before the refund was recorded and reversed under it"
    );
    assert_eq!(
        postings(&pool, &sale).await,
        before,
        "the capture was reversed under the refund"
    );
    assert_eq!(capture_call(&pool, &sale.capture_ref).await.0, "succeeded");
}

/// The refund's side: while a late decline holds the capture's row (FOR
/// UPDATE), the refund's phase one WAITS; when the decline commits the capture as declined, the
/// refund is not sent — the decline already returned the money.
#[tokio::test]
async fn a_refund_waits_while_its_capture_is_being_declined() {
    let Some(pool) = pool().await else { return };
    let sale = a_cancelled_sale(&pool, "lkrf").await;
    let capture = engine::capture_movement_key(&sale.capture_ref);
    let mut holder = pool.begin().await.expect("begin");
    sqlx::query("SELECT 1 FROM ever_now_rail_call WHERE movement_key = $1 FOR UPDATE")
        .bind(&capture)
        .execute(&mut *holder)
        .await
        .expect("hold the capture as a decline does");
    let job = rail_job(&pool, &sale.refund).await;
    let refund = tokio::spawn({
        let (pool, scope, context) = (pool.clone(), sale.scope.clone(), sale.context.clone());
        async move { run_one(&pool, &scope, &context, job).await }
    });
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    assert!(
        !refund.is_finished(),
        "the refund read its capture while a decline of it was being decided"
    );
    sqlx::query("UPDATE ever_now_rail_call SET state = 'declined' WHERE movement_key = $1")
        .bind(&capture)
        .execute(&mut *holder)
        .await
        .expect("the decline lands");
    holder.commit().await.expect("commit");
    let report = refund
        .await
        .expect("the refund task")
        .expect("the dispatcher runs");
    assert_eq!(
        report.completed, 0,
        "a refund of a declined capture was sent: {report:?}"
    );
    let refund_state: Option<String> =
        sqlx::query_scalar("SELECT state FROM ever_now_rail_call WHERE movement_key = $1")
            .bind(&sale.refund)
            .fetch_optional(&pool)
            .await
            .expect("read");
    assert_ne!(
        refund_state.as_deref(),
        Some("succeeded"),
        "{refund_state:?}"
    );
}

/// A refund whose capture the late decline already refused for good is
/// parked on its FIRST run — and so reversed at once — instead of waiting eight attempts with its
/// optimistic entry standing on top of the decline's reversal.
#[tokio::test]
async fn a_refund_of_a_declined_capture_parks_at_once() {
    let Some(pool) = pool().await else { return };
    let sale = a_cancelled_sale(&pool, "prk").await;
    // The decline lands first: no refund of the capture exists yet, so it reverses the sale.
    assert_eq!(resolve_late_decline(&pool, &sale).await, 1);
    assert_eq!(capture_call(&pool, &sale.capture_ref).await.0, "declined");
    let job = rail_job(&pool, &sale.refund).await;
    let report = run_one(&pool, &sale.scope, &sale.context, job)
        .await
        .expect("the dispatcher runs");
    assert_eq!(
        report.parked, 1,
        "a refund of a declined capture waited instead of parking: {report:?}"
    );
    assert_eq!(report.completed, 0, "{report:?}");
    // The park reverses the refund's own optimistic entry — exactly once
    // (the decline already reversed the capture; nothing reverses the refund on top of that).
    let reversals: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ledger_entry r
           JOIN ledger_entry e
             ON e.id = (SELECT (payload->>'entry_id')::BIGINT FROM ever_now_job WHERE id = $1)
          WHERE r.kind = 'money.refund_reversed'
            AND r.reference LIKE ('%:reversed:' || e.ulid)",
    )
    .bind(job)
    .fetch_one(&pool)
    .await
    .expect("the refund's reversals");
    assert_eq!(
        reversals, 1,
        "the refund's entry was not reversed exactly once"
    );
}

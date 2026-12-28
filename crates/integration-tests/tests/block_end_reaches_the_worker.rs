// SPDX-License-Identifier: Apache-2.0
//! The `slot.ended` job, through the real worker.
//!
//! # The seam this covers, and why it needs covering
//!
//! Two halves of this feature already have tests. `ever-now-plugin-auction` proves the job is
//! SCHEDULED at the block's end and that `ended_due` announces the right fact; `ever-now-plugin-
//! notify` proves a `time.slot_ended` event reaches both parties with the deadline in it. Neither
//! touches the bit in the middle — the worker's dispatch arm that turns one into the other.
//!
//! That seam is exactly where this repository's most recent defect lived: `/dashboard/payouts` was
//! minted as a return URL by the Rust side and served a 404 by the web side for months, because
//! both halves were tested and the join between them was not. A job kind the worker has no arm for
//! does not fail loudly — it PARKS, quietly, and the mail simply never arrives.
//!
//! So this test queues the job the way the sale does, runs the real worker over it, and looks for
//! the event in the outbox.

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
use ever_now_plugin_auction::{MANIFEST as AUCTION, engine, service, store};
use ever_now_plugin_host::MoneyScope;
use ever_now_plugin_payments_fake::FakeRail;
use ever_now_test_utils::event_schema;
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
        eprintln!("SKIP block_end_reaches_the_worker: DATABASE_URL is unset");
        return None;
    };
    let pool = connect(&url, 4).await.ok()?;
    apply_migrations(&pool, &core_migration_set()).await.ok()?;
    // Every plugin's set, the way the other integration tests do it: the auction's schema is
    // not the only one this touches — the outbox the assertion reads lives in core, and the
    // notification lane reads it from there.
    for set in ever_now_api::plugins::migration_sets() {
        apply_migrations(&pool, &set).await.ok()?;
    }
    Some(pool)
}

fn rail_context() -> RailContext {
    RailContext {
        rail: Arc::new(FakeRail::default()),
        outcomes: Vec::new(),
        checkout: None,
    }
}

/// Sells a block on the escrow lane and returns its slot id and capture reference.
async fn a_sale(pool: &PgPool, seller: &str, buyer: &str) -> (String, String) {
    a_sale_under(pool, &MoneyScope::launch_defaults(), seller, buyer).await
}

/// [`a_sale`], booked under `scope` — a rail of the test's own, when the test dispatches it.
async fn a_sale_under(
    pool: &PgPool,
    scope: &MoneyScope,
    seller: &str,
    buyer: &str,
) -> (String, String) {
    a_sale_on(pool, scope, seller, buyer, true).await
}

/// [`a_sale_under`], on the escrow lane or (`escrow: false`) the ordinary one, which settles at
/// the sale.
async fn a_sale_on(
    pool: &PgPool,
    scope: &MoneyScope,
    seller: &str,
    buyer: &str,
    escrow: bool,
) -> (String, String) {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    store::upsert_listing(
        &mut tx,
        seller,
        Duration::hours(1),
        Money::from_minor(6_000, Currency::Usd),
        Duration::ZERO,
        escrow,
    )
    .await
    .expect("listing");
    tx.commit().await.expect("commit");

    let mut tx = conn.begin().await.expect("begin");
    let placed = service::place_bid(
        &mut tx,
        seller,
        &engine::BidRequest {
            bidder: buyer.to_owned(),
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

/// The queued `slot.ended` job for a capture, if the sale scheduled one.
async fn ended_job_id(pool: &PgPool, capture_ref: &str) -> Option<i64> {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query_scalar(
        "SELECT id FROM ever_now_job
          WHERE kind = 'slot.ended' AND payload->>'capture_ref' = $1
          ORDER BY id DESC LIMIT 1",
    )
    .bind(capture_ref)
    .fetch_optional(&mut *conn)
    .await
    .expect("job lookup")
}

/// How many block-end facts exist for this SALE.
///
/// Keyed on `sale` — the capture reference — and not on the slot id, because that is the identity
/// the event carries and the one the notification fan-out dedupes on, exactly as `time.slot_won`
/// does. `slot` on these payloads is the WINDOW (a start and an end), so `data->>'slot'` would
/// return the text of an object and match nothing, and the count would come back zero while the
/// worker was doing its job perfectly.
async fn slot_ended_events(pool: &PgPool, capture_ref: &str) -> i64 {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query_scalar(
        "SELECT count(*) FROM ever_now_outbox
          WHERE event_type = 'time.slot_ended' AND data->>'sale' = $1",
    )
    .bind(capture_ref)
    .fetch_one(&mut *conn)
    .await
    .expect("event count")
}

#[tokio::test]
async fn the_worker_turns_the_block_end_job_into_the_fact_both_parties_are_owed() {
    let Some(pool) = pool().await else { return };
    let seller = unique("wend");
    let buyer = unique("wben");
    let (slot_id, capture_ref) = a_sale(&pool, &seller, &buyer).await;
    // The end follows the capture, which has landed here.
    capture_is(&pool, &capture_ref, "succeeded").await;

    // The sale scheduled it. Without this the run below would be over nothing.
    let job = ended_job_id(&pool, &capture_ref)
        .await
        .expect("the sale must queue a slot.ended job");

    // Nothing announced yet: the block has not happened.
    assert_eq!(
        slot_ended_events(&pool, &capture_ref).await,
        0,
        "the control — nothing is announced before the block ends"
    );

    // Put the block in the past, then run the REAL worker over the REAL job.
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "UPDATE p_auction.slot
            SET start_at = now() - interval '150 minutes', end_at = now() - interval '90 minutes'
          WHERE id = $1",
    )
    .bind(&slot_id)
    .execute(&mut *conn)
    .await
    .expect("move the slot");
    // …and the job with it. In production the block's end and the job's due time are the same
    // instant and both simply arrive; a fixture that moved only the slot would leave the job
    // scheduled an hour out, `claim_job_by_id` would claim nothing, and the run below would
    // report `(0, 0, 0)` — which is what "the worker has no arm for this kind" also looks like.
    // Moving both is what keeps the assertion about the ARM rather than about the clock.
    sqlx::query("UPDATE ever_now_job SET run_at = now() - interval '90 minutes' WHERE id = $1")
        .bind(job)
        .execute(&mut *conn)
        .await
        .expect("make the job due");

    let report = run_one(&pool, &MoneyScope::launch_defaults(), &rail_context(), job)
        .await
        .expect("the worker runs");

    // 🔑 Completed, not PARKED. A job kind the worker has no arm for parks quietly, and the mail
    // simply never arrives — which is the failure this whole file exists to catch.
    assert_eq!(
        (report.completed, report.parked, report.released),
        (1, 0, 0),
        "the block-end job must complete: {report:?}"
    );
    assert_eq!(
        slot_ended_events(&pool, &capture_ref).await,
        1,
        "the worker must publish the fact the notification lane reads"
    );
}

// ── Spec 033: the start and end jobs, run early or before the money landed ───────

/// The queued job of `kind` for a capture.
async fn job_of(pool: &PgPool, kind: &str, capture_ref: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT id FROM ever_now_job WHERE kind = $1 AND payload->>'capture_ref' = $2
          ORDER BY id DESC LIMIT 1",
    )
    .bind(kind)
    .bind(capture_ref)
    .fetch_one(pool)
    .await
    .unwrap_or_else(|error| panic!("no {kind} job for {capture_ref}: {error}"))
}

/// Makes `job` due now and runs it through the real worker.
async fn run_now(pool: &PgPool, job: i64) -> ever_now_worker::WorkReport {
    sqlx::query("UPDATE ever_now_job SET run_at = now() - interval '1 second' WHERE id = $1")
        .bind(job)
        .execute(pool)
        .await
        .expect("make the job due");
    run_one(pool, &MoneyScope::launch_defaults(), &rail_context(), job)
        .await
        .expect("the worker runs")
}

/// `(completed, run_at)` of a job, and whether it is claimed.
async fn job_state(pool: &PgPool, job: i64) -> (bool, Option<OffsetDateTime>, bool) {
    sqlx::query_as(
        "SELECT completed_at IS NOT NULL, run_at, claimed_at IS NOT NULL FROM ever_now_job WHERE id = $1",
    )
    .bind(job)
    .fetch_one(pool)
    .await
    .expect("the job")
}

/// The capture's rail call, in `state` — the rail's answer the start waits on.
///
/// Recorded as answered a year ago — on time for any window these tests move into the past — so
/// that a succeeded capture here is one that landed before its window closed. A late landing is
/// recorded the way a person reconciles one (`reconcile_parked_capture`), at the moment it is
/// known (spec 033).
async fn capture_is(pool: &PgPool, capture_ref: &str, state: &str) {
    sqlx::query(
        "INSERT INTO ever_now_rail_call
             (movement_key, entry_id, entry_ulid, op, rail, plugin, command, state,
              idempotency_key, updated_at)
         VALUES ($1, 0, $2, 'capture', 'fake', 'auction', '{}'::jsonb, $3, $2,
                 now() - interval '365 days')
         ON CONFLICT (movement_key)
         DO UPDATE SET state = $3, updated_at = now() - interval '365 days'",
    )
    .bind(engine::capture_movement_key(capture_ref))
    .bind(unique("rc"))
    .bind(state)
    .execute(pool)
    .await
    .expect("the capture's rail call");
}

async fn events_of(pool: &PgPool, event_type: &str, capture_ref: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM ever_now_outbox WHERE event_type = $1 AND data->>'sale' = $2",
    )
    .bind(event_type)
    .bind(capture_ref)
    .fetch_one(pool)
    .await
    .expect("event count")
}

/// A block job that runs before its instant is PUT BACK to that instant — never completed,
/// which would lose the announcement for good. The database's clock decides (it is the clock that
/// claimed the job), so a worker whose own clock runs behind it does not get to read "not yet".
/// The control: once the instant has passed, the same job announces exactly once.
#[tokio::test]
async fn a_block_job_run_before_its_instant_is_put_back_rather_than_completed() {
    let Some(pool) = pool().await else { return };
    let (slot_id, capture_ref) = a_sale(&pool, &unique("wearly"), &unique("bearly")).await;
    capture_is(&pool, &capture_ref, "succeeded").await;
    sqlx::query(
        "UPDATE p_auction.slot
            SET start_at = now() + interval '30 minutes', end_at = now() + interval '90 minutes'
          WHERE id = $1",
    )
    .bind(&slot_id)
    .execute(&pool)
    .await
    .expect("move the block ahead");
    let (start, end): (OffsetDateTime, OffsetDateTime) =
        sqlx::query_as("SELECT start_at, end_at FROM p_auction.slot WHERE id = $1")
            .bind(&slot_id)
            .fetch_one(&pool)
            .await
            .expect("the block");

    for (kind, event_type, instant) in [
        (engine::STARTED_JOB, engine::SLOT_STARTED, start),
        (engine::ENDED_JOB, engine::SLOT_ENDED, end),
    ] {
        let job = job_of(&pool, kind, &capture_ref).await;
        let report = run_now(&pool, job).await;
        assert_eq!(
            (report.completed, report.parked, report.released),
            (0, 0, 1),
            "{kind} run early must be released, not completed: {report:?}"
        );
        let (completed, run_at, claimed) = job_state(&pool, job).await;
        assert!(!completed && !claimed, "{kind} is waiting again");
        assert_eq!(
            run_at,
            Some(instant),
            "{kind} waits for the block's own instant"
        );
        assert_eq!(events_of(&pool, event_type, &capture_ref).await, 0);
        // Waiting for the right moment is not an attempt.
        let attempts: i32 = sqlx::query_scalar("SELECT attempts FROM ever_now_job WHERE id = $1")
            .bind(job)
            .fetch_one(&pool)
            .await
            .expect("the job");
        assert_eq!(attempts, 0, "{kind}: a deferral counted as an attempt");
    }

    // The control: each instant arrives and its job announces, once — the start while the block
    // runs (a start is never announced after the end), then the end.
    for (kind, event_type, starts, ends) in [
        (
            engine::STARTED_JOB,
            engine::SLOT_STARTED,
            "10 minutes",
            "-50 minutes",
        ),
        (
            engine::ENDED_JOB,
            engine::SLOT_ENDED,
            "150 minutes",
            "90 minutes",
        ),
    ] {
        sqlx::query(
            "UPDATE p_auction.slot
                SET start_at = now() - $2::INTERVAL, end_at = now() - $3::INTERVAL
              WHERE id = $1",
        )
        .bind(&slot_id)
        .bind(starts)
        .bind(ends)
        .execute(&pool)
        .await
        .expect("move the block");
        let job = job_of(&pool, kind, &capture_ref).await;
        let report = run_now(&pool, job).await;
        assert_eq!(
            (report.completed, report.released),
            (1, 0),
            "{kind}: {report:?}"
        );
        assert_eq!(
            events_of(&pool, event_type, &capture_ref).await,
            1,
            "{kind}"
        );
    }
}

/// A block's start follows its capture. Declined (or failed for good) — the money never
/// arrived, and nobody is told to start work nobody paid for: the job completes with no event. Still
/// in flight — the job waits a minute and asks again, until the block is over, when a start is moot.
/// The control: captured, it announces.
#[tokio::test]
async fn a_block_start_waits_on_its_capture_and_never_announces_a_declined_one() {
    let Some(pool) = pool().await else { return };
    let mut outcomes = Vec::new();
    for state in [
        "declined",
        "failed_permanent",
        "in_flight",
        "in_flight_ended",
        "succeeded",
    ] {
        let (slot_id, capture_ref) = a_sale(&pool, &unique("wcap"), &unique("bcap")).await;
        capture_is(&pool, &capture_ref, state.trim_end_matches("_ended")).await;
        if state == "in_flight_ended" {
            // Still unanswered when the block is already over: nothing to announce, ever.
            sqlx::query(
                "UPDATE p_auction.slot
                    SET start_at = now() - interval '2 hours', end_at = now() - interval '1 hour'
                  WHERE id = $1",
            )
            .bind(&slot_id)
            .execute(&pool)
            .await
            .expect("the block is over");
        }
        let job = job_of(&pool, engine::STARTED_JOB, &capture_ref).await;
        let report = run_now(&pool, job).await;
        let (_, run_at, _) = job_state(&pool, job).await;
        outcomes.push((
            state,
            report.completed,
            report.released,
            events_of(&pool, engine::SLOT_STARTED, &capture_ref).await,
            run_at,
        ));
    }
    let now = OffsetDateTime::now_utc();
    for (state, completed, released, events, run_at) in outcomes {
        match state {
            "declined" | "failed_permanent" | "in_flight_ended" => assert_eq!(
                (completed, released, events),
                (1, 0, 0),
                "a {state} capture: done, and nothing announced"
            ),
            "in_flight" => {
                assert_eq!(
                    (completed, released, events),
                    (0, 1, 0),
                    "in flight: asked again"
                );
                assert!(
                    run_at.is_some_and(|at| at > now),
                    "an in-flight capture is re-asked later, not spun: {run_at:?}"
                );
            }
            _ => assert_eq!(
                (completed, released, events),
                (1, 0, 1),
                "the control: a captured block announces its start"
            ),
        }
    }
}

/// The block's end and start for a capture, as `(start_at, end_at)`.
async fn window(pool: &PgPool, capture_ref: &str) -> (OffsetDateTime, OffsetDateTime) {
    sqlx::query_as("SELECT start_at, end_at FROM p_auction.slot WHERE capture_ref = $1")
        .bind(capture_ref)
        .fetch_one(pool)
        .await
        .expect("the block")
}

/// A start is announced only while its block runs. A capture still in flight
/// a minute before the end is asked again no later than the end — never a quarter-wait past it —
/// and once the block is over a start is never announced, even for a capture that has since
/// landed: an operator told "started" after "ended" has been told nothing. The control is the
/// test above: a capture that lands inside the block announces.
#[tokio::test]
async fn a_block_start_is_never_announced_after_the_block_has_ended() {
    let Some(pool) = pool().await else { return };
    let (slot_id, capture_ref) = a_sale(&pool, &unique("wlate"), &unique("blate")).await;
    capture_is(&pool, &capture_ref, "in_flight").await;
    sqlx::query(
        "UPDATE p_auction.slot
            SET start_at = now() - interval '59 minutes', end_at = now() + interval '1 minute'
          WHERE id = $1",
    )
    .bind(&slot_id)
    .execute(&pool)
    .await
    .expect("the block's last minute");
    let job = job_of(&pool, engine::STARTED_JOB, &capture_ref).await;
    let report = run_now(&pool, job).await;
    assert_eq!(report.released, 1, "{report:?}");
    let (_, run_at, _) = job_state(&pool, job).await;
    let (_, end) = window(&pool, &capture_ref).await;
    assert!(
        run_at.is_some_and(|at| at <= end),
        "the recheck may not land past the block's end ({end}): {run_at:?}"
    );

    // The capture lands — after the block is over.
    sqlx::query(
        "UPDATE p_auction.slot
            SET start_at = now() - interval '61 minutes', end_at = now() - interval '1 minute'
          WHERE id = $1",
    )
    .bind(&slot_id)
    .execute(&pool)
    .await
    .expect("the block is over");
    capture_is(&pool, &capture_ref, "succeeded").await;
    let report = run_now(&pool, job).await;
    assert_eq!((report.completed, report.released), (1, 0), "{report:?}");
    assert_eq!(
        events_of(&pool, engine::SLOT_STARTED, &capture_ref).await,
        0,
        "a start announced after its block ended"
    );
}

/// The rail, a test of its own: `FakeRail`s mint handles from 1, so two sharing a name on one
/// database would make a rail answer ambiguous.
fn own_rail() -> (Arc<FakeRail>, MoneyScope) {
    let name =
        ever_now_core::Rail::new(format!("fake-{}", unique("m2b"))).expect("a valid rail key");
    let rail = Arc::new(FakeRail::named(name));
    let key = ever_now_payments_api::PaymentRail::rail(rail.as_ref())
        .as_str()
        .to_owned();
    let scope = MoneyScope::from_parts(None, Some(&key)).expect("a scope");
    (rail, scope)
}

/// A block that starts at its sale announces as soon as its capture lands, not
/// a recheck later. The start job ran first and found the capture unanswered (it was put back a
/// minute); the rail dispatcher then records the capture's success and, in the same transaction,
/// makes the waiting start job due — so the worker's next claim announces it. The control is the
/// claim itself: without that nudge the job is not due, `run_one` claims nothing, and nothing is
/// announced.
#[tokio::test]
async fn an_immediate_start_is_announced_as_soon_as_its_capture_lands() {
    let Some(pool) = pool().await else { return };
    let (rail, scope) = own_rail();
    // The payer is an account id, as the dispatcher requires of a real movement.
    let buyer = ulid::Ulid::new().to_string();
    let (_, capture_ref) = a_sale_under(&pool, &scope, &unique("wnow"), &buyer).await;
    let context = RailContext {
        rail: Arc::clone(&rail) as Arc<dyn ever_now_payments_api::PaymentRail>,
        outcomes: vec![Arc::clone(&rail) as Arc<dyn ever_now_payments_api::RailOutcomes>],
        checkout: None,
    };

    // The start job first: the capture has not been dispatched, so it is put back a minute.
    let job = job_of(&pool, engine::STARTED_JOB, &capture_ref).await;
    let report = run_now(&pool, job).await;
    assert_eq!(report.released, 1, "an unanswered capture: {report:?}");
    let (_, waiting, _) = job_state(&pool, job).await;
    assert!(
        waiting.is_some_and(|at| at > OffsetDateTime::now_utc()),
        "{waiting:?}"
    );

    // The capture is dispatched and succeeds at the rail.
    let rail_job: i64 = sqlx::query_scalar(
        "SELECT id FROM ever_now_job WHERE kind = 'money.rail' AND payload->>'movement_key' = $1",
    )
    .bind(engine::capture_movement_key(&capture_ref))
    .fetch_one(&pool)
    .await
    .expect("the capture's rail job");
    let dispatched = run_one(&pool, &scope, &context, rail_job)
        .await
        .expect("the dispatcher runs");
    assert_eq!(dispatched.completed, 1, "the capture: {dispatched:?}");

    // No clock moved by the test: the start job is due because the capture landed.
    let report = run_one(&pool, &scope, &context, job)
        .await
        .expect("the worker runs");
    assert_eq!(
        (report.completed, report.released),
        (1, 0),
        "the start job was not due after its capture landed: {report:?}"
    );
    assert_eq!(
        events_of(&pool, engine::SLOT_STARTED, &capture_ref).await,
        1
    );
}

/// The end follows the capture too. A block whose capture the rail declined
/// gets no `time.slot_ended` — and so its buyer no mail offering to refuse time nobody paid for;
/// one still in flight is put back no later than the refusal window's close. The control: a
/// captured block's end is announced (the first test in this file).
#[tokio::test]
async fn a_block_end_follows_its_capture() {
    let Some(pool) = pool().await else { return };
    for state in ["declined", "in_flight"] {
        let (slot_id, capture_ref) = a_sale(&pool, &unique("wend2"), &unique("bend2")).await;
        capture_is(&pool, &capture_ref, state).await;
        sqlx::query(
            "UPDATE p_auction.slot
                SET start_at = now() - interval '150 minutes', end_at = now() - interval '90 minutes'
              WHERE id = $1",
        )
        .bind(&slot_id)
        .execute(&pool)
        .await
        .expect("the block is over");
        let job = job_of(&pool, engine::ENDED_JOB, &capture_ref).await;
        let report = run_now(&pool, job).await;
        assert_eq!(
            events_of(&pool, engine::SLOT_ENDED, &capture_ref).await,
            0,
            "a {state} capture's block announced its end"
        );
        if state == "declined" {
            assert_eq!((report.completed, report.released), (1, 0), "{report:?}");
        } else {
            assert_eq!((report.completed, report.released), (0, 1), "{report:?}");
            let (_, run_at, _) = job_state(&pool, job).await;
            let closes: OffsetDateTime =
                sqlx::query_scalar("SELECT release_at FROM p_auction.slot WHERE id = $1")
                    .bind(&slot_id)
                    .fetch_one(&pool)
                    .await
                    .expect("the window's close");
            assert!(
                run_at.is_some_and(|at| at <= closes && at > OffsetDateTime::now_utc()),
                "asked again before the window closes ({closes}): {run_at:?}"
            );
        }
    }
}

/// Moves a sold block's window — start, end and its stored release — `hours_ago` hours into the
/// past, measured from the END, by the database's clock.
async fn ended_hours_ago(pool: &PgPool, slot_id: &str, hours_ago: i32) {
    sqlx::query(
        "UPDATE p_auction.slot
            SET start_at = now() - make_interval(hours => $2 + 1),
                end_at = now() - make_interval(hours => $2),
                release_at = now() - make_interval(hours => $2) + interval '2 hours'
          WHERE id = $1",
    )
    .bind(slot_id)
    .bind(hours_ago)
    .execute(pool)
    .await
    .expect("move the block back");
}

/// A block whose capture LANDED is announced however late its end job runs. The
/// cut-off at the refusal window's close is for a capture that has not answered; checked before the
/// capture is read, an end job run three hours late — a worker down for an outage — would return
/// "never" and lose the captured block's `time.slot_ended`. The
/// control: an UNANSWERED capture's end job run as late is still told nothing.
#[tokio::test]
async fn a_landed_capture_s_end_is_announced_however_late_its_job_runs() {
    let Some(pool) = pool().await else { return };
    let (slot_id, capture_ref) = a_sale(&pool, &unique("wlate"), &unique("blate")).await;
    capture_is(&pool, &capture_ref, "succeeded").await;
    ended_hours_ago(&pool, &slot_id, 3).await;
    let job = job_of(&pool, engine::ENDED_JOB, &capture_ref).await;
    let report = run_now(&pool, job).await;
    assert_eq!(report.completed, 1, "{report:?}");
    assert_eq!(
        events_of(&pool, engine::SLOT_ENDED, &capture_ref).await,
        1,
        "a captured block's end, three hours late, is still announced, once"
    );
    assert_eq!(
        run_now(&pool, job).await,
        ever_now_worker::WorkReport::default(),
        "a completed end job is not run again"
    );

    // The control: unanswered, as late — nothing, and the job completes.
    let (slot_id, capture_ref) = a_sale(&pool, &unique("wlate2"), &unique("blate2")).await;
    capture_is(&pool, &capture_ref, "in_flight").await;
    ended_hours_ago(&pool, &slot_id, 3).await;
    let job = job_of(&pool, engine::ENDED_JOB, &capture_ref).await;
    let report = run_now(&pool, job).await;
    assert_eq!(report.completed, 1, "{report:?}");
    assert_eq!(
        events_of(&pool, engine::SLOT_ENDED, &capture_ref).await,
        0,
        "an unanswered capture past the refusal window is told nothing"
    );
}

/// `(time.slot_cancelled rows, escrow.released rows)` naming this slot.
async fn cancelled_and_released(pool: &PgPool, slot_id: &str) -> (Vec<serde_json::Value>, i64) {
    let cancelled: Vec<serde_json::Value> = sqlx::query_scalar(
        "SELECT data FROM ever_now_outbox WHERE event_type = $1 AND data->>'slot_id' = $2",
    )
    .bind(engine::SLOT_CANCELLED)
    .bind(slot_id)
    .fetch_all(pool)
    .await
    .expect("cancellations");
    let released: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ever_now_outbox WHERE event_type = 'escrow.released' AND data->>'slot_id' = $1",
    )
    .bind(slot_id)
    .fetch_one(pool)
    .await
    .expect("releases");
    (cancelled, released)
}

/// On spec 033's documented defaults, a block whose capture the rail declined
/// is CANCELLED — one `time.slot_cancelled` at version 2, `why: "capture_declined"`, naming the
/// capture as its movement, valid against the published schema — and is never ended and never
/// released: no `time.slot_ended`, no `escrow.released`, the gate still pending. The control: the
/// same sale, captured, ends and releases as before, and is cancelled by nobody.
#[tokio::test]
async fn a_declined_capture_cancels_the_block_and_releases_nothing() {
    let Some(pool) = pool().await else { return };
    let schema = event_schema::load(engine::SLOT_CANCELLED, 2).expect("the v2 schema");
    for state in ["declined", "succeeded"] {
        let (slot_id, capture_ref) = a_sale(&pool, &unique("wdecl"), &unique("bdecl")).await;
        capture_is(&pool, &capture_ref, state).await;
        // The block ended three hours ago and its refusal window closed an hour ago: both the end
        // job and the silence release are due.
        ended_hours_ago(&pool, &slot_id, 3).await;
        let report = run_now(&pool, job_of(&pool, engine::ENDED_JOB, &capture_ref).await).await;
        assert_eq!(report.completed, 1, "{state}: {report:?}");
        let report = run_now(
            &pool,
            job_of(&pool, engine::RELEASE_JOB, &capture_ref).await,
        )
        .await;
        assert_eq!(report.completed, 1, "{state}: {report:?}");

        let (cancelled, released) = cancelled_and_released(&pool, &slot_id).await;
        let ended = events_of(&pool, engine::SLOT_ENDED, &capture_ref).await;
        let gate: String =
            sqlx::query_scalar("SELECT release_state FROM p_auction.slot WHERE id = $1")
                .bind(&slot_id)
                .fetch_one(&pool)
                .await
                .expect("the gate");
        if state == "declined" {
            assert_eq!(cancelled.len(), 1, "cancelled exactly once: {cancelled:?}");
            let data = &cancelled[0];
            assert_eq!(data["outcome"], "cancelled", "{data}");
            assert_eq!(data["why"], "capture_declined", "{data}");
            assert_eq!(
                data["movement_key"].as_str(),
                Some(engine::capture_movement_key(&capture_ref).as_str()),
                "{data}"
            );
            let problems = event_schema::validate(&schema, data, true);
            assert!(problems.is_empty(), "{problems:?}: {data}");
            assert_eq!(
                (ended, released),
                (0, 0),
                "an unpaid block neither ends nor releases"
            );
            // Round 4: the gate is closed for good — `void`, terminal — not left `pending`.
            assert_eq!(gate, "void", "nothing was released, and the gate is closed");
        } else {
            assert!(
                cancelled.is_empty(),
                "a captured block is cancelled by nobody"
            );
            assert_eq!((ended, released), (1, 1), "the control ends and releases");
            assert_eq!(gate, "released");
        }
    }
}

/// A nine-hour block — the capture lane (over eight hours), whose buy-now charges the card
/// outright — sold under `scope` at the first bid from $60 whose charge (the bid plus the fee the
/// schedule sets) ends in 999: a fresh charge the fake rail declines.
async fn a_declined_capture_lane_sale(
    pool: &PgPool,
    scope: &MoneyScope,
    seller: &str,
    buyer: &str,
) -> (String, String) {
    let policy = engine::AuctionPolicy::defaults();
    let (bid, fee) = (6_000..7_000)
        .map(|minor| {
            let bid = Money::from_minor(minor, Currency::Usd);
            (bid, policy.buyer_fee.fee(bid, 0).expect("the fee"))
        })
        .find(|(bid, fee)| (bid.minor() + fee.minor()) % 1_000 == 999)
        .expect("a bid whose charge ends in 999");
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    store::upsert_listing(
        &mut tx,
        seller,
        Duration::hours(9),
        Money::from_minor(6_000, Currency::Usd),
        Duration::ZERO,
        true,
    )
    .await
    .expect("listing");
    tx.commit().await.expect("commit");
    let mut tx = conn.begin().await.expect("begin");
    let placed = service::place_bid(
        &mut tx,
        seller,
        &engine::BidRequest {
            bidder: buyer.to_owned(),
            amount: bid,
            idempotency_key: unique("k"),
            rail_hold: None,
            buyer_fee: Some(fee),
        },
        OffsetDateTime::now_utc(),
        &engine::AuctionPolicy::defaults(),
    )
    .await
    .expect("bid");
    assert_eq!(placed.response["outcome"], "won", "{}", placed.response);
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
            .fetch_one(pool)
            .await
            .expect("capture ref");
    (slot_id, capture_ref)
}

async fn release_state(pool: &PgPool, slot_id: &str) -> String {
    sqlx::query_scalar("SELECT release_state FROM p_auction.slot WHERE id = $1")
        .bind(slot_id)
        .fetch_one(pool)
        .await
        .expect("the gate")
}

/// Ledger entries naming this sale's capture, its slot, or a key derived from either.
async fn ledger_rows(pool: &PgPool, slot_id: &str, capture_ref: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM ledger_entry
          WHERE reference LIKE '%' || $1 || '%' OR reference LIKE '%' || $2 || '%'",
    )
    .bind(slot_id)
    .bind(capture_ref)
    .fetch_one(pool)
    .await
    .expect("ledger rows")
}

/// The buyer's three actions on a block, each in its own rolled-back transaction: what each said.
async fn buyer_actions(pool: &PgPool, slot_id: &str, buyer: &str) -> [Result<(), String>; 3] {
    let mut conn = pool.acquire().await.expect("connection");
    let now = OffsetDateTime::now_utc();
    let mut tx = conn.begin().await.expect("begin");
    let confirm = service::confirm_release(&mut tx, slot_id, buyer, now)
        .await
        .map(|_| ())
        .map_err(|error| error.to_string());
    tx.rollback().await.expect("rollback");
    let mut tx = conn.begin().await.expect("begin");
    let refuse = service::dispute_release(&mut tx, slot_id, buyer, Some("not given"), now)
        .await
        .map(|_| ())
        .map_err(|error| error.to_string());
    tx.rollback().await.expect("rollback");
    let mut tx = conn.begin().await.expect("begin");
    let cancel = service::cancel_before_start(&mut tx, slot_id, buyer)
        .await
        .map(|_| ())
        .map_err(|error| error.to_string());
    tx.rollback().await.expect("rollback");
    [confirm, refuse, cancel]
}

/// A capture the rail DECLINES voids its block the moment the decline is known.
/// The real dispatcher records the decline and, in that transaction, makes the block's end job due
/// — hours before the block would even start — and that job voids the gate and publishes the
/// cancellation, once. From then on the buyer's confirm, refuse and cancel are each refused with a
/// sentence, and none of them writes a ledger row. Red without the pull (the end job is not due),
/// and red without the void (the gate stays open and confirm is admitted).
#[tokio::test]
async fn a_declined_capture_voids_its_block_when_the_decline_is_known() {
    let Some(pool) = pool().await else { return };
    let (rail, scope) = own_rail();
    let buyer = ulid::Ulid::new().to_string();
    let (slot_id, capture_ref) =
        a_declined_capture_lane_sale(&pool, &scope, &unique("wvoid"), &buyer).await;
    let context = RailContext {
        rail: Arc::clone(&rail) as Arc<dyn ever_now_payments_api::PaymentRail>,
        outcomes: vec![Arc::clone(&rail) as Arc<dyn ever_now_payments_api::RailOutcomes>],
        checkout: None,
    };
    let ended = job_of(&pool, engine::ENDED_JOB, &capture_ref).await;
    let (_, before, _) = job_state(&pool, ended).await;
    assert!(
        before.is_some_and(|at| at > OffsetDateTime::now_utc() + Duration::hours(7)),
        "the end job waits for the block's end: {before:?}"
    );

    let rail_job: i64 = sqlx::query_scalar(
        "SELECT id FROM ever_now_job WHERE kind = 'money.rail' AND payload->>'movement_key' = $1",
    )
    .bind(engine::capture_movement_key(&capture_ref))
    .fetch_one(&pool)
    .await
    .expect("the capture's rail job");
    let dispatched = run_one(&pool, &scope, &context, rail_job)
        .await
        .expect("the dispatcher runs");
    assert_eq!(
        dispatched.parked, 1,
        "a declined capture parks its job: {dispatched:?}"
    );
    let state: String =
        sqlx::query_scalar("SELECT state FROM ever_now_rail_call WHERE movement_key = $1")
            .bind(engine::capture_movement_key(&capture_ref))
            .fetch_one(&pool)
            .await
            .expect("the capture's rail call");
    assert_eq!(state, "declined");

    // No clock moved by the test: the end job is due because the decline is known.
    let report = run_one(&pool, &scope, &context, ended)
        .await
        .expect("the worker runs");
    assert_eq!(
        report.completed, 1,
        "the end job was not due after the decline: {report:?}"
    );
    assert_eq!(release_state(&pool, &slot_id).await, "void");
    let (cancelled, released) = cancelled_and_released(&pool, &slot_id).await;
    assert_eq!(cancelled.len(), 1, "cancelled once: {cancelled:?}");
    assert_eq!(cancelled[0]["why"], "capture_declined");
    assert_eq!(released, 0);

    let rows = ledger_rows(&pool, &slot_id, &capture_ref).await;
    for (action, said) in [
        service::GateAction::Confirm,
        service::GateAction::Refuse,
        service::GateAction::Cancel,
    ]
    .into_iter()
    .zip(buyer_actions(&pool, &slot_id, &buyer).await)
    {
        assert_eq!(
            said.expect_err("refused"),
            format!("invalid: {}", service::never_paid_for(action)),
            "{action:?}"
        );
    }
    assert_eq!(
        ledger_rows(&pool, &slot_id, &capture_ref).await,
        rows,
        "no ledger row, ever"
    );
}

/// The gate on its own: before the end job has run at all, a declined
/// capture's block already refuses the buyer's three actions — the capture is read directly — and
/// none writes a ledger row; nothing is released. The control: the same sale, captured, confirms
/// and books its release-settle, and publishes `escrow.released`.
#[tokio::test]
async fn a_declined_block_refuses_its_buyer_and_a_captured_one_confirms() {
    let Some(pool) = pool().await else { return };
    for state in ["declined", "succeeded"] {
        let buyer = unique("bgate");
        let (slot_id, capture_ref) = a_sale(&pool, &unique("wgate"), &buyer).await;
        capture_is(&pool, &capture_ref, state).await;
        // Ended half an hour ago; the refusal window is still open.
        sqlx::query(
            "UPDATE p_auction.slot SET start_at = now() - interval '90 minutes',
                    end_at = now() - interval '30 minutes', release_at = now() + interval '90 minutes'
              WHERE id = $1",
        )
        .bind(&slot_id)
        .execute(&pool)
        .await
        .expect("the block is over");
        let rows = ledger_rows(&pool, &slot_id, &capture_ref).await;
        let [confirm, refuse, cancel] = buyer_actions(&pool, &slot_id, &buyer).await;
        if state == "declined" {
            for (action, said) in [
                (service::GateAction::Confirm, confirm),
                (service::GateAction::Refuse, refuse),
                (service::GateAction::Cancel, cancel),
            ] {
                assert_eq!(
                    said.expect_err("refused"),
                    format!("invalid: {}", service::never_paid_for(action)),
                    "{action:?}"
                );
            }
            assert_eq!(ledger_rows(&pool, &slot_id, &capture_ref).await, rows);
            assert_eq!(cancelled_and_released(&pool, &slot_id).await.1, 0);
        } else {
            // The control: confirm is admitted, and books.
            confirm.expect("a captured block confirms");
            refuse.expect("a captured block may be refused");
            let mut conn = pool.acquire().await.expect("connection");
            let mut tx = conn.begin().await.expect("begin");
            let placed =
                service::confirm_release(&mut tx, &slot_id, &buyer, OffsetDateTime::now_utc())
                    .await
                    .expect("confirm");
            ever_now_plugin_host::apply(
                &mut tx,
                AUCTION.id,
                AUCTION.capabilities,
                &MoneyScope::launch_defaults(),
                &placed.effects,
            )
            .await
            .expect("apply");
            tx.commit().await.expect("commit");
            assert_eq!(release_state(&pool, &slot_id).await, "released");
            assert_eq!(cancelled_and_released(&pool, &slot_id).await.1, 1);
            assert!(
                ledger_rows(&pool, &slot_id, &capture_ref).await > rows,
                "the settle booked"
            );
        }
    }
}

/// A sale on the escrow lane under a rail of the test's own, whose capture PARKED: the rail call
/// recorded `parked` and the capture's own `money.rail` job parked beside it, as the dispatcher
/// leaves them at the attempt cap. Returns `(slot, capture, buyer)`.
async fn a_parked_sale(pool: &PgPool) -> (String, String, String) {
    let (_, scope) = own_rail();
    let buyer = ulid::Ulid::new().to_string();
    let (slot_id, capture_ref) = a_sale_under(pool, &scope, &unique("wpark"), &buyer).await;
    capture_is(pool, &capture_ref, "parked").await;
    sqlx::query(
        "UPDATE ever_now_job SET parked_at = now(), last_error = 'at the attempt cap'
          WHERE kind = 'money.rail' AND payload->>'movement_key' = $1",
    )
    .bind(engine::capture_movement_key(&capture_ref))
    .execute(pool)
    .await
    .expect("park the capture's job");
    (slot_id, capture_ref, buyer)
}

/// A PARKED capture is UNKNOWN, not declined — money may have
/// moved. While it is parked the end job and the release job are put back (an hour), and nothing is
/// voided, cancelled or released. A person then reconciles it through `reconcile_parked_capture`
/// (`ever-now-admin reconcile-capture`):
///
/// - as SUCCEEDED, three days after the block ended: the money arrived after the refusal window
///   had closed, so the window is REOPENED from that moment — the end announces a deadline the buyer
///   can still use, and the release waits for it rather than releasing on a silence nobody was
///   offered; once that window has passed, the release and the transfer happen, once;
/// - as DECLINED: the capture's optimistic ledger entries are reversed in the same transaction (the
///   repair a hand edit of the row skipped), and the block is voided and cancelled, once.
#[tokio::test]
async fn a_parked_capture_waits_for_its_reconciliation() {
    let Some(pool) = pool().await else { return };
    for reconciled in ["succeeded", "declined"] {
        let (slot_id, capture_ref, _) = a_parked_sale(&pool).await;
        // Long enough ago that the release and the tier-0 transfer guard are both past.
        ended_hours_ago(&pool, &slot_id, 80).await;
        let ended = job_of(&pool, engine::ENDED_JOB, &capture_ref).await;
        let release = job_of(&pool, engine::RELEASE_JOB, &capture_ref).await;
        for job in [ended, release] {
            let report = run_now(&pool, job).await;
            assert_eq!(
                report.released, 1,
                "{reconciled}: put back while parked: {report:?}"
            );
            let (done, run_at, _) = job_state(&pool, job).await;
            assert!(!done);
            assert!(
                run_at.is_some_and(|at| at > OffsetDateTime::now_utc() + Duration::minutes(50)),
                "{reconciled}: asked again in an hour: {run_at:?}"
            );
        }
        let (cancelled, released) = cancelled_and_released(&pool, &slot_id).await;
        assert!(
            cancelled.is_empty(),
            "{reconciled}: nothing cancelled while parked"
        );
        assert_eq!(released, 0, "{reconciled}: nothing released while parked");
        assert_eq!(release_state(&pool, &slot_id).await, "pending");

        let movement = engine::capture_movement_key(&capture_ref);
        let rows = ledger_rows(&pool, &slot_id, &capture_ref).await;
        let answer = if reconciled == "succeeded" {
            ever_now_worker::rail::CaptureAnswer::Succeeded {
                rail_ref: format!("fake_capture_{}", unique("x")),
            }
        } else {
            ever_now_worker::rail::CaptureAnswer::Declined {
                reason: "card_declined".to_owned(),
            }
        };
        ever_now_worker::rail::reconcile_parked_capture(&pool, &movement, &answer, &slot_id, false)
            .await
            .expect("the reconciliation");
        assert_eq!(run_now(&pool, ended).await.completed, 1);
        let (cancelled, released) = cancelled_and_released(&pool, &slot_id).await;
        if reconciled == "succeeded" {
            assert!(cancelled.is_empty());
            the_reopened_window_releases_once(&pool, &slot_id, &capture_ref, release).await;
        } else {
            assert_eq!(cancelled.len(), 1, "cancelled once: {cancelled:?}");
            assert_eq!(released, 0);
            assert_eq!(events_of(&pool, engine::SLOT_ENDED, &capture_ref).await, 0);
            assert_eq!(release_state(&pool, &slot_id).await, "void");
            assert!(
                ledger_rows(&pool, &slot_id, &capture_ref).await > rows,
                "L3: the capture's optimistic entries were reversed with the decline"
            );
            assert_eq!(run_now(&pool, release).await.completed, 1);
            assert_eq!(cancelled_and_released(&pool, &slot_id).await.1, 0);
        }
    }
}

/// The succeeded half of [`a_parked_capture_waits_for_its_reconciliation`], after its end job ran:
/// the window was reopened from the moment the money was known, the end announced it, the release
/// waits for it to the instant, and once it passes in silence the release and the transfer happen,
/// once (spec 033).
async fn the_reopened_window_releases_once(
    pool: &PgPool,
    slot_id: &str,
    capture_ref: &str,
    release: i64,
) {
    // The window the end announces is reopened from the moment the money was known.
    let reopened: OffsetDateTime =
        sqlx::query_scalar("SELECT release_at FROM p_auction.slot WHERE id = $1")
            .bind(slot_id)
            .fetch_one(pool)
            .await
            .expect("the window's close");
    assert!(
        reopened > OffsetDateTime::now_utc() + Duration::minutes(110),
        "the window was reopened from now: {reopened}"
    );
    let refusal_closes: String = sqlx::query_scalar(
        "SELECT data->>'refusal_closes' FROM ever_now_outbox
          WHERE event_type = 'time.slot_ended' AND data->>'sale' = $1",
    )
    .bind(capture_ref)
    .fetch_one(pool)
    .await
    .expect("the end");
    assert_eq!(
        OffsetDateTime::parse(
            &refusal_closes,
            &time::format_description::well_known::Rfc3339
        )
        .expect("an instant"),
        reopened,
        "the end announces the reopened window"
    );
    // The release waits for that window, to the instant — not a silence nobody was offered.
    let report = run_now(pool, release).await;
    assert_eq!(report.released, 1, "{report:?}");
    assert_eq!(job_state(pool, release).await.1, Some(reopened));
    assert_eq!(cancelled_and_released(pool, slot_id).await.1, 0);

    // The reopened window passes in silence: released, then transferred, once. Time passing is the
    // reopened close AND the landing both three hours further back — the money still arrived
    // before the window it reopened closed, so nothing reopens again.
    sqlx::query(
        "UPDATE p_auction.slot SET release_at = release_at - interval '3 hours' WHERE id = $1",
    )
    .bind(slot_id)
    .execute(pool)
    .await
    .expect("the reopened window passes");
    sqlx::query(
        "UPDATE ever_now_rail_call SET updated_at = updated_at - interval '3 hours'
          WHERE movement_key = $1",
    )
    .bind(engine::capture_movement_key(capture_ref))
    .execute(pool)
    .await
    .expect("the landing, as long ago");
    assert_eq!(run_now(pool, release).await.completed, 1);
    assert_eq!(cancelled_and_released(pool, slot_id).await.1, 1);
    let transfer = job_of(pool, engine::TRANSFER_JOB, capture_ref).await;
    assert_eq!(run_now(pool, transfer).await.completed, 1);
    let key: Option<String> =
        sqlx::query_scalar("SELECT transfer_key FROM p_auction.slot WHERE id = $1")
            .bind(slot_id)
            .fetch_one(pool)
            .await
            .expect("the transfer key");
    assert!(
        key.is_some(),
        "transferred, and `transfer_key` is written once"
    );
}

/// A capture that landed ON TIME — before its window closed — is not
/// reopened, however late its jobs run: the end announces the stored deadline and the release
/// releases on the silence the buyer was offered.
#[tokio::test]
async fn a_capture_that_landed_on_time_keeps_its_window() {
    let Some(pool) = pool().await else { return };
    let (slot_id, capture_ref) = a_sale(&pool, &unique("wtime"), &unique("btime")).await;
    capture_is(&pool, &capture_ref, "succeeded").await;
    ended_hours_ago(&pool, &slot_id, 3).await;
    let closes: OffsetDateTime =
        sqlx::query_scalar("SELECT release_at FROM p_auction.slot WHERE id = $1")
            .bind(&slot_id)
            .fetch_one(&pool)
            .await
            .expect("the window's close");
    assert_eq!(
        run_now(&pool, job_of(&pool, engine::ENDED_JOB, &capture_ref).await)
            .await
            .completed,
        1
    );
    assert_eq!(
        run_now(
            &pool,
            job_of(&pool, engine::RELEASE_JOB, &capture_ref).await
        )
        .await
        .completed,
        1
    );
    let after: OffsetDateTime =
        sqlx::query_scalar("SELECT release_at FROM p_auction.slot WHERE id = $1")
            .bind(&slot_id)
            .fetch_one(&pool)
            .await
            .expect("the window's close");
    assert_eq!(after, closes, "not reopened");
    assert_eq!(cancelled_and_released(&pool, &slot_id).await.1, 1);
}

/// A decline that arrives after the block's end job has COMPLETED — the job ran
/// while the capture was still unanswered and gave up at the refusal window's close, which an
/// outage can stretch past — still voids and cancels the block: the dispatcher, recording the
/// decline, finds no end job waiting and queues one, due now. Red without it: the block stayed
/// open, said "Booked", and counted as sold time.
#[tokio::test]
async fn a_decline_after_the_end_job_gave_up_still_voids_the_block() {
    let Some(pool) = pool().await else { return };
    let (rail, scope) = own_rail();
    let buyer = ulid::Ulid::new().to_string();
    let (slot_id, capture_ref) =
        a_declined_capture_lane_sale(&pool, &scope, &unique("wlatedecl"), &buyer).await;
    let context = RailContext {
        rail: Arc::clone(&rail) as Arc<dyn ever_now_payments_api::PaymentRail>,
        outcomes: vec![Arc::clone(&rail) as Arc<dyn ever_now_payments_api::RailOutcomes>],
        checkout: None,
    };
    // The block ended, and its refusal window closed, before the capture was ever dispatched.
    ended_hours_ago(&pool, &slot_id, 30).await;
    let ended = job_of(&pool, engine::ENDED_JOB, &capture_ref).await;
    assert_eq!(
        run_now(&pool, ended).await.completed,
        1,
        "the end job gave up"
    );
    assert!(job_state(&pool, ended).await.0);

    let rail_job: i64 = sqlx::query_scalar(
        "SELECT id FROM ever_now_job WHERE kind = 'money.rail' AND payload->>'movement_key' = $1",
    )
    .bind(engine::capture_movement_key(&capture_ref))
    .fetch_one(&pool)
    .await
    .expect("the capture's rail job");
    let dispatched = run_one(&pool, &scope, &context, rail_job)
        .await
        .expect("the dispatcher runs");
    assert_eq!(dispatched.parked, 1, "declined: {dispatched:?}");

    let again = job_of(&pool, engine::ENDED_JOB, &capture_ref).await;
    assert_ne!(again, ended, "a new end job was queued");
    let report = run_one(&pool, &scope, &context, again)
        .await
        .expect("the worker runs");
    assert_eq!(report.completed, 1, "due now: {report:?}");
    assert_eq!(release_state(&pool, &slot_id).await, "void");
    assert_eq!(cancelled_and_released(&pool, &slot_id).await.0.len(), 1);
}

/// Staff cannot resolve a refusal while the capture is PARKED (a dismissal
/// books the seller's release-settle, an upheld refusal the buyer's refund, and a decline reconciled
/// later would leave either standing for money that never arrived), nor on a block nobody paid for;
/// both refused with the exact sentence. A BUYER's refusal while parked is admitted — it moves no
/// money, and their right to it lasts only as long as the window. The control: a captured block's
/// refusal is resolved.
#[tokio::test]
async fn a_refusal_cannot_be_resolved_while_the_capture_is_unknown() {
    let Some(pool) = pool().await else { return };
    for state in ["parked", "declined", "succeeded"] {
        let buyer = unique("bres");
        let (slot_id, capture_ref) = a_sale(&pool, &unique("wres"), &buyer).await;
        sqlx::query(
            "UPDATE p_auction.slot SET start_at = now() - interval '90 minutes',
                    end_at = now() - interval '30 minutes', release_at = now() + interval '90 minutes'
              WHERE id = $1",
        )
        .bind(&slot_id)
        .execute(&pool)
        .await
        .expect("the block is over");
        let mut conn = pool.acquire().await.expect("connection");
        if state == "declined" {
            capture_is(&pool, &capture_ref, "succeeded").await;
        } else {
            capture_is(&pool, &capture_ref, state).await;
        }
        let mut tx = conn.begin().await.expect("begin");
        service::dispute_release(
            &mut tx,
            &slot_id,
            &buyer,
            Some("not given"),
            OffsetDateTime::now_utc(),
        )
        .await
        .unwrap_or_else(|error| panic!("{state}: the buyer may refuse: {error}"));
        tx.commit().await.expect("commit");
        if state == "declined" {
            // Declined after the refusal was recorded, before staff got to it.
            capture_is(&pool, &capture_ref, "declined").await;
        }
        let mut tx = conn.begin().await.expect("begin");
        let resolved =
            service::resolve_dispute(&mut tx, &slot_id, false, OffsetDateTime::now_utc()).await;
        tx.rollback().await.expect("rollback");
        match state {
            "parked" => assert_eq!(
                resolved.expect_err("parked").to_string(),
                format!(
                    "invalid: {}",
                    service::being_reconciled(service::GateAction::Resolve)
                )
            ),
            "declined" => assert_eq!(
                resolved.expect_err("declined").to_string(),
                format!(
                    "invalid: {}",
                    service::never_paid_for(service::GateAction::Resolve)
                )
            ),
            _ => {
                resolved.expect("a captured block's refusal is resolved");
            }
        }
    }
}

/// Voiding a block on the ORDINARY lane — stamped `settled_at` when it sold —
/// clears the stamp, so every reader of sold time, buyers and GMV drops it at once: the seller's
/// stats and track record, and the earned pools' hours by buyer. The void publishes
/// `earnings.settled` in its own transaction, so the earned pools' cache is invalidated with it.
/// The control: a captured sale on the same lane still counts, and its end publishes no such
/// signal.
#[tokio::test]
async fn a_voided_sale_is_no_longer_sold_time() {
    let Some(pool) = pool().await else { return };
    let mut sales = Vec::new();
    for state in ["succeeded", "declined"] {
        let seller = unique("wsold");
        let buyer = unique("bsold");
        let (slot_id, capture_ref) = a_sale_on(
            &pool,
            &MoneyScope::launch_defaults(),
            &seller,
            &buyer,
            false,
        )
        .await;
        capture_is(&pool, &capture_ref, state).await;
        ended_hours_ago(&pool, &slot_id, 3).await;
        sales.push((state, seller, slot_id, capture_ref));
    }
    let settled = |slot: String| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, Option<OffsetDateTime>>(
                "SELECT settled_at FROM p_auction.slot WHERE id = $1",
            )
            .bind(slot)
            .fetch_one(&pool)
            .await
            .expect("the slot")
        }
    };
    for (state, _, slot_id, capture_ref) in &sales {
        assert!(
            settled(slot_id.clone()).await.is_some(),
            "{state}: stamped at the sale"
        );
        assert_eq!(
            run_now(&pool, job_of(&pool, engine::ENDED_JOB, capture_ref).await)
                .await
                .completed,
            1
        );
        let signal: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM ever_now_outbox e
                              JOIN ever_now_outbox s ON s.created_at = e.created_at
                             WHERE e.event_type = 'earnings.settled'
                               AND s.event_type = ANY($2) AND s.data->>'slot_id' = $1)",
        )
        .bind(slot_id)
        .bind(vec![engine::SLOT_CANCELLED, engine::SLOT_ENDED])
        .fetch_one(&pool)
        .await
        .expect("the signal");
        assert_eq!(
            signal,
            *state == "declined",
            "{state}: earnings.settled in the end's own transaction"
        );
    }

    let mut conn = pool.acquire().await.expect("connection");
    for (state, seller, slot_id, _) in &sales {
        let counted = *state == "succeeded";
        assert_eq!(
            settled(slot_id.clone()).await.is_some(),
            counted,
            "{state}: settled_at"
        );
        let stats = store::seller_stats(&mut conn, std::slice::from_ref(seller))
            .await
            .expect("stats");
        assert_eq!(
            (stats[0].seconds_sold, stats[0].distinct_buyers),
            if counted { (3_600, 1) } else { (0, 0) },
            "{state}: {stats:?}"
        );
        let track = store::seller_track(&mut conn, seller)
            .await
            .expect("track")
            .expect("listed");
        assert_eq!(
            (track.blocks_done, track.seconds_done),
            if counted { (1, 3_600) } else { (0, 0) },
            "{state}: {track:?}"
        );
        let hours = store::seller_hours_by_buyer(&mut conn, std::slice::from_ref(seller))
            .await
            .expect("hours by buyer");
        assert_eq!(
            hours.get(seller).map_or(0, Vec::len),
            usize::from(counted),
            "{state}: {hours:?}"
        );
    }
}

async fn call_state(pool: &PgPool, capture_ref: &str) -> (String, Option<String>) {
    sqlx::query_as("SELECT state, rail_ref FROM ever_now_rail_call WHERE movement_key = $1")
        .bind(engine::capture_movement_key(capture_ref))
        .fetch_one(pool)
        .await
        .expect("the capture's rail call")
}

/// Two people reconciling one parked capture at once — one with `--declined`,
/// one with `--succeeded` — cannot both write. The decline takes the call's row lock first; the
/// second waits behind it, then finds the call no longer parked and is refused, writing nothing.
/// The books stay one story: declined, reversed, the job still parked, the block voided. Red when
/// the call is read without a lock and moved out of `parked` unconditionally (both "succeed", and
/// the call ends `succeeded` over reversed books).
#[tokio::test]
async fn two_reconciliations_of_one_capture_cannot_both_write() {
    let Some(pool) = pool().await else { return };
    let (slot_id, capture_ref, _) = a_parked_sale(&pool).await;
    let movement = engine::capture_movement_key(&capture_ref);
    let rows = ledger_rows(&pool, &slot_id, &capture_ref).await;

    // Hold the call's row, so both reconciliations queue behind it in the order they arrive.
    let mut holder = pool.acquire().await.expect("connection");
    let mut held = holder.begin().await.expect("begin");
    sqlx::query("SELECT 1 FROM ever_now_rail_call WHERE movement_key = $1 FOR UPDATE")
        .bind(&movement)
        .execute(&mut *held)
        .await
        .expect("hold the call");
    let reconcile = |answer: ever_now_worker::rail::CaptureAnswer| {
        let (pool, movement, slot_id) = (pool.clone(), movement.clone(), slot_id.clone());
        tokio::spawn(async move {
            ever_now_worker::rail::reconcile_parked_capture(
                &pool, &movement, &answer, &slot_id, false,
            )
            .await
        })
    };
    let declined = reconcile(ever_now_worker::rail::CaptureAnswer::Declined {
        reason: "card_declined".to_owned(),
    });
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    let succeeded = reconcile(ever_now_worker::rail::CaptureAnswer::Succeeded {
        rail_ref: format!("fake_capture_{}", unique("x")),
    });
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    held.commit().await.expect("release the call");
    let declined = declined.await.expect("the decline");
    let succeeded = succeeded.await.expect("the success");

    assert!(declined.is_ok(), "the first wins: {declined:?}");
    assert_eq!(
        succeeded.expect_err("the second is refused"),
        format!(
            "`{movement}` is `declined`, not parked; only a parked call is reconciled by hand, and nothing was written"
        )
    );
    assert_eq!(
        call_state(&pool, &capture_ref).await,
        ("declined".to_owned(), None)
    );
    assert!(
        ledger_rows(&pool, &slot_id, &capture_ref).await > rows,
        "reversed once"
    );
    let job_parked: bool = sqlx::query_scalar(
        "SELECT parked_at IS NOT NULL AND completed_at IS NULL FROM ever_now_job
          WHERE kind = 'money.rail' AND payload->>'movement_key' = $1",
    )
    .bind(&movement)
    .fetch_one(&pool)
    .await
    .expect("the capture's job");
    assert!(
        job_parked,
        "the movement did not happen: its job stays parked"
    );
    assert_eq!(
        run_now(&pool, job_of(&pool, engine::ENDED_JOB, &capture_ref).await)
            .await
            .completed,
        1
    );
    assert_eq!(release_state(&pool, &slot_id).await, "void");
}

/// What `reconcile-capture` refuses, each writing nothing — the call still
/// parked, its handle untouched: a confirmation naming another slot (a mistyped movement key must
/// not reverse another buyer's capture); an empty reference; a reference of the wrong shape for the
/// rail; and one that differs from a handle recorded before the call parked. The control: the right
/// slot and the recorded handle reconcile.
#[tokio::test]
async fn reconcile_capture_refuses_what_it_cannot_trust() {
    let Some(pool) = pool().await else { return };
    let (slot_id, capture_ref, _) = a_parked_sale(&pool).await;
    let movement = engine::capture_movement_key(&capture_ref);
    let succeeded = |rail_ref: &str| ever_now_worker::rail::CaptureAnswer::Succeeded {
        rail_ref: rail_ref.to_owned(),
    };
    let declined = ever_now_worker::rail::CaptureAnswer::Declined {
        reason: "card_declined".to_owned(),
    };
    let refused = |answer: ever_now_worker::rail::CaptureAnswer, slot: String| {
        let (pool, movement) = (pool.clone(), movement.clone());
        async move {
            ever_now_worker::rail::reconcile_parked_capture(&pool, &movement, &answer, &slot, false)
                .await
                .expect_err("refused")
        }
    };

    assert_eq!(
        refused(declined.clone(), "01SOMEONEELSE".to_owned()).await,
        format!("`{movement}` sold slot `{slot_id}`, not `01SOMEONEELSE`; nothing was written")
    );
    assert_eq!(
        refused(succeeded(""), slot_id.clone()).await,
        "`` is not a provider reference; nothing was written"
    );
    assert_eq!(
        refused(succeeded("pi_3Nq"), slot_id.clone()).await,
        "`pi_3Nq` is not a capture reference on rail `fake`; nothing was written"
    );
    sqlx::query(
        "UPDATE ever_now_rail_call SET rail_ref = 'fake_capture_recorded' WHERE movement_key = $1",
    )
    .bind(&movement)
    .execute(&pool)
    .await
    .expect("a handle recorded before the call parked");
    assert_eq!(
        refused(succeeded("fake_capture_typo"), slot_id.clone()).await,
        "this capture already has the provider reference `fake_capture_recorded`, not \
         `fake_capture_typo`; nothing was written"
    );
    assert_eq!(
        call_state(&pool, &capture_ref).await,
        (
            "parked".to_owned(),
            Some("fake_capture_recorded".to_owned())
        ),
        "nothing written"
    );

    let summary = ever_now_worker::rail::reconcile_parked_capture(
        &pool,
        &movement,
        &succeeded("fake_capture_recorded"),
        &slot_id,
        false,
    )
    .await
    .expect("the right slot and the recorded handle");
    assert!(summary.contains("recorded as succeeded"), "{summary}");
}

/// A decline the DISPATCHER records while the block's end job is completing its
/// "gave up" answer still leaves an end job to void the block. The end job's transaction is stood
/// in for here: it holds the slot's row and has completed its job, uncommitted. The decline hook
/// locks the slot before it looks for an unfinished end job, so it waits, then sees the job
/// completed and queues a new one. Red without the lock: it looked while the old job still read
/// unfinished, queued nothing, and the block was never voided. (The reconciliation command locks
/// the slot itself; the dispatcher's decline had only this.)
#[tokio::test]
async fn a_decline_racing_the_end_job_s_give_up_still_queues_an_end_job() {
    let Some(pool) = pool().await else { return };
    let (rail, scope) = own_rail();
    let buyer = ulid::Ulid::new().to_string();
    let (slot_id, capture_ref) =
        a_declined_capture_lane_sale(&pool, &scope, &unique("wrace"), &buyer).await;
    ended_hours_ago(&pool, &slot_id, 30).await;
    let ended = job_of(&pool, engine::ENDED_JOB, &capture_ref).await;
    let rail_job: i64 = sqlx::query_scalar(
        "SELECT id FROM ever_now_job WHERE kind = 'money.rail' AND payload->>'movement_key' = $1",
    )
    .bind(engine::capture_movement_key(&capture_ref))
    .fetch_one(&pool)
    .await
    .expect("the capture's rail job");

    // The end job is running: it came due at the block's end, long past.
    sqlx::query("UPDATE ever_now_job SET run_at = now() - interval '30 hours' WHERE id = $1")
        .bind(ended)
        .execute(&pool)
        .await
        .expect("the end job came due");

    let mut holder = pool.acquire().await.expect("connection");
    let mut end_job = holder.begin().await.expect("begin");
    sqlx::query("SELECT 1 FROM p_auction.slot WHERE capture_ref = $1 FOR UPDATE")
        .bind(&capture_ref)
        .execute(&mut *end_job)
        .await
        .expect("the end job's lock");
    sqlx::query("UPDATE ever_now_job SET completed_at = now() WHERE id = $1")
        .bind(ended)
        .execute(&mut *end_job)
        .await
        .expect("the end job gives up");
    let (dispatch_pool, dispatch_scope) = (pool.clone(), scope.clone());
    let context = RailContext {
        rail: Arc::clone(&rail) as Arc<dyn ever_now_payments_api::PaymentRail>,
        outcomes: vec![Arc::clone(&rail) as Arc<dyn ever_now_payments_api::RailOutcomes>],
        checkout: None,
    };
    let dispatcher = tokio::spawn(async move {
        run_one(&dispatch_pool, &dispatch_scope, &context, rail_job)
            .await
            .expect("the dispatcher runs")
    });
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    end_job.commit().await.expect("the end job commits");
    let decline = dispatcher.await.expect("the dispatcher");
    assert_eq!(decline.parked, 1, "declined: {decline:?}");

    let again = job_of(&pool, engine::ENDED_JOB, &capture_ref).await;
    assert_ne!(
        again, ended,
        "a new end job was queued after the old one gave up"
    );
    let context = RailContext {
        rail: Arc::clone(&rail) as Arc<dyn ever_now_payments_api::PaymentRail>,
        outcomes: Vec::new(),
        checkout: None,
    };
    let report = run_one(&pool, &scope, &context, again)
        .await
        .expect("the worker runs");
    assert_eq!(report.completed, 1, "{report:?}");
    assert_eq!(release_state(&pool, &slot_id).await, "void");
}

/// `--declined` refuses, writing nothing, when it cannot repair everything — here
/// a gate already `released`, whose seller's release-settle a decline does not reverse — and with
/// `--force-partial` records the decline and says what is left, never "voided and cancelled". The
/// control is the parked test: a pending gate is declined in full.
#[tokio::test]
async fn a_decline_that_cannot_repair_everything_says_so() {
    let Some(pool) = pool().await else { return };
    let (slot_id, capture_ref, _) = a_parked_sale(&pool).await;
    let movement = engine::capture_movement_key(&capture_ref);
    sqlx::query("UPDATE p_auction.slot SET release_state = 'released' WHERE id = $1")
        .bind(&slot_id)
        .execute(&pool)
        .await
        .expect("released before the decline was known");
    let declined = ever_now_worker::rail::CaptureAnswer::Declined {
        reason: "card_declined".to_owned(),
    };
    let refused = ever_now_worker::rail::reconcile_parked_capture(
        &pool, &movement, &declined, &slot_id, false,
    )
    .await
    .expect_err("refused without --force-partial");
    assert!(
        refused.starts_with("a decline cannot fully repair this sale: the gate is `released`"),
        "{refused}"
    );
    assert_eq!(
        call_state(&pool, &capture_ref).await.0,
        "parked",
        "nothing written"
    );

    let summary = ever_now_worker::rail::reconcile_parked_capture(
        &pool, &movement, &declined, &slot_id, true,
    )
    .await
    .expect("forced");
    assert!(
        summary.contains("its block is NOT voided or cancelled"),
        "{summary}"
    );
    assert!(!summary.contains("voided and cancelled"), "{summary}");
    assert!(
        summary.contains("WARNING, left to repair by hand"),
        "{summary}"
    );
}

/// A refund that stopped behind the parked capture — waiting on it as its
/// prerequisite, or parked — is listed when the capture is described and when it is reconciled as
/// succeeded, with the runbook step, because nothing resends a parked one by itself. The control: a
/// refund of another capture is not listed.
#[tokio::test]
async fn a_refund_stopped_behind_the_capture_is_listed() {
    let Some(pool) = pool().await else { return };
    let (slot_id, capture_ref, buyer) = a_parked_sale(&pool).await;
    let movement = engine::capture_movement_key(&capture_ref);
    let refund = |capture: String, parked: bool| {
        let pool = pool.clone();
        let buyer = buyer.clone();
        async move {
            sqlx::query_scalar::<_, i64>(
                "INSERT INTO ever_now_job (kind, payload, run_at, parked_at)
                 VALUES ('money.rail',
                         jsonb_build_object('movement_key', 'money.refund_committed|' || $1,
                                            'command', jsonb_build_object('Refund',
                                                jsonb_build_object('capture_id', $1::TEXT,
                                                                   'payer', $2::TEXT))),
                         now(), CASE WHEN $3 THEN now() END)
                 RETURNING id",
            )
            .bind(capture)
            .bind(buyer)
            .bind(parked)
            .fetch_one(&pool)
            .await
            .expect("a refund job")
        }
    };
    let stopped = refund(capture_ref.clone(), true).await;
    let elsewhere = refund(unique("othercapture"), true).await;

    let sale = ever_now_worker::rail::describe_parked_capture(&pool, &movement)
        .await
        .expect("described");
    let listed: Vec<(i64, bool)> = sale
        .waiting_refunds
        .iter()
        .map(|refund| (refund.job_id, refund.parked))
        .collect();
    assert_eq!(listed, vec![(stopped, true)], "not #{elsewhere}");

    let summary = ever_now_worker::rail::reconcile_parked_capture(
        &pool,
        &movement,
        &ever_now_worker::rail::CaptureAnswer::Succeeded {
            rail_ref: format!("fake_capture_{}", unique("x")),
        },
        &slot_id,
        false,
    )
    .await
    .expect("reconciled");
    assert!(
        summary.contains(&format!("refund job #{stopped}"))
            && summary.contains("Refunds stopped behind a parked capture"),
        "{summary}"
    );
    // The fabricated refund jobs are not this suite's to run.
    sqlx::query("UPDATE ever_now_job SET completed_at = now() WHERE id = ANY($1)")
        .bind(vec![stopped, elsewhere])
        .execute(&pool)
        .await
        .expect("retire the fixtures");
}

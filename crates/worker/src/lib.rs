// SPDX-License-Identifier: Apache-2.0
//! `ever-now-worker` — the job runner.
//!
//! Claims due jobs with `FOR UPDATE SKIP LOCKED` (many workers, no coordination) and runs each
//! handler **inside one transaction with the job's completion**: the handler's effects, its
//! domain writes and the job's `completed_at` commit together or the job stays claimed-but-due
//! and is retried. A handler that cannot run — unknown kind, transient failure — releases the
//! job with a delay rather than completing it, because silently completing work that did not
//! happen is how an auction stays open for ever with every check green.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

pub mod gauzy;
pub mod payout_events;
pub mod rail;
pub mod refund_events;

use std::sync::Arc;

use ever_now_checkout::{CheckoutDeps, VOID_JOB, sweep, transfers, voids};
use ever_now_notifier_api::MailDelivery;
use ever_now_payments_api::{PaymentRail, RailOutcomes};
use ever_now_plugin_auction::engine::TRANSFER_JOB;
use ever_now_plugin_auction::{MANIFEST as AUCTION, pool, service};
use ever_now_plugin_feedback::MANIFEST as FEEDBACK;
use ever_now_plugin_host::MoneyScope;
use ever_now_plugin_mail_resend::{DRAIN_BATCH, DrainReport, PROVIDER_HOLD, drain_pass};
use ever_now_plugin_trials::{EXPIRE_JOB, MANIFEST as TRIALS};
use sqlx::{Acquire, PgPool};
use time::OffsetDateTime;
use tracing::{info, warn};

/// Why a job did not complete, and therefore what should happen to it.
///
/// # Why two variants and not a string
///
/// A single failure shape — every error releases the job for a flat sixty seconds, for ever — is
/// right for a transient fault and catastrophic for a permanent one — a
/// declined card would be re-presented to the rail every minute until somebody noticed, and
/// "somebody notices" is not a mechanism. The payment contract's own errors already carry this
/// distinction (`Retryable` versus `Declined`/`Permanent`); this type is where the worker stops
/// throwing it away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobFailure {
    /// Try again later, backing off. The condition is expected to clear on its own.
    Retry(String),
    /// Stop. Nothing about waiting makes this succeed, and repeating it may do harm.
    Park(String),
}

impl JobFailure {
    /// The operator-facing reason, whichever variant this is.
    #[must_use]
    pub fn message(&self) -> &str {
        match self {
            Self::Retry(message) | Self::Park(message) => message,
        }
    }
}

/// The rail this worker moves money through, and every way it learns of later facts.
///
/// `outcomes` is a LIST because a real deployment has two sources and must drain both: the
/// durable inbox the API writes verified notifications into (`ever_now_rail_event`), and — under the
/// fake — the rail's own in-process queue. They were one `Option` when a webhook route did not
/// exist yet; making it a list is what lets one resolver serve the demo and the deployment, so
/// the path a refund takes in a test is the path it takes in production.
///
/// Empty is legitimate: a rail whose facts arrive nowhere this worker can see.
///
/// # Why the checkout rides along
///
/// Three of this worker's mechanisms are the checkout's: the `checkout.void` job that gives a
/// refused buyer's hold back, the sweep that books a purchase whose delivery never arrived, and
/// the read-back both of those make at the rail. Each needs the action layer's backend and its
/// money scope, and neither the job queue nor the rail context could reach them — so the jobs
/// PARKED and the sweep had no caller at all. `None` is legitimate and means exactly what it
/// says: a worker on a deployment with no checkout surface, which is every pre-checkout stack.
#[derive(Clone)]
pub struct RailContext {
    /// The live rail.
    pub rail: Arc<dyn PaymentRail>,
    /// Every source of rail facts this worker drains, in order.
    pub outcomes: Vec<Arc<dyn RailOutcomes>>,
    /// The checkout action layer, when this deployment takes payment at a checkout.
    pub checkout: Option<CheckoutDeps>,
}

impl std::fmt::Debug for RailContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RailContext")
            .field("rail", &self.rail.rail().as_str())
            .field("outcome_sources", &self.outcomes.len())
            .field("checkout", &self.checkout.is_some())
            .finish()
    }
}

/// What one pass over the queue did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WorkReport {
    /// Jobs run to completion.
    pub completed: usize,
    /// Jobs released for retry.
    pub released: usize,
    /// Jobs stopped for a human. **Not** a synonym for failed-and-forgotten: a parked job's work
    /// did not happen and the ledger still says so.
    pub parked: usize,
}

impl WorkReport {
    /// Whether the pass found nothing to do.
    #[must_use]
    pub const fn is_idle(&self) -> bool {
        self.completed == 0 && self.released == 0 && self.parked == 0
    }
}

/// Releases a claimed job for a later retry after a fixed delay.
///
/// Retained beside [`release_with_backoff`] rather than replaced by it: a caller that knows the
/// right delay — a scheduled retry, a test — should not have it computed from an attempt count.
/// The rail dispatcher wants the ladder; this is still the right tool for a job that does not.
pub async fn release_job(pool: &PgPool, id: i64, delay_seconds: i32) {
    let result = sqlx::query(
        "UPDATE ever_now_job SET claimed_at = NULL, run_at = now() + make_interval(secs => $2::int)
         WHERE id = $1",
    )
    .bind(id)
    .bind(delay_seconds)
    .execute(pool)
    .await;
    if let Err(error) = result {
        warn!(job = id, %error, "failed to release job; it stays claimed until an operator looks");
    }
}

/// What running one job came to, for the report: done, put back to its own instant, or — its
/// claim gone stale and taken over by another worker — rolled back and left to that worker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ran {
    Completed,
    Deferred,
    Superseded,
}

/// A timed handler's answer: nothing more to do, or "not yet — run me again at this instant".
type Timed = Result<Option<OffsetDateTime>, JobFailure>;

/// Runs one job to completion inside one transaction.
///
/// The rail handler is the exception and owns its own transactions: its middle phase is a network
/// call, and the whole point of the design is that no transaction is open across it.
///
/// # Timed jobs that come due early
///
/// The queue hands a job out by the database's clock, and the timed handlers below decide by that
/// clock alone, read after their locks (`service::Timing`) — this process's clock is no input. One
/// that is still early — the slot moved, the round was extended, a capture has not answered — is
/// put back to the instant it names, in this transaction and only while this worker still holds
/// the claim, and the claim it took is not counted as an attempt: waiting for the right moment is
/// not a failure.
///
/// # A claim taken over mid-run
///
/// A claim older than five minutes is handed to another worker (`claim_job`). A run that slow
/// still holds its transaction, so it must not commit what it did: completing the job and putting
/// it back both write only while the claim is the stamp read here, and when it is not, the whole
/// transaction rolls back — effects, events and all — and the takeover's run is the one that counts
/// (spec 033).
async fn run_job(
    pool: &PgPool,
    scope: &MoneyScope,
    rail: &RailContext,
    id: i64,
    claim: Option<OffsetDateTime>,
    kind: &str,
    payload: &serde_json::Value,
) -> Result<Ran, JobFailure> {
    if kind == ever_now_plugin_host::RAIL_JOB_KIND {
        // The checkout backend is where a seller's payouts are routed (spec 034 FR-029); a
        // worker with no checkout surface pays at whatever the rail itself is configured with.
        let payees = rail.checkout.as_ref().map(|deps| deps.backend.as_ref());
        return rail::dispatch(pool, scope, &rail.rail, payees, (id, claim), payload)
            .await
            .map(|dispatched| match dispatched {
                rail::Dispatched::Completed => Ran::Completed,
                rail::Dispatched::Superseded => Ran::Superseded,
            });
    }
    // The two checkout jobs, before a transaction is opened: each makes a network call in the
    // middle and owns its own transactions, exactly as the rail dispatcher does. Both are
    // idempotent when re-run — the transfer re-reads `transfer_key`, the void re-reads the
    // payment at the rail — so completing the job in a SECOND transaction is safe: the worst a
    // crash between them buys is one more read-back.
    if kind == TRANSFER_JOB {
        return transfer(pool, scope, id, payload)
            .await
            .map(|()| Ran::Completed);
    }
    if kind == VOID_JOB {
        return void(pool, rail, id, payload).await.map(|()| Ran::Completed);
    }

    let mut conn = pool.acquire().await.map_err(retry)?;
    let mut tx = conn.begin().await.map_err(retry)?;

    let deferred = match kind {
        "auction.close" => close_auction(&mut tx, scope, payload).await?,
        // The block's end and start. Extracted rather than inlined: `run_job` is a dispatch table,
        // and every arm inline pushed it past the line budget, which is the budget doing its job.
        "slot.ended" => announce_block_ended(&mut tx, scope, payload).await?,
        "slot.started" => announce_block_started(&mut tx, scope, payload).await?,
        "escrow.release" => release_escrow(&mut tx, scope, payload).await?,
        "feedback.reveal" => announce_feedback(&mut tx, scope, payload).await?,
        EXPIRE_JOB => expire_trial(&mut tx, scope, payload).await?,
        pool::TRANSFER_JOB => pay_slice(&mut tx, scope, payload).await?,
        pool::EXPIRE_JOB => expire_pool(&mut tx, scope, payload).await?,
        pool::MONEY_BACK_JOB => return_hours(&mut tx, scope, payload).await?,
        other => {
            return Err(JobFailure::Park(format!(
                "no handler for job kind `{other}`"
            )));
        }
    };

    let (held, ran) = match deferred {
        Some(at) => (defer_job(&mut tx, id, claim, at).await?, Ran::Deferred),
        None => (
            ever_now_db::complete_claimed_job(&mut tx, id, claim)
                .await
                .map_err(retry)?,
            Ran::Completed,
        ),
    };
    if !held {
        tx.rollback().await.map_err(retry)?;
        warn!(
            job = id,
            kind, "the job's claim was taken over mid-run; rolled back and left to that worker"
        );
        return Ok(Ran::Superseded);
    }
    tx.commit().await.map_err(retry)?;
    Ok(ran)
}

/// Puts a claimed job back to run at `at` — the instant its condition will hold — inside the
/// handler's transaction, and only if this worker still holds the claim it was handed (a claim
/// older than five minutes can be taken over, and a deferral must not undo another worker's run):
/// `false` when it does not. The claim does not count as an attempt: the queue added one when it
/// handed the job out, and waiting for the right moment is not a failure that should ever push a
/// job towards a park.
async fn defer_job(
    tx: &mut sqlx::PgConnection,
    id: i64,
    claim: Option<OffsetDateTime>,
    at: OffsetDateTime,
) -> Result<bool, JobFailure> {
    let deferred = sqlx::query(
        "UPDATE ever_now_job
            SET claimed_at = NULL, run_at = $3, attempts = GREATEST(attempts - 1, 0)
          WHERE id = $1 AND claimed_at IS NOT DISTINCT FROM $2 AND completed_at IS NULL",
    )
    .bind(id)
    .bind(claim)
    .bind(at)
    .execute(&mut *tx)
    .await
    .map_err(retry)?;
    Ok(deferred.rows_affected() == 1)
}

/// The `auction.close` job. A won close publishes `time.slot_won`, whose other plugins' facts are
/// filled in this transaction (spec 033 FR-005); a lapse passes through untouched.
async fn close_auction(
    tx: &mut sqlx::PgConnection,
    scope: &MoneyScope,
    payload: &serde_json::Value,
) -> Timed {
    let Some(seller) = payload.get("seller").and_then(|v| v.as_str()) else {
        return Err(JobFailure::Park(
            "auction.close payload names no seller".to_owned(),
        ));
    };
    // The round this job closes (spec 033); a job queued before close jobs
    // named their round has none.
    let round = payload.get("auction").and_then(|v| v.as_str());
    let placed = match service::close_due(tx, seller, round).await.map_err(retry)? {
        service::Timing::Due(placed) => placed,
        service::Timing::Later(at) => return Ok(Some(at)),
        service::Timing::Never => return Ok(None),
    };
    let effects = ever_now_checkout::sale_facts::fill(tx, placed.effects)
        .await
        .map_err(retry)?;
    ever_now_plugin_host::apply(tx, AUCTION.id, AUCTION.capabilities, scope, &effects)
        .await
        .map_err(retry)?;
    info!(seller, outcome = %placed.response["outcome"], "auction closed");
    Ok(None)
}

/// The `pool.transfer` job: one part of a pool goes to its seller (spec 039 FR-016). It may run with no
/// network call in the middle: the transfer it books is the rail's own job.
async fn pay_slice(
    tx: &mut sqlx::PgConnection,
    scope: &MoneyScope,
    payload: &serde_json::Value,
) -> Timed {
    let text = |name: &str| payload.get(name).and_then(serde_json::Value::as_str);
    let (Some(slice), Some(seller)) = (text("slice"), text("seller")) else {
        return Err(JobFailure::Park(
            "pool.transfer payload names no slice and seller".to_owned(),
        ));
    };
    ever_now_checkout::transfers::run_slice_transfer(tx, scope, slice, seller)
        .await
        .map_err(retry)
}

/// The `pool.expire` job: a pool's last day has passed, and what nobody used of it is its seller's
/// (spec 039 FR-019).
async fn expire_pool(
    tx: &mut sqlx::PgConnection,
    scope: &MoneyScope,
    payload: &serde_json::Value,
) -> Timed {
    let Some(slot) = payload.get("slot").and_then(|v| v.as_str()) else {
        return Err(JobFailure::Park(
            "pool.expire payload names no slot".to_owned(),
        ));
    };
    let effects = match pool::expire(tx, slot).await.map_err(retry)? {
        pool::Expiry::Due(effects) => effects,
        pool::Expiry::Later(at) => return Ok(Some(at)),
        pool::Expiry::Never => return Ok(None),
    };
    ever_now_plugin_host::apply(tx, AUCTION.id, AUCTION.capabilities, scope, &effects)
        .await
        .map_err(retry)?;
    info!(slot, "pool expired");
    Ok(None)
}

/// The `pool.money_back` job: a buyer asked for the hours nobody used, and the seller's reports have had
/// their time to arrive (spec 039 FR-020).
async fn return_hours(
    tx: &mut sqlx::PgConnection,
    scope: &MoneyScope,
    payload: &serde_json::Value,
) -> Timed {
    let Some(slot) = payload.get("slot").and_then(|v| v.as_str()) else {
        return Err(JobFailure::Park(
            "pool.money_back payload names no slot".to_owned(),
        ));
    };
    ever_now_checkout::usage::decide_money_back(tx, scope, slot)
        .await
        .map_err(retry)
}

/// The `escrow.release` job: silence through the window releases the seller's money (D40.1).
async fn release_escrow(
    tx: &mut sqlx::PgConnection,
    scope: &MoneyScope,
    payload: &serde_json::Value,
) -> Timed {
    let Some(capture_ref) = payload.get("capture_ref").and_then(|v| v.as_str()) else {
        return Err(JobFailure::Park(
            "escrow.release payload names no capture_ref".to_owned(),
        ));
    };
    let placed = match service::release_due(tx, capture_ref).await.map_err(retry)? {
        service::Timing::Due(placed) => placed,
        service::Timing::Later(at) => return Ok(Some(at)),
        service::Timing::Never => return Ok(None),
    };
    ever_now_plugin_host::apply(tx, AUCTION.id, AUCTION.capabilities, scope, &placed.effects)
        .await
        .map_err(retry)?;
    info!(capture_ref, "escrow released on silence");
    Ok(None)
}

/// The deadline half of D5's double-blind reveal — and it ANNOUNCES, it does not reveal.
///
/// By the time this runs the pair is already visible to every reader, because visibility is
/// derived from the `p_feedback.is_revealed` predicate rather than from a flag some job flips. A
/// worker that never runs therefore costs a live patch on the seller's profile — never a review
/// nobody can see, and never a pair stuck invisible behind a stalled queue. That is the whole
/// reason the reveal is a predicate and not a column.
///
/// Parking rather than retrying on a payload with no block matches the other arms: a malformed
/// payload will not become well-formed on the fourth attempt.
async fn announce_feedback(
    tx: &mut sqlx::PgConnection,
    scope: &MoneyScope,
    payload: &serde_json::Value,
) -> Timed {
    let Some(block) = payload.get("block").and_then(|value| value.as_str()) else {
        return Err(JobFailure::Park(
            "feedback.reveal payload names no block".to_owned(),
        ));
    };
    let announced = match ever_now_plugin_feedback::announce_due(tx, block)
        .await
        .map_err(retry)?
    {
        ever_now_plugin_feedback::Reveal::Due(announced) => announced,
        ever_now_plugin_feedback::Reveal::Later(at) => return Ok(Some(at)),
        ever_now_plugin_feedback::Reveal::Never => return Ok(None),
    };
    ever_now_plugin_host::apply(
        tx,
        FEEDBACK.id,
        FEEDBACK.capabilities,
        scope,
        &announced.effects,
    )
    .await
    .map_err(retry)?;
    info!(
        block = announced.block_id,
        "feedback pair announced at its deadline"
    );
    Ok(None)
}

/// The `trial.expire` job (spec 040 FR-010): an application nobody decided, or an approval nobody
/// paid, runs out at its deadline, and the operator window an approval held is free again in the same
/// transaction. It charges nothing and returns nothing, because nothing was taken.
async fn expire_trial(
    tx: &mut sqlx::PgConnection,
    scope: &MoneyScope,
    payload: &serde_json::Value,
) -> Timed {
    let Some(id) = payload.get("application").and_then(|value| value.as_str()) else {
        return Err(JobFailure::Park(
            "trial.expire payload names no application".to_owned(),
        ));
    };
    let expired = match ever_now_plugin_trials::expire_due(tx, id)
        .await
        .map_err(retry)?
    {
        ever_now_plugin_trials::Expiry::Due(expired) => expired,
        ever_now_plugin_trials::Expiry::Later(at) => return Ok(Some(at)),
        ever_now_plugin_trials::Expiry::Never => return Ok(None),
    };
    ever_now_plugin_auction::operator::release(
        tx,
        ever_now_plugin_auction::operator::Holder::Trial(id),
        OffsetDateTime::now_utc(),
    )
    .await
    .map_err(retry)?;
    let effects = ever_now_checkout::sale_facts::fill(tx, expired.effects)
        .await
        .map_err(retry)?;
    ever_now_plugin_host::apply(tx, TRIALS.id, TRIALS.capabilities, scope, &effects)
        .await
        .map_err(retry)?;
    info!(
        application = id,
        seller = expired.application.seller_handle,
        "trial application ran out"
    );
    Ok(None)
}

/// The application a capture's sale was a trial for, locked for the rest of the job (spec 040).
///
/// Before the slot, because that is the order the seller's cancellation takes the two in: a start and
/// a cancellation that meet wait for each other instead of deadlocking.
async fn lock_trial(
    tx: &mut sqlx::PgConnection,
    capture_ref: &str,
) -> Result<Option<String>, JobFailure> {
    let trial = ever_now_plugin_auction::store::trial_of_capture(tx, capture_ref)
        .await
        .map_err(retry)?;
    if let Some(id) = trial.as_deref() {
        ever_now_plugin_trials::store::lock(tx, id)
            .await
            .map_err(retry)?;
    }
    Ok(trial)
}

/// Marks a trial's application with what its slot has just become: ended, or never paid for.
async fn end_trial(
    tx: &mut sqlx::PgConnection,
    scope: &MoneyScope,
    id: &str,
    declined: bool,
) -> Result<(), JobFailure> {
    if !declined {
        return ever_now_plugin_trials::ended(tx, id).await.map_err(retry);
    }
    let Some(expired) = ever_now_plugin_trials::payment_declined(tx, id)
        .await
        .map_err(retry)?
    else {
        return Ok(());
    };
    let effects = ever_now_checkout::sale_facts::fill(tx, expired.effects)
        .await
        .map_err(retry)?;
    ever_now_plugin_host::apply(tx, TRIALS.id, TRIALS.capabilities, scope, &effects)
        .await
        .map(drop)
        .map_err(retry)
}

/// The `slot.ended` job: publish the fact that a purchased block's time has passed.
///
/// Announces and moves nothing — an empty money command list — which is why it runs in the
/// caller's transaction beside the release job rather than in the money-handling path above.
async fn announce_block_ended(
    tx: &mut sqlx::PgConnection,
    scope: &MoneyScope,
    payload: &serde_json::Value,
) -> Timed {
    let Some(capture_ref) = payload.get("capture_ref").and_then(|v| v.as_str()) else {
        return Err(JobFailure::Park(
            "slot.ended payload names no capture_ref".to_owned(),
        ));
    };
    let trial = lock_trial(tx, capture_ref).await?;
    let placed = match service::ended_due(tx, capture_ref).await.map_err(retry)? {
        service::Timing::Due(placed) => placed,
        service::Timing::Later(at) => return Ok(Some(at)),
        service::Timing::Never => return Ok(None),
    };
    ever_now_plugin_host::apply(tx, AUCTION.id, AUCTION.capabilities, scope, &placed.effects)
        .await
        .map_err(retry)?;
    let declined = placed.response["outcome"] == "capture_declined";
    if let Some(id) = trial.as_deref() {
        end_trial(tx, scope, id, declined).await?;
    }
    if declined {
        // Voiding cleared the sale's `settled_at` (spec 033), so the earned
        // pools' "Time sold" moved with no ledger entry to say so: tell them, in this transaction,
        // exactly as a settle does (`ever_now_plugin_host::EARNINGS_SETTLED`).
        ever_now_db::OutboxWriter::append(
            tx,
            &ever_now_core::PendingEvent::new(
                ever_now_plugin_host::EARNINGS_TOPIC,
                ever_now_plugin_host::EARNINGS_SETTLED,
                serde_json::json!({}),
            ),
        )
        .await
        .map_err(retry)?;
        info!(capture_ref, slot = %placed.response["slot_id"], "block voided: its capture was declined");
        return Ok(None);
    }
    info!(
        capture_ref,
        slot = %placed.response["slot_id"],
        "block ended; the refusal window is open"
    );
    Ok(None)
}

/// The `slot.started` job: publish the fact that a purchased block's time has begun (spec 033
/// FR-012), with the seller's workspace and operator filled in this transaction. Moves nothing.
async fn announce_block_started(
    tx: &mut sqlx::PgConnection,
    scope: &MoneyScope,
    payload: &serde_json::Value,
) -> Timed {
    let Some(capture_ref) = payload.get("capture_ref").and_then(|v| v.as_str()) else {
        return Err(JobFailure::Park(
            "slot.started payload names no capture_ref".to_owned(),
        ));
    };
    let trial = lock_trial(tx, capture_ref).await?;
    let placed = match service::started_due(tx, capture_ref).await.map_err(retry)? {
        service::Timing::Due(placed) => placed,
        service::Timing::Later(at) => return Ok(Some(at)),
        service::Timing::Never => return Ok(None),
    };
    let effects = ever_now_checkout::sale_facts::fill(tx, placed.effects)
        .await
        .map_err(retry)?;
    ever_now_plugin_host::apply(tx, AUCTION.id, AUCTION.capabilities, scope, &effects)
        .await
        .map_err(retry)?;
    if let Some(id) = trial.as_deref() {
        ever_now_plugin_trials::started(tx, id)
            .await
            .map_err(retry)?;
    }
    info!(capture_ref, slot = %placed.response["slot_id"], "block started");
    Ok(None)
}

/// The seller's transfer (D77 Express, D91/D92 timing).
///
/// Every won sale enqueues one of these, and without this handler every single one would PARK:
/// the buyer's money captured, the ledger crediting `seller:{handle}`, and nothing discharging
/// that obligation. A parked job is silent by construction — the
/// queue drains, the dashboards stay green, and the seller is the one who finds out.
async fn transfer(
    pool: &PgPool,
    scope: &MoneyScope,
    id: i64,
    payload: &serde_json::Value,
) -> Result<(), JobFailure> {
    let (Some(capture_ref), Some(seller)) = (
        payload.get("capture_ref").and_then(|v| v.as_str()),
        payload.get("seller").and_then(|v| v.as_str()),
    ) else {
        return Err(JobFailure::Park(
            "payout.transfer payload names no capture_ref and seller".to_owned(),
        ));
    };
    let report = transfers::run_transfer(pool, scope, capture_ref, seller)
        .await
        .map_err(permanent_or_retry)?;
    match &report {
        transfers::TransferReport::Transferred { key } => {
            info!(capture_ref, seller, key, "seller transfer booked");
        }
        transfers::TransferReport::Rescheduled { due } => {
            info!(capture_ref, seller, %due, "transfer not due yet; re-queued");
        }
        transfers::TransferReport::Skipped(why) => {
            info!(capture_ref, seller, why, "transfer skipped");
        }
    }
    complete(pool, id).await
}

/// The refused or abandoned hold's release.
///
/// Needs the checkout action layer, so a worker without one PARKS rather than pretending: a
/// deployment that books checkouts and runs a worker that cannot reach them is a misconfiguration
/// an operator must see, not a hold quietly left standing on somebody's card.
async fn void(
    pool: &PgPool,
    rail: &RailContext,
    id: i64,
    payload: &serde_json::Value,
) -> Result<(), JobFailure> {
    let Some(deps) = rail.checkout.as_ref() else {
        return Err(JobFailure::Park(
            "this worker has no checkout rail, so it cannot release a checkout's hold".to_owned(),
        ));
    };
    let (Some(checkout_id), Some(payment)) = (
        payload.get("checkout_id").and_then(|v| v.as_str()),
        payload.get("rail_ref").and_then(|v| v.as_str()),
    ) else {
        return Err(JobFailure::Park(
            "checkout.void payload names no checkout_id and rail_ref".to_owned(),
        ));
    };
    let report = voids::run_void(
        pool,
        deps,
        &rail.rail,
        checkout_id,
        payment,
        OffsetDateTime::now_utc(),
    )
    .await
    .map_err(permanent_or_retry)?;
    match &report {
        voids::VoidReport::Later(why) => {
            // Not a failure: the rail is mid-decision. Released for the ladder, not parked.
            return Err(JobFailure::Retry(format!("void deferred: {why}")));
        }
        other => info!(checkout = checkout_id, payment, ?other, "checkout void ran"),
    }
    complete(pool, id).await
}

/// Marks a job done in its own transaction, for the handlers that own theirs.
async fn complete(pool: &PgPool, id: i64) -> Result<(), JobFailure> {
    let mut conn = pool.acquire().await.map_err(retry)?;
    let mut tx = conn.begin().await.map_err(retry)?;
    ever_now_db::complete_job(&mut tx, id)
        .await
        .map_err(retry)?;
    tx.commit().await.map_err(retry)?;
    Ok(())
}

/// A checkout action's error, classified for the queue.
///
/// `Invalid` and `NotFound` will not become true by waiting — a slot that does not exist, a
/// payload the engine refuses — so they PARK where a human reads them. Everything else is
/// storage or the rail, and those clear on their own.
fn permanent_or_retry(error: ever_now_core::EverNowError) -> JobFailure {
    match error {
        ever_now_core::EverNowError::Invalid(_) | ever_now_core::EverNowError::NotFound(_) => {
            JobFailure::Park(error.to_string())
        }
        other => JobFailure::Retry(other.to_string()),
    }
}

/// Anything that went wrong reaching the database is transient by nature: the row is still there
/// and the next pass will find it.
fn retry(error: impl std::fmt::Display) -> JobFailure {
    JobFailure::Retry(error.to_string())
}

/// One pass: claim and run jobs until the queue is momentarily empty.
///
/// # Errors
/// Propagates a claim failure — a worker that cannot reach the queue should say so and let its
/// supervisor decide, not spin.
pub async fn work_once(
    pool: &PgPool,
    scope: &MoneyScope,
    rail: &RailContext,
) -> Result<WorkReport, String> {
    work_pass(pool, scope, rail, None).await
}

/// [`work_once`], stopping between jobs once `cancel` fires.
///
/// A pass drains every due job before it returns, so a worker told to stop that finished the whole
/// backlog first would run, on a queue that has fallen behind, far past any orchestrator's grace
/// period. Stopping between jobs loses nothing: each job runs in its own transaction, and the ones
/// not reached stay due for the next worker (the timed jobs' tests leave a shared
/// database a longer backlog).
async fn work_pass(
    pool: &PgPool,
    scope: &MoneyScope,
    rail: &RailContext,
    cancel: Option<&tokio_util::sync::CancellationToken>,
) -> Result<WorkReport, String> {
    let mut report = WorkReport::default();
    loop {
        if cancel.is_some_and(tokio_util::sync::CancellationToken::is_cancelled) {
            return Ok(report);
        }
        let mut conn = pool.acquire().await.map_err(|e| e.to_string())?;
        let Some((id, kind, payload)) = ever_now_db::claim_job(&mut conn)
            .await
            .map_err(|e| e.to_string())?
        else {
            drop(conn);
            return Ok(report);
        };
        drop(conn);

        settle(pool, scope, rail, id, &kind, &payload, &mut report).await;
    }
}

/// Runs one **named** job through exactly the policy [`work_once`] uses, and reports on it alone.
///
/// The job is claimed under the queue's own rules ([`ever_now_db::claim_job_by_id`]), so this cannot
/// run something a worker would refuse to hand out. An idle report means the job was not claimable:
/// already completed, parked, not yet due, or held by a live worker.
///
/// # Why the worker offers this
///
/// An operator re-running a single stopped movement should go through the queue's rules rather than
/// around them; and a test on a shared database must be able to drive **its own** job without
/// `work_once` draining every other test's movements into this process's payment rail.
///
/// # Errors
/// Propagates a claim failure, for the same reason [`work_once`] does.
pub async fn run_one(
    pool: &PgPool,
    scope: &MoneyScope,
    rail: &RailContext,
    id: i64,
) -> Result<WorkReport, String> {
    let mut report = WorkReport::default();
    let mut conn = pool.acquire().await.map_err(|e| e.to_string())?;
    let Some((id, kind, payload)) = ever_now_db::claim_job_by_id(&mut conn, id)
        .await
        .map_err(|e| e.to_string())?
    else {
        drop(conn);
        return Ok(report);
    };
    drop(conn);
    settle(pool, scope, rail, id, &kind, &payload, &mut report).await;
    Ok(report)
}

/// Runs a claimed job and disposes of it: complete, release on the backoff ladder, or park.
///
/// One function so the loop and the single-job entry point cannot drift apart on the decision that
/// matters most — a job released when it should have parked spins against a rail for ever, and a
/// job parked when it should have been released turns a blip into a stopped payment.
async fn settle(
    pool: &PgPool,
    scope: &MoneyScope,
    rail: &RailContext,
    id: i64,
    kind: &str,
    payload: &serde_json::Value,
    report: &mut WorkReport,
) {
    // This worker's claim, as the queue stamped it when it handed the job out: completing it,
    // putting it back and releasing it for a retry each write only while it still holds it.
    // Unreadable, the job is left claimed — the stale-claim takeover
    // runs it again in five minutes — rather than run under a claim nothing can check.
    let claim: Option<OffsetDateTime> =
        match sqlx::query_scalar("SELECT claimed_at FROM ever_now_job WHERE id = $1")
            .bind(id)
            .fetch_one(pool)
            .await
        {
            Ok(claim) => claim,
            Err(error) => {
                warn!(job = id, kind, %error, "could not read the job's claim; it stays claimed");
                return;
            }
        };
    match run_job(pool, scope, rail, id, claim, kind, payload).await {
        Ok(Ran::Completed) => report.completed += 1,
        // Put back to its own instant by the handler, in its transaction (`defer_job`).
        Ok(Ran::Deferred) => report.released += 1,
        // Rolled back: the worker that took the claim over runs it, and counts it.
        Ok(Ran::Superseded) => {}
        Err(JobFailure::Retry(error)) => {
            warn!(job = id, kind, error, "job failed; releasing for retry");
            release_with_backoff(pool, id, claim, &error).await;
            report.released += 1;
        }
        // Parking is loud on purpose. A job that stops is the one state nobody discovers by
        // watching throughput: the queue drains, every dashboard goes green, and the money this
        // job was carrying is simply never moved.
        Err(JobFailure::Park(error)) => {
            warn!(
                job = id,
                kind, error, "job PARKED — it will not run again until a human acts"
            );
            match pool.acquire().await {
                Ok(mut conn) => {
                    if let Err(park) = ever_now_db::park_job(&mut conn, id, &error).await {
                        warn!(job = id, %park, "could not park job; it stays claimed");
                    }
                }
                Err(acquire) => warn!(job = id, %acquire, "could not park job; it stays claimed"),
            }
            report.parked += 1;
        }
    }
}

/// Releases a job on the backoff ladder, recording why.
async fn release_with_backoff(pool: &PgPool, id: i64, claim: Option<OffsetDateTime>, error: &str) {
    let Ok(mut conn) = pool.acquire().await else {
        warn!(
            job = id,
            "could not acquire a connection to release job; it stays claimed"
        );
        return;
    };
    let attempts = sqlx::query_scalar::<_, i32>("SELECT attempts FROM ever_now_job WHERE id = $1")
        .bind(id)
        .fetch_one(&mut *conn)
        .await
        .unwrap_or(1);
    match ever_now_db::release_job_with_backoff(&mut conn, id, claim, attempts, error).await {
        Ok(Some(delay)) => info!(job = id, attempts, delay, "job released for retry"),
        Ok(None) => warn!(
            job = id,
            "a retry found the job's claim taken over; leaving it to that worker"
        ),
        Err(error) => {
            warn!(job = id, %error, "failed to release job; it stays claimed until an operator looks");
        }
    }
}

/// One pass over every source of rail facts this worker drains.
///
/// A real rail delivers these by webhook to an HTTP route, which verifies them and writes them to
/// the durable inbox; the fake accumulates them in process. Both arrive here, and the resolution
/// below is the same code either way — which is the property that makes the fake worth having.
///
/// Returns whether the pass was idle, so the loop can back off. Each source is drained and
/// acknowledged independently: a source that fails to acknowledge must not stop the next one, or
/// one wedged rail would starve every other.
async fn rail_outcomes_once(pool: &PgPool, scope: &MoneyScope, rail: &RailContext) -> bool {
    let mut idle = true;
    for outcomes in &rail.outcomes {
        let events = outcomes.pending().await;
        if events.is_empty() {
            continue;
        }
        let acknowledged = rail::resolve_event_batch(pool, scope, rail.rail.rail(), events).await;
        outcomes.acknowledge(&acknowledged).await;
        if !acknowledged.is_empty() {
            idle = false;
        }
    }
    idle
}

/// One notification fan-out pass (D13): committed events → `mail_outbox`, in the notify
/// plugin's own transaction. Runs beside the job queue in the same loop — the worker is the
/// process that consumes what handlers commit, and this is one more consumer.
async fn notify_once(pool: &PgPool, web_url: &str) -> bool {
    let mut conn = match pool.acquire().await {
        Ok(conn) => conn,
        Err(error) => {
            warn!(%error, "notify pass could not acquire a connection; retrying next loop");
            return true;
        }
    };
    match ever_now_plugin_notify::notify_pass(&mut conn, web_url, 200).await {
        Ok(report) => report.handled == 0,
        Err(error) => {
            warn!(%error, "notify pass failed; retrying next loop");
            true
        }
    }
}

/// One settlement pass (D25's window, ruled by D86): sold slots whose capture has succeeded at
/// the rail get their contact exchange.
///
/// It runs BEFORE the notification pass in the loop for one reason: the exchange publishes the
/// event the notification pass turns into the two contact mails, and running it after would put
/// every exchange one whole idle delay behind the fact that justified it. Ordering is the only
/// coupling; neither pass knows about the other.
async fn settlement_once(pool: &PgPool) -> bool {
    let mut conn = match pool.acquire().await {
        Ok(conn) => conn,
        Err(error) => {
            warn!(%error, "settlement pass could not acquire a connection; retrying next loop");
            return true;
        }
    };
    match ever_now_plugin_auction::settlement::settlement_pass(
        &mut conn,
        OffsetDateTime::now_utc(),
        200,
    )
    .await
    {
        Ok(report) => {
            if report.exchanged > 0 {
                info!(exchanged = report.exchanged, "settlement contact exchange");
            }
            report.is_idle()
        }
        Err(error) => {
            warn!(%error, "settlement pass failed; retrying next loop");
            true
        }
    }
}

/// One mail-delivery pass (D13's delivery half): `mail_outbox` rows → the configured provider,
/// one row per transaction in the plugin's own drain. A pass that could not run reports idle,
/// so the loop backs off rather than spins.
async fn mail_once(pool: &PgPool, delivery: &dyn MailDelivery) -> DrainReport {
    let mut conn = match pool.acquire().await {
        Ok(conn) => conn,
        Err(error) => {
            warn!(%error, "mail drain could not acquire a connection; retrying next loop");
            return DrainReport::default();
        }
    };
    match drain_pass(&mut conn, delivery, DRAIN_BATCH).await {
        Ok(report) => report,
        Err(error) => {
            warn!(%error, "mail drain pass failed; retrying next loop");
            DrainReport::default()
        }
    }
}

/// How often the checkout reconciler runs.
///
/// Paced by its own clock rather than by the job loop's tick, because a pass READS BACK at the
/// rail for every open checkout and the job loop runs twice a second when idle. A minute is far
/// inside `sweep::RECONCILE_AFTER` (ten), so a purchase whose delivery was lost waits minutes,
/// not days — which is the whole point of having a pull reconciler beside the push one.
pub const SWEEP_INTERVAL: std::time::Duration = std::time::Duration::from_secs(60);

/// One reconciliation pass over the open checkouts (spec 010 FR-017).
///
/// # Why the worker runs this at all
///
/// A checkout is booked by a verified delivery from the rail. Deliveries are lost — an endpoint
/// misconfigured for an hour, a deploy in the wrong second, a 500 the rail gives up retrying
/// after three days — and a lost one is a card that was charged for a purchase that does not
/// exist, with no account, no refund and no expiry. `sweep_once` is the mechanism that ends
/// that, and it had NO CALLER: the module was written, tested and never run, which is a
/// reconciler that reconciles nothing.
async fn sweep_pass(pool: &PgPool, rail: &RailContext) {
    let Some(deps) = rail.checkout.as_ref() else {
        return;
    };
    match sweep::sweep_once(pool, deps, OffsetDateTime::now_utc()).await {
        Ok(report) => {
            if !report.is_idle() || report.failed > 0 {
                info!(
                    inspected = report.inspected,
                    booked = report.booked,
                    expired = report.expired,
                    closed = report.closed,
                    reverted = report.reverted,
                    deferred = report.deferred,
                    failed = report.failed,
                    "checkout sweep"
                );
            }
            if report.failed > 0 {
                warn!(
                    failed = report.failed,
                    "the checkout sweep could not reconcile some rows; they are retried next pass"
                );
            }
        }
        Err(error) => warn!(%error, "checkout sweep pass failed; retrying next interval"),
    }
}

/// Emits the persistent parked-job count when it changes.
async fn observe_parked_jobs(pool: &PgPool, previous: &mut Option<i64>) {
    let count = match pool.acquire().await {
        Ok(mut conn) => match ever_now_db::parked_job_count(&mut conn).await {
            Ok(count) => count,
            Err(error) => {
                warn!(%error, "could not read persistent PARKED job count");
                return;
            }
        },
        Err(error) => {
            warn!(%error, "could not acquire connection for PARKED job count");
            return;
        }
    };
    if previous.is_some_and(|old| old == count) {
        return;
    }
    *previous = Some(count);
    if count > 0 {
        warn!(
            parked_jobs = count,
            "persistent PARKED jobs require operator attention"
        );
    } else {
        info!(parked_jobs = count, "persistent PARKED job queue is clear");
    }
}

/// Emits the count of movements that exist only in a seeded corpus, when it changes.
///
/// [`observe_parked_jobs`] for [`ever_now_db::STATE_SEEDED`], and here for the same reason D95 §Q17
/// requires of PARKED: a terminal state that is not a success has to be *observable*, not inferred.
/// Settling within a seeded corpus completes the job exactly as a real settlement does, so the
/// queue looks identical either way and the distinguishing fact lives only in `ever_now_rail_call`.
/// Without this the evidence was one INFO line at the moment of settlement — worthless to an
/// operator who attached afterwards, or who inherited a database somebody else seeded.
///
/// Deliberately INFO at any count, unlike parked. Synthetic money in a seeded environment is the
/// expected state of affairs, not a fault; warning on it would train operators to ignore the line
/// on every dev and stage box and so cost exactly the visibility it is here to provide. What must
/// never happen is the count going unsaid.
async fn observe_seeded_rail_calls(pool: &PgPool, previous: &mut Option<i64>) {
    let count = match pool.acquire().await {
        Ok(mut conn) => match ever_now_db::seeded_call_count(&mut conn).await {
            Ok(count) => count,
            Err(error) => {
                warn!(%error, "could not read the seeded-movement count");
                return;
            }
        },
        Err(error) => {
            warn!(%error, "could not acquire connection for the seeded-movement count");
            return;
        }
    };
    if previous.is_some_and(|old| old == count) {
        return;
    }
    *previous = Some(count);
    if count > 0 {
        info!(
            seeded_movements = count,
            "this database contains money movements that exist only in a seeded corpus: they are \
             terminal, no provider ever saw them, and they are never counted as rail successes"
        );
    } else {
        info!(
            seeded_movements = count,
            "no seeded-corpus money movements in this database"
        );
    }
}

/// Emits the count of given-up, still-unsent mails when it changes — [`observe_parked_jobs`]
/// for the mail queue. The drain warns once at the moment a row is given up; nothing would say
/// it again, and an operator otherwise learns of it from a user who cannot log in.
async fn observe_given_up_mail(pool: &PgPool, previous: &mut Option<i64>) {
    let count = match pool.acquire().await {
        Ok(mut conn) => match ever_now_plugin_mail_resend::given_up_count(&mut conn).await {
            Ok(count) => count,
            Err(error) => {
                warn!(%error, "could not read the GIVEN UP mail count");
                return;
            }
        },
        Err(error) => {
            warn!(%error, "could not acquire connection for the GIVEN UP mail count");
            return;
        }
    };
    if previous.is_some_and(|old| old == count) {
        return;
    }
    *previous = Some(count);
    if count > 0 {
        warn!(
            given_up_mail = count,
            "mails GIVEN UP unsent require operator attention (re-arm: see the mail-resend \
             migration)"
        );
    } else {
        info!(given_up_mail = count, "no mail is given up");
    }
}

/// The mail loop — its own task, deliberately.
///
/// A send may take the provider's full timeout and a pass may hold fifty of them; inline in the
/// money loop, as it first was, a provider outage stalled settlements and refunds for up to
/// thirteen minutes per tick. The money path is privileged (constitution III); the mail queue
/// waits on it, never the other way round.
///
/// Cancellation is honoured **mid-pass**: the pass is dropped, its open transaction rolls back,
/// and the row it was on is unsent for the next worker. A send that was in flight may still have
/// landed at the provider — that is exactly the crash window the idempotency key covers.
async fn mail_loop(
    pool: PgPool,
    delivery: Arc<dyn MailDelivery>,
    idle_delay: std::time::Duration,
    cancel: tokio_util::sync::CancellationToken,
) {
    let mut observed_given_up = None;
    let mut next_observation = tokio::time::Instant::now();
    loop {
        if cancel.is_cancelled() {
            return;
        }
        let report = tokio::select! {
            report = mail_once(&pool, delivery.as_ref()) => report,
            () = cancel.cancelled() => return,
        };
        if report.gave_up > 0 || tokio::time::Instant::now() >= next_observation {
            observe_given_up_mail(&pool, &mut observed_given_up).await;
            next_observation = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
        }
        // A halt is the provider refusing this worker's key or account: hold for as long as the
        // row was held, so the provider sees one request per hold and not one per tick.
        let pause = if report.halted {
            Some(PROVIDER_HOLD)
        } else if report.is_idle() {
            Some(idle_delay)
        } else {
            None
        };
        if let Some(pause) = pause {
            tokio::select! {
                () = tokio::time::sleep(pause) => {},
                () = cancel.cancelled() => return,
            }
        }
    }
}

/// The money loop: jobs, rail outcomes, notification fan-out. Runs until cancelled, sleeping
/// `idle_delay` when there is nothing to do.
async fn money_loop(
    pool: &PgPool,
    scope: &MoneyScope,
    rail: &RailContext,
    web_url: &str,
    idle_delay: std::time::Duration,
    cancel: &tokio_util::sync::CancellationToken,
) {
    let mut observed_parked = None;
    let mut observed_seeded = None;
    let mut next_parked_observation = tokio::time::Instant::now();
    // Not at boot: a worker restarting into a reconciliation pass would read every open
    // checkout back at the rail before it has drained a single job.
    let mut next_sweep = tokio::time::Instant::now() + SWEEP_INTERVAL;
    // One client for the whole loop. A per-attempt client opens a fresh TLS session for every
    // delivery, which makes a healthy endpoint look slow and a busy tick look like an outage. The
    // timeout is short on purpose: the ladder is the retry, so a hung receiver costs one tick
    // rather than a worker.
    let webhook_client = webhook_client();
    loop {
        if cancel.is_cancelled() {
            return;
        }
        let report = match work_pass(pool, scope, rail, Some(cancel)).await {
            Ok(report) => report,
            Err(error) => {
                warn!(%error, "work pass failed; retrying");
                WorkReport::default()
            }
        };
        // Cancelled during the pass: stop here, not after one more round of rail outcomes,
        // settlement, notifications and webhook deliveries.
        if cancel.is_cancelled() {
            return;
        }
        let jobs_idle = report.is_idle();
        if report.parked > 0 || tokio::time::Instant::now() >= next_parked_observation {
            observe_parked_jobs(pool, &mut observed_parked).await;
            // On the parked observation's clock, and at boot with it. The two answer the same
            // operator question from opposite sides — what has stopped, and what was never real —
            // and a seeded corpus that settles silently is as misleading as a park that does.
            observe_seeded_rail_calls(pool, &mut observed_seeded).await;
            next_parked_observation =
                tokio::time::Instant::now() + std::time::Duration::from_secs(30);
        }
        // Drained after the job pass, not before: a refund dispatched in this very pass leaves its
        // settlement waiting, and draining second resolves it in the same tick instead of the next.
        let rail_idle = rail_outcomes_once(pool, scope, rail).await;
        // Before the fan-out: it publishes the event the fan-out turns into the contact mails.
        let settlement_idle = settlement_once(pool).await;
        // The mail a fan-out pass writes is picked up by the mail loop on its own task — within
        // its idle delay, and without this loop ever waiting on a mail provider.
        let notify_idle = notify_once(pool, web_url).await;
        // Beside the notification fan-out and for the same reason: the worker is the process that
        // consumes what handlers commit, and an operator's server is one more consumer. Its own
        // client, built once — a per-attempt client would open a fresh TLS session for every
        // delivery and make a healthy endpoint look slow.
        let webhooks_idle = webhooks_once(pool, &webhook_client).await;
        // On its own clock, and deliberately outside the idle predicate: the sweep is a slow,
        // paced reconciliation, not work that should keep this loop awake.
        if tokio::time::Instant::now() >= next_sweep {
            sweep_pass(pool, rail).await;
            next_sweep = tokio::time::Instant::now() + SWEEP_INTERVAL;
        }
        if jobs_idle && rail_idle && settlement_idle && notify_idle && webhooks_idle {
            tokio::select! {
                () = tokio::time::sleep(idle_delay) => {},
                () = cancel.cancelled() => return,
            }
        }
    }
}

/// Runs until cancelled.
///
/// Two loops on two tasks: the money loop ([`money_loop`]) and, when a provider is configured,
/// the mail loop ([`mail_loop`]). `mail` is the provider that sends what the notify pass and
/// the auth flow queue; `None` means nothing does, and the composition root has already warned
/// about it. Returns once both loops have stopped.
pub async fn run(
    pool: PgPool,
    scope: MoneyScope,
    rail: RailContext,
    mail: Option<Arc<dyn MailDelivery>>,
    web_url: String,
    idle_delay: std::time::Duration,
    cancel: tokio_util::sync::CancellationToken,
) {
    let mail_task = mail.map(|delivery| {
        tokio::spawn(mail_loop(
            pool.clone(),
            delivery,
            idle_delay,
            cancel.clone(),
        ))
    });
    money_loop(&pool, &scope, &rail, &web_url, idle_delay, &cancel).await;
    if let Some(task) = mail_task
        && let Err(error) = task.await
    {
        warn!(%error, "the mail loop ended abnormally");
    }
}

/// The HTTP client every webhook delivery is posted with: a ten-second timeout, and a user agent that
/// names the sender and its version. Public, with [`send_webhook`], so a test can post a real
/// delivery to a receiver of its own and read the exact bytes an integrator would.
#[must_use]
pub fn webhook_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .user_agent(concat!("ever-now-webhooks/", env!("CARGO_PKG_VERSION")))
        .build()
        .unwrap_or_default()
}

/// Posts one delivery and records what happened. Returns whether the ladder is now spent.
///
/// Split from the pass below because it is a different job: this one is about a single HTTP call
/// and its outcome, the pass is about draining a queue. Keeping them together made one function
/// that could not be read without holding both in your head — which is what the line limit is for.
///
/// # The signature is made HERE and never stored
///
/// Standard Webhooks gives a receiver a five-minute tolerance on the timestamp it verifies, and
/// this ladder deliberately waits hours between attempts. A signature minted when the delivery row
/// was written and replayed on the sixth attempt would be ten hours stale — refused by every
/// correct receiver, reported in their logs as "invalid signature" and in ours as nothing at all.
pub async fn send_webhook(
    conn: &mut sqlx::PgConnection,
    client: &reqwest::Client,
    delivery: &ever_now_plugin_webhooks::store::Due,
    now: time::OffsetDateTime,
) -> bool {
    let stamp = now.unix_timestamp();
    // The event's own id and commit time, identical on every attempt (spec 033 FR-001); the
    // attempt's clock is `stamp`, in the signed header only.
    let body = ever_now_plugin_webhooks::store::envelope(delivery);

    let signature =
        match ever_now_plugin_webhooks::sign::sign(&delivery.secret, &delivery.id, stamp, &body) {
            Ok(signature) => signature,
            Err(error) => {
                // A secret that cannot sign is a configuration fault, not a transport one, and
                // retrying it eight times would say nothing new each time.
                warn!(%error, delivery = %delivery.id, "webhook secret cannot sign");
                return ever_now_plugin_webhooks::store::mark_failed(
                    conn,
                    &delivery.id,
                    None,
                    &error.to_string(),
                    now,
                )
                .await
                .unwrap_or(false);
            }
        };

    let sent = client
        .post(&delivery.url)
        .header("content-type", "application/json")
        .header("webhook-id", &delivery.id)
        .header("webhook-timestamp", stamp.to_string())
        .header("webhook-signature", signature)
        .body(body)
        .send()
        .await;

    let outcome = match sent {
        // 2xx is delivered. Everything else is an attempt: a 4xx from a receiver is usually their
        // deploy, and giving up on the first one would punish an integration for a bad afternoon.
        Ok(response) if response.status().is_success() => {
            let status = i32::from(response.status().as_u16());
            ever_now_plugin_webhooks::store::mark_delivered(conn, &delivery.id, status, now)
                .await
                .map(|()| false)
        }
        Ok(response) => {
            let status = i32::from(response.status().as_u16());
            ever_now_plugin_webhooks::store::mark_failed(
                conn,
                &delivery.id,
                Some(status),
                "non-2xx",
                now,
            )
            .await
        }
        Err(error) => {
            ever_now_plugin_webhooks::store::mark_failed(
                conn,
                &delivery.id,
                None,
                &error.to_string(),
                now,
            )
            .await
        }
    };

    outcome.unwrap_or_else(|error| {
        warn!(%error, delivery = %delivery.id, "could not record a webhook attempt");
        false
    })
}

/// One webhook pass: fan out committed events, then post what is due.
///
/// # Why a failure is a recorded attempt and not a retry loop
///
/// The ladder is the retry. A sender that looped on a dead host would hold a connection and a
/// worker tick hostage to somebody else's outage; recording the attempt and moving on is what lets
/// one slow endpoint sit beside a hundred healthy ones without starving them.
///
/// Returns whether the pass was idle, so the loop can back off.
async fn webhooks_once(pool: &PgPool, client: &reqwest::Client) -> bool {
    let mut conn = match pool.acquire().await {
        Ok(conn) => conn,
        Err(error) => {
            warn!(%error, "webhook pass could not acquire a connection; retrying next loop");
            return true;
        }
    };
    if let Err(error) = ever_now_plugin_webhooks::store::fan_out(&mut conn, 200).await {
        warn!(%error, "webhook fan-out failed; retrying next loop");
        return true;
    }

    let now = time::OffsetDateTime::now_utc();
    let due = match ever_now_plugin_webhooks::store::due(&mut conn, now, 50).await {
        Ok(due) => due,
        Err(error) => {
            warn!(%error, "webhook due-read failed; retrying next loop");
            return true;
        }
    };
    if due.is_empty() {
        return true;
    }

    for delivery in due {
        if !send_webhook(&mut conn, client, &delivery, now).await {
            continue;
        }
        // The ladder is spent for this delivery. Whether that disables the ENDPOINT is a question
        // about the last five, asked of the ledger rather than of a counter this process happens
        // to hold — a worker that restarted would lose the counter, and one of three replicas
        // would only ever see its own share of the failures.
        if let Ok(Some(endpoint)) =
            ever_now_plugin_webhooks::store::endpoint_of(&mut conn, &delivery.id).await
        {
            match ever_now_plugin_webhooks::store::disable_if_exhausted(&mut conn, &endpoint).await
            {
                Ok(true) => warn!(%endpoint, "webhook endpoint disabled after repeated give-ups"),
                Ok(false) => {}
                Err(error) => warn!(%error, "could not evaluate webhook endpoint health"),
            }
        }
    }
    false
}

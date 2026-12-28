// SPDX-License-Identifier: Apache-2.0
//! The sweep — the pull reconciler (spec 010 FR-017), and a money hazard if it were only
//! hygiene.
//!
//! An open checkout older than a few minutes is READ BACK at the rail and acted on by what the
//! rail says: a held or captured payment whose delivery never arrived (or was refused mid-flight)
//! is booked exactly as the delivery would have booked it; a payment still awaiting the payer is
//! voided once it is a day old; a payment the rail cancelled closes the checkout. It never voids
//! blind — "pending for 24 h" is not a status, and a `pending` row whose payment is held is a
//! buyer who saw "authorised" and is waiting for a booking.

use ever_now_core::{JobSpec, Result};
use ever_now_payments_api::{InspectedStatus, RailError, RailRef, VoidOutcome};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use tracing::{info, warn};

use crate::booking::{self, BookingOutcome};
use crate::store;
use crate::{CheckoutDeps, VOID_JOB};

/// How old a checkout must be before the sweep reads it back — long enough for the ordinary
/// delivery to have arrived, short enough that a buyer waiting on a lost one is not waiting long.
pub const RECONCILE_AFTER: Duration = Duration::minutes(10);
/// How long a payment may await its payer before the sweep voids it.
pub const EXPIRE_AFTER: Duration = Duration::hours(24);
/// How long a fallback may hold `superseding` before it is presumed dead.
pub const SUPERSEDING_STALE_AFTER: Duration = Duration::minutes(5);
/// How many rows one pass reads.
const BATCH: i64 = 50;

/// What one pass did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SweepReport {
    /// Rows read back at the rail.
    pub inspected: usize,
    /// Purchases booked from a read-back.
    pub booked: usize,
    /// Payments voided and checkouts expired.
    pub expired: usize,
    /// Checkouts closed because the rail had cancelled the payment.
    pub closed: usize,
    /// Dead fallbacks reverted to `pending`.
    pub reverted: usize,
    /// Rows left for a later pass.
    pub deferred: usize,
    /// Rows this pass could not reconcile at all. Counted rather than fatal — see
    /// [`sweep_once`] — and reported so a pass that is quietly failing every row is visible.
    pub failed: usize,
}

impl SweepReport {
    /// Whether the pass found nothing to act on.
    #[must_use]
    pub const fn is_idle(&self) -> bool {
        self.booked == 0 && self.expired == 0 && self.closed == 0 && self.reverted == 0
    }
}

/// One pass over the open checkouts.
///
/// # One bad row may not stop the pass
///
/// Every row is reconciled inside its own error boundary and a failure is COUNTED, not
/// propagated. [`store::open_older_than`] orders oldest first, so if the row loop ended with `?`,
/// a single row whose booking threw (an engine refusal that surfaces as an error rather than an
/// outcome, a poisoned payload) would be hit first on every pass and no later checkout would ever
/// be reconciled again. Held authorisations and unbooked captures would accumulate behind that
/// row in complete silence, which is the failure this
/// module exists to prevent, arriving through its own front door.
///
/// # Errors
/// [`ever_now_core::EverNowError::Upstream`] only when the working set itself cannot be READ — at
/// that point there is nothing to iterate and the caller should hear about it.
pub async fn sweep_once(
    pool: &PgPool,
    deps: &CheckoutDeps,
    now: OffsetDateTime,
) -> Result<SweepReport> {
    let mut report = SweepReport::default();
    let rows = {
        let mut conn = pool.acquire().await.map_err(upstream)?;
        store::open_older_than(&mut conn, now - RECONCILE_AFTER, BATCH).await?
    };
    for row in rows {
        if let Err(error) = one(pool, deps, &row, now, &mut report).await {
            warn!(
                checkout = row.id,
                %error,
                "sweep: this row could not be reconciled; the pass continues without it"
            );
            report.failed += 1;
        }
    }
    Ok(report)
}

/// One checkout read back at the rail and acted on, exactly as a pass would.
///
/// For a delivery that names the payer but not the payment (Ever Pay's "method saved"): rather
/// than wait up to [`RECONCILE_AFTER`] for the next pass, it reads the payer's open checkout now.
/// What it acts on is the rail's own answer for the checkout's payment, never the delivery.
pub(crate) async fn read_back(
    pool: &PgPool,
    deps: &CheckoutDeps,
    row: &store::CheckoutRow,
    now: OffsetDateTime,
) -> Result<SweepReport> {
    let mut report = SweepReport::default();
    one(pool, deps, row, now, &mut report).await?;
    Ok(report)
}

/// One row's reconciliation, by the state it is in.
async fn one(
    pool: &PgPool,
    deps: &CheckoutDeps,
    row: &store::CheckoutRow,
    now: OffsetDateTime,
    report: &mut SweepReport,
) -> Result<()> {
    match row.state.as_str() {
        "superseding" => {
            if now - row.updated_at > SUPERSEDING_STALE_AFTER {
                let mut conn = pool.acquire().await.map_err(upstream)?;
                if store::transition(&mut conn, &row.id, &["superseding"], "pending", now).await? {
                    warn!(checkout = row.id, "reverted a fallback that never finished");
                    report.reverted += 1;
                }
            } else {
                report.deferred += 1;
            }
            Ok(())
        }
        "refused" => {
            // Belt and braces: the void job is queued at refusal; a lost one is re-queued.
            if let Some(payment) = row.rail_ref.as_deref() {
                let mut conn = pool.acquire().await.map_err(upstream)?;
                ever_now_db::enqueue_job_once(
                    &mut conn,
                    &JobSpec::now(
                        VOID_JOB,
                        serde_json::json!({
                            "checkout_id": row.id,
                            "rail_ref": payment,
                            "entity": deps.scope.platform_entity.as_str(),
                        }),
                    ),
                    &format!("{VOID_JOB}:{payment}"),
                )
                .await
                .map_err(upstream)?;
            }
            Ok(())
        }
        _ => reconcile(pool, deps, row, now, report).await,
    }
}

async fn reconcile(
    pool: &PgPool,
    deps: &CheckoutDeps,
    row: &store::CheckoutRow,
    now: OffsetDateTime,
    report: &mut SweepReport,
) -> Result<()> {
    let Some(payment) = row.rail_ref.clone() else {
        return Ok(());
    };
    let rail = deps.backend.rail();
    let entity = &deps.scope.platform_entity;
    let reference = RailRef::new(deps.scope.rail.clone(), payment);
    let inspected = match rail.inspect(entity, &reference).await {
        Ok(inspected) => inspected,
        Err(RailError::Retryable { message }) => {
            warn!(checkout = row.id, message, "sweep: rail unavailable; later");
            report.deferred += 1;
            return Ok(());
        }
        Err(error) => {
            warn!(checkout = row.id, %error, "sweep: the rail refused the read-back");
            let mut conn = pool.acquire().await.map_err(upstream)?;
            store::mark_failure(&mut conn, &row.id, &format!("sweep: {error}")).await?;
            report.deferred += 1;
            return Ok(());
        }
    };
    report.inspected += 1;
    match inspected.status {
        InspectedStatus::AwaitingPayer | InspectedStatus::Failed { .. } => {
            if now - row.created_at < EXPIRE_AFTER {
                report.deferred += 1;
                return Ok(());
            }
            match rail.void(entity, &reference).await {
                Ok(VoidOutcome::Voided) => {
                    let mut conn = pool.acquire().await.map_err(upstream)?;
                    if store::transition(&mut conn, &row.id, &["pending"], "expired", now).await? {
                        info!(checkout = row.id, "sweep: expired an unpaid checkout");
                        report.expired += 1;
                    }
                }
                Ok(VoidOutcome::Refused { status }) => {
                    // It got paid between the inspect and the void: book it on the next pass.
                    info!(
                        checkout = row.id,
                        ?status,
                        "sweep: paid while expiring; deferring"
                    );
                    report.deferred += 1;
                }
                Err(error) => {
                    warn!(checkout = row.id, %error, "sweep: void failed; later");
                    report.deferred += 1;
                }
            }
        }
        InspectedStatus::Processing => report.deferred += 1,
        _ => match booking::book(pool, deps, &row.id, &inspected, now).await? {
            BookingOutcome::Booked { .. } => report.booked += 1,
            // Both end the checkout without an open payment: one closed with nothing taken, one
            // is unwinding what was. The sweep counts them together as "no longer open".
            BookingOutcome::Closed(_) | BookingOutcome::Refused { .. } => report.closed += 1,
            other => {
                info!(
                    checkout = row.id,
                    outcome = other.token(),
                    "sweep: read back"
                );
                report.deferred += 1;
            }
        },
    }
    Ok(())
}

fn upstream(error: impl core::fmt::Display) -> ever_now_core::EverNowError {
    ever_now_core::EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}

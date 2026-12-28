// SPDX-License-Identifier: Apache-2.0
//! The `checkout.void` job's body: a hold that will not become a purchase is given back.
//!
//! # Why this is a job and not a line in the booking
//!
//! Releasing money is a network call, and the booking runs inside one transaction on a locked
//! checkout row. So the booking RECORDS the intention — `state = refused`, plus a
//! [`crate::VOID_JOB`] — and this runs it, with no transaction open across the call. That is the
//! same three-phase shape the rail dispatcher has, for the same reason.
//!
//! # Release, not void
//!
//! A refused checkout's payment is normally HELD, and `CheckoutRail::void` refuses a held payment
//! by contract — it must never cancel money a caller may have booked against. The operation that
//! gives a hold back is `PaymentRail::release`. Getting that wrong is not a compile error and not
//! a test failure: it is a `Refused { status: Held }` answered as success, and an outbid buyer's
//! card left authorised until the rail expires it a week later.
//!
//! # Nothing is dropped, whatever the rail says
//!
//! The payment is READ BACK first and dispatched on what the rail actually says, never on what
//! the job payload assumed. A payment that turns out to be CAPTURED is handed to
//! [`crate::booking::book`], which adopts and refunds it — the same path a stray capture takes
//! anywhere else in this crate.

use std::sync::Arc;

use ever_now_core::{EverNowError, Result};
use ever_now_payments_api::{
    IdempotencyKey, InspectedStatus, PaymentRail, RailError, RailRef, ReleaseRequest, VoidOutcome,
};
use sqlx::PgPool;
use time::OffsetDateTime;
use tracing::{info, warn};

use crate::CheckoutDeps;
use crate::booking;
use crate::store;

/// What running the job did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoidReport {
    /// The hold is back with the payer (or was already).
    Released,
    /// The payment was never money: the prepared intent is cancelled.
    Voided,
    /// The payment held real money and went to the booking instead; the token it produced.
    Booked(String),
    /// There was nothing to release — no such checkout, or no payment on it.
    Nothing(String),
    /// The rail is still deciding. Ask again.
    Later(String),
}

/// Runs one `checkout.void` job.
///
/// # Errors
/// [`EverNowError::Upstream`] when storage or the rail is unavailable — the caller retries.
pub async fn run_void(
    pool: &PgPool,
    deps: &CheckoutDeps,
    rail: &Arc<dyn PaymentRail>,
    checkout_id: &str,
    payment: &str,
    now: OffsetDateTime,
) -> Result<VoidReport> {
    let row = {
        let mut conn = pool.acquire().await.map_err(upstream)?;
        store::by_id(&mut conn, checkout_id).await?
    };
    let Some(row) = row else {
        return Ok(VoidReport::Nothing("no-checkout".to_owned()));
    };

    // ── network: read back, with no transaction open ──────────────────────────
    let entity = &deps.scope.platform_entity;
    let reference = RailRef::new(deps.scope.rail.clone(), payment.to_owned());
    let inspected = deps
        .backend
        .rail()
        .inspect(entity, &reference)
        .await
        .map_err(|error| rail_error(&error))?;

    match inspected.status {
        InspectedStatus::Held => {
            rail.release(ReleaseRequest {
                entity: entity.clone(),
                hold: reference.clone(),
                amount: row.charged,
                idempotency_key: IdempotencyKey::scoped(
                    &deps.scope.rail,
                    &format!("checkout-void:{checkout_id}:{payment}"),
                ),
            })
            .await
            .map_err(|error| rail_error(&error))?;
            close(pool, checkout_id, now).await?;
            info!(checkout = checkout_id, payment, "hold released at the rail");
            Ok(VoidReport::Released)
        }
        InspectedStatus::Cancelled => {
            close(pool, checkout_id, now).await?;
            Ok(VoidReport::Released)
        }
        InspectedStatus::AwaitingPayer | InspectedStatus::Failed { .. } => {
            match deps
                .backend
                .rail()
                .void(entity, &reference)
                .await
                .map_err(|error| rail_error(&error))?
            {
                VoidOutcome::Voided => {
                    close(pool, checkout_id, now).await?;
                    Ok(VoidReport::Voided)
                }
                // It was paid between the read-back and the cancel. The next pass reads the new
                // status; nothing here guesses at money that moved a millisecond ago.
                VoidOutcome::Refused { status } => {
                    warn!(checkout = checkout_id, ?status, "void refused; later");
                    Ok(VoidReport::Later(format!("void-refused:{status:?}")))
                }
            }
        }
        // Real money on a checkout that is not booking: the booking's own state machine adopts
        // and refunds it. Releasing is not an option and dropping it is not either.
        InspectedStatus::Captured => {
            let outcome = booking::book(pool, deps, checkout_id, &inspected, now).await?;
            Ok(VoidReport::Booked(outcome.token()))
        }
        InspectedStatus::Processing => Ok(VoidReport::Later("processing".to_owned())),
    }
}

/// Closes a refused checkout once its money is back. Guarded on the two states a void may close,
/// so a hold released on a checkout the sweep already expired leaves that record alone.
async fn close(pool: &PgPool, checkout_id: &str, now: OffsetDateTime) -> Result<()> {
    let mut conn = pool.acquire().await.map_err(upstream)?;
    store::transition(
        &mut conn,
        checkout_id,
        &["refused", "voiding"],
        "voided",
        now,
    )
    .await?;
    Ok(())
}

fn rail_error(error: &RailError) -> EverNowError {
    EverNowError::Upstream {
        service: "rail".to_owned(),
        message: error.to_string(),
    }
}

fn upstream(error: impl core::fmt::Display) -> EverNowError {
    EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}

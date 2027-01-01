// SPDX-License-Identifier: Apache-2.0
//! The hosted fallback (D83): the rail's own page replaces the element payment under ONE
//! checkout — same row, same key, same disclosures, one booking whichever object paid.
//!
//! # The protocol, stated exactly
//!
//! The rail's hosted page cannot be pointed at an existing payment; it makes its own. So the
//! element payment is cancelled and the page's payment takes its place. The hazard is the gap:
//! a buyer's element payment can complete while the fallback is being set up, and cancelling a
//! hold the auction just booked strands the leader with dead money. Hence:
//!
//! 1. **tx A** locks the checkout, moves `pending → superseding`, commits. From here a delivery
//!    about the element payment is answered "later" and nothing books.
//! 2. **inspect**, then **void** — and `void` refuses a held, captured or processing payment
//!    (the rail contract's rule), so the money is never cancelled from under a booking.
//! 3. Refused → **tx B** reverts `superseding → pending` and answers `409 already-paid`; the
//!    redelivered fact books it. Voided → prepare the page, **tx B** records the page as the
//!    checkout's reference and moves back to `pending` on the hosted surface.
//!
//! A fallback that dies between A and B leaves `superseding`; the sweep reverts it.

use std::collections::BTreeMap;

use ever_now_core::{EverNowError, Result};
use ever_now_payments_api::{
    CaptureMode, IdempotencyKey, InspectedStatus, PrepareHosted, RailError, RailRef, ReturnTo,
    VoidOutcome,
};
use sqlx::{Acquire as _, PgPool};
use time::{Duration, OffsetDateTime};

use crate::CheckoutDeps;
use crate::store::{self, Kind, Lane};

/// How long a hosted page accepts payment.
pub const HOSTED_PAGE_LIFETIME: Duration = Duration::minutes(30);

/// Why the fallback could not start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionRefusal {
    /// No such checkout, or the token does not match — one answer, so the id space cannot be
    /// probed.
    NotFound,
    /// The checkout is not in a state the fallback can take over (`409`).
    Conflict(String),
    /// The element payment is already held, captured or being decided: nothing to fall back
    /// from. The sheet's poll will show the booking.
    AlreadyPaid,
    /// The rail is unreachable; retrying is safe.
    RailUnavailable(String),
}

/// The page the buyer is sent to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostedStart {
    /// The page, as the rail knows it.
    pub session: RailRef,
    /// Where to send the buyer.
    pub url: String,
    /// When the page stops accepting payment.
    pub expires_at: OffsetDateTime,
}

/// Starts the hosted fallback for a checkout.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
#[expect(
    clippy::too_many_lines,
    reason = "the fallback is a four-step protocol whose whole safety argument is the ORDER of \
              its steps; splitting it would hide the window the superseding state closes"
)]
pub async fn start_hosted(
    pool: &PgPool,
    deps: &CheckoutDeps,
    checkout_id: &str,
    token: &str,
    now: OffsetDateTime,
) -> Result<std::result::Result<HostedStart, SessionRefusal>> {
    // ── tx A: take the row out of `pending` ──────────────────────────────────
    let mut conn = pool.acquire().await.map_err(upstream)?;
    let mut tx = conn.begin().await.map_err(upstream)?;
    let Some(checkout) = store::lock(&mut tx, checkout_id).await? else {
        return Ok(Err(SessionRefusal::NotFound));
    };
    if !constant_time_eq(checkout.public_token.as_bytes(), token.as_bytes()) {
        return Ok(Err(SessionRefusal::NotFound));
    }
    if checkout.state != "pending" || checkout.surface != "element" {
        return Ok(Err(SessionRefusal::Conflict(format!(
            "checkout is `{}` on the `{}` surface",
            checkout.state, checkout.surface
        ))));
    }
    let Some(payment) = checkout.rail_ref.clone() else {
        return Ok(Err(SessionRefusal::Conflict(
            "checkout has no payment to replace".to_owned(),
        )));
    };
    let moved = store::transition(&mut tx, checkout_id, &["pending"], "superseding", now).await?;
    tx.commit().await.map_err(upstream)?;
    drop(conn);
    if !moved {
        return Ok(Err(SessionRefusal::Conflict(
            "checkout moved while the fallback was starting".to_owned(),
        )));
    }

    // ── network: inspect, void ───────────────────────────────────────────────
    let rail = deps.backend.rail();
    let entity = &deps.scope.platform_entity;
    let reference = RailRef::new(deps.scope.rail.clone(), payment.clone());
    let voided = match rail.inspect(entity, &reference).await {
        Ok(inspected) => match inspected.status {
            InspectedStatus::Held | InspectedStatus::Captured | InspectedStatus::Processing => {
                Ok(VoidOutcome::Refused {
                    status: inspected.status,
                })
            }
            _ => rail.void(entity, &reference).await,
        },
        Err(error) => Err(error),
    };
    let voided = match voided {
        Ok(outcome) => outcome,
        Err(RailError::Retryable { message }) => {
            revert(pool, checkout_id, now).await?;
            return Ok(Err(SessionRefusal::RailUnavailable(message)));
        }
        Err(error) => {
            revert(pool, checkout_id, now).await?;
            return Ok(Err(SessionRefusal::Conflict(error.to_string())));
        }
    };
    if let VoidOutcome::Refused { status } = voided {
        // Money is real. Step back; the redelivered fact (or the sweep) books it.
        revert(pool, checkout_id, now).await?;
        tracing::info!(
            checkout = checkout_id,
            ?status,
            "fallback stepped back: already paid"
        );
        return Ok(Err(SessionRefusal::AlreadyPaid));
    }

    // ── network: the page ────────────────────────────────────────────────────
    let return_to = ReturnTo {
        success: format!(
            "{}/pay/return?checkout={checkout_id}&token={token}&session={{CHECKOUT_SESSION_ID}}",
            deps.web_url
        ),
        cancel: format!(
            "{}/pay/return?checkout={checkout_id}&token={token}&cancelled=1",
            deps.web_url
        ),
    };
    let mut metadata = BTreeMap::new();
    metadata.insert("checkout_id".to_owned(), checkout_id.to_owned());
    metadata.insert("kind".to_owned(), checkout.kind.as_str().to_owned());
    metadata.insert(
        "idempotency_key".to_owned(),
        checkout.idempotency_key.clone(),
    );
    metadata.insert("entity".to_owned(), entity.to_string());
    let label = match checkout.kind {
        Kind::Bid => format!(
            "Bid on {}'s time",
            checkout.seller.as_deref().unwrap_or("a seller")
        ),
        Kind::Claim => format!(
            "Rank claim on {}",
            checkout.tag.as_deref().unwrap_or("a board")
        ),
        Kind::Activation => "Account activation".to_owned(),
        Kind::Purchase => format!(
            "Time from {}",
            checkout.seller.as_deref().unwrap_or("a seller")
        ),
        Kind::Trial => format!(
            "Verification fee for a trial with {}",
            checkout.seller.as_deref().unwrap_or("a seller")
        ),
    };
    let payer = checkout
        .rail_payer
        .clone()
        .map(|id| RailRef::new(deps.scope.rail.clone(), id));
    let hosted = rail
        .prepare_hosted(PrepareHosted {
            entity: entity.clone(),
            amount: checkout.charged,
            capture: match checkout.lane {
                Lane::Hold => CaptureMode::Deferred,
                Lane::Capture => CaptureMode::Immediate,
            },
            label,
            payer,
            payer_contact: checkout.buyer_email.clone(),
            return_to,
            expires_at: now + HOSTED_PAGE_LIFETIME,
            metadata,
            idempotency_key: IdempotencyKey::scoped(&deps.scope.rail, &format!("cs:{checkout_id}")),
        })
        .await;
    let hosted = match hosted {
        Ok(hosted) => hosted,
        Err(RailError::Retryable { message }) => {
            revert(pool, checkout_id, now).await?;
            return Ok(Err(SessionRefusal::RailUnavailable(message)));
        }
        Err(error) => {
            revert(pool, checkout_id, now).await?;
            return Ok(Err(SessionRefusal::Conflict(error.to_string())));
        }
    };

    // ── tx B: the page is the checkout's reference now ───────────────────────
    let mut conn = pool.acquire().await.map_err(upstream)?;
    let mut tx = conn.begin().await.map_err(upstream)?;
    let recorded = store::mark_hosted(&mut tx, checkout_id, &hosted.reference.id, now).await?;
    if !recorded {
        tx.rollback().await.map_err(upstream)?;
        return Ok(Err(SessionRefusal::Conflict(
            "checkout moved while the hosted page was being prepared".to_owned(),
        )));
    }
    deps.backend
        .record_hosted(&mut tx, &hosted.reference, checkout_id)
        .await?;
    tx.commit().await.map_err(upstream)?;
    Ok(Ok(HostedStart {
        session: hosted.reference,
        url: hosted.url,
        expires_at: hosted.expires_at,
    }))
}

/// `superseding → pending`: the fallback stepped back.
async fn revert(pool: &PgPool, checkout_id: &str, now: OffsetDateTime) -> Result<()> {
    let mut conn = pool.acquire().await.map_err(upstream)?;
    store::transition(&mut conn, checkout_id, &["superseding"], "pending", now).await?;
    Ok(())
}

/// Constant-time equality for the read token — a timing oracle over a token that guards other
/// people's purchases is not acceptable even at a browser's granularity.
#[must_use]
pub fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.iter()
        .zip(right)
        .fold(0_u8, |acc, (a, b)| acc | (a ^ b))
        == 0
}

fn upstream(error: impl core::fmt::Display) -> EverNowError {
    EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::constant_time_eq;

    #[test]
    fn token_equality_is_exact() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"ab"));
        assert!(!constant_time_eq(b"", b"a"));
    }
}

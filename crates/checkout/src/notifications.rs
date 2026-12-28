// SPDX-License-Identifier: Apache-2.0
//! The notification handler — the authority (D83 §3): a verified delivery from the rail, and
//! nothing a browser says, is what mints an account and books a purchase.
//!
//! # Three phases, for the same reason the dispatcher has three
//!
//! A delivery has a network call in the middle (the read-back at the rail), so no transaction
//! spans it:
//!
//! 1. **Verify** (pure) → `400` on failure, nothing written.
//! 2. **tx1 — record the delivery** and claim it: a processed delivery answers `200 replay`; one
//!    another handler holds answers `409` so the rail retries later.
//! 3. **Network — inspect.** The delivery is a hint to go and look; the rail's answer is acted
//!    on, which is also what makes out-of-order delivery harmless.
//! 4. **tx2 — act** ([`crate::booking::book`]) on the locked checkout row, then mark the
//!    delivery processed. A failure releases the claim and answers `500` so the rail redelivers.

use ever_now_core::{PlatformEntity, Result};
use ever_now_payments_api::{NotificationAudience, NotificationError, NotificationKind, RailEvent};
use sha2::{Digest as _, Sha256};
use sqlx::{Acquire as _, PgPool};
use time::OffsetDateTime;
use tracing::{info, warn};

use crate::CheckoutDeps;
use crate::backend::DeliveryClaim;
use crate::booking::{self, BookingOutcome};
use crate::outcomes;
use crate::store;

/// One delivery, as received.
#[derive(Debug, Clone, Copy)]
pub struct Delivery<'a> {
    /// The entity whose endpoint received it (D66).
    pub entity: &'a PlatformEntity,
    /// Which stream.
    pub audience: NotificationAudience,
    /// The request headers.
    pub headers: &'a [(String, String)],
    /// The raw body.
    pub body: &'a [u8],
}

/// What to answer the rail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// The HTTP status.
    pub status: u16,
    /// The body.
    pub body: serde_json::Value,
}

impl Answer {
    fn ok(outcome: &str) -> Self {
        Self {
            status: 200,
            body: serde_json::json!({ "outcome": outcome }),
        }
    }

    fn later(why: &str) -> Self {
        Self {
            status: 409,
            body: serde_json::json!({ "retry": true, "why": why }),
        }
    }
}

/// Receives one delivery end to end.
#[expect(
    clippy::too_many_lines,
    reason = "the three phases of a delivery — claim, read back at the rail, act — must be read \
              in one place: what is NOT inside a transaction is the property this function has"
)]
pub async fn receive(
    pool: &PgPool,
    deps: &CheckoutDeps,
    delivery: Delivery<'_>,
    now: OffsetDateTime,
) -> Answer {
    // ── Phase 1: verify, nothing written ─────────────────────────────────────
    let notification = match deps.backend.rail().verify_notification(
        delivery.entity,
        delivery.audience,
        delivery.headers,
        delivery.body,
        now,
    ) {
        Ok(notification) => notification,
        Err(NotificationError::NotConfigured { entity, audience }) => {
            warn!(
                entity,
                ?audience,
                "notification endpoint has no secret configured"
            );
            return Answer {
                status: 503,
                body: serde_json::json!({ "error": "endpoint not configured" }),
            };
        }
        Err(error) => {
            warn!(%error, "notification refused");
            return Answer {
                status: 400,
                body: serde_json::json!({ "error": error.to_string() }),
            };
        }
    };
    let digest = format!("{:x}", Sha256::digest(delivery.body));

    // ── Phase 2: record and claim ─────────────────────────────────────────────
    let claim = async {
        let mut conn = pool.acquire().await.map_err(upstream)?;
        let mut tx = conn.begin().await.map_err(upstream)?;
        let claim = deps
            .backend
            .claim_delivery(
                &mut tx,
                delivery.entity,
                delivery.audience,
                &notification,
                &digest,
                now,
            )
            .await?;
        tx.commit().await.map_err(upstream)?;
        Ok::<_, ever_now_core::EverNowError>(claim)
    }
    .await;
    match claim {
        Ok(DeliveryClaim::Proceed) => {}
        Ok(DeliveryClaim::Replayed { outcome }) => {
            return Answer {
                status: 200,
                body: serde_json::json!({ "replay": true, "outcome": outcome }),
            };
        }
        Ok(DeliveryClaim::InFlight) => return Answer::later("in-flight"),
        Err(error) => {
            warn!(%error, "could not record a delivery");
            return Answer {
                status: 500,
                body: serde_json::json!({ "error": "could not record the delivery" }),
            };
        }
    }

    // ── Phase 3 + 4: inspect, act, finish ─────────────────────────────────────
    let acted = act(pool, deps, delivery.entity, &notification, now).await;
    let mut conn = match pool.acquire().await {
        Ok(conn) => conn,
        Err(error) => {
            warn!(%error, "no connection to finish a delivery");
            return Answer {
                status: 500,
                body: serde_json::json!({ "error": "storage" }),
            };
        }
    };
    match acted {
        Ok(Acted::Done(outcome)) => {
            match deps
                .backend
                .finish_delivery(&mut conn, &notification.event_id, &outcome, now)
                .await
            {
                Ok(()) => {
                    info!(event = notification.event_id, outcome, "delivery processed");
                    Answer::ok(&outcome)
                }
                Err(error) => {
                    warn!(%error, "could not mark a delivery processed");
                    Answer {
                        status: 500,
                        body: serde_json::json!({ "error": "storage" }),
                    }
                }
            }
        }
        Ok(Acted::Later(why)) => {
            let _ = deps
                .backend
                .release_delivery(&mut conn, &notification.event_id, &format!("later:{why}"))
                .await;
            Answer::later(&why)
        }
        Err(error) => {
            warn!(event = notification.event_id, %error, "delivery failed; the rail will retry");
            let _ = deps
                .backend
                .release_delivery(&mut conn, &notification.event_id, &error.to_string())
                .await;
            Answer {
                status: 500,
                body: serde_json::json!({ "error": "the delivery could not be processed" }),
            }
        }
    }
}

/// What acting on a delivery produced.
enum Acted {
    Done(String),
    Later(String),
}

async fn act(
    pool: &PgPool,
    deps: &CheckoutDeps,
    entity: &PlatformEntity,
    notification: &ever_now_payments_api::Notification,
    now: OffsetDateTime,
) -> Result<Acted> {
    match &notification.kind {
        NotificationKind::HoldPlaced
        | NotificationKind::CaptureSucceeded
        | NotificationKind::PaymentFailed
        | NotificationKind::Cancelled
        | NotificationKind::HostedCompleted => {
            payment_event(pool, deps, entity, notification, now).await
        }
        NotificationKind::Refund(kind)
        | NotificationKind::Dispute(kind)
        | NotificationKind::Payout(kind) => {
            let Some(reference) = notification.reference.clone() else {
                return Ok(Acted::Done("ignored:no-reference".to_owned()));
            };
            let mut conn = pool.acquire().await.map_err(upstream)?;
            let inserted = outcomes::record_fact(
                &mut conn,
                &deps.scope.rail,
                &format!("{}:{}", deps.scope.rail, notification.event_id),
                &RailEvent {
                    reference,
                    kind: kind.clone(),
                    occurred_at: notification.occurred_at,
                    raw: notification.raw.clone(),
                },
            )
            .await?;
            Ok(Acted::Done(if inserted {
                "inbox".to_owned()
            } else {
                "inbox:duplicate".to_owned()
            }))
        }
        NotificationKind::Capture(kind) => {
            capture_fact(pool, deps, entity, notification, kind).await
        }
        NotificationKind::PayeeUpdated => {
            let Some(position) = notification.reference.clone() else {
                return Ok(Acted::Done("ignored:no-reference".to_owned()));
            };
            let mut conn = pool.acquire().await.map_err(upstream)?;
            if deps
                .backend
                .account_for_position(&mut conn, entity, &position)
                .await?
                .is_none()
            {
                return Ok(Acted::Done("ignored:unknown-payee".to_owned()));
            }
            drop(conn);
            // The read-back, with no transaction open.
            let standing = deps
                .backend
                .rail()
                .payee_standing(entity, &position)
                .await
                .map_err(|error| ever_now_core::EverNowError::Upstream {
                    service: "rail".to_owned(),
                    message: error.to_string(),
                })?;
            let mut conn = pool.acquire().await.map_err(upstream)?;
            deps.backend
                .update_payee(&mut conn, entity, &standing, now)
                .await?;
            Ok(Acted::Done("payee-updated".to_owned()))
        }
        NotificationKind::Unhandled(kind) => Ok(Acted::Done(format!("ignored:unhandled:{kind}"))),
        _ => Ok(Acted::Done("ignored:unhandled".to_owned())),
    }
}

/// A fact about a payment: find its checkout, read the payment back, book.
/// A capture the rail had accepted, resolved after the fact ([`NotificationKind::Capture`]).
///
/// A hint to go and look, like every delivery: the payment is READ BACK at the rail before
/// anything is recorded, and a decline is written to the durable inbox only when the rail says the
/// payment failed AND took nothing (`capture_reference` is unset). The worker then voids the block
/// and reverses the capture's optimistic entries (`ever_now_worker::rail`). A payment the rail
/// reports failed after taking part of the money is not a decline — the buyer was charged — and is
/// answered for a person to reconcile, never reversed here.
async fn capture_fact(
    pool: &PgPool,
    deps: &CheckoutDeps,
    entity: &PlatformEntity,
    notification: &ever_now_payments_api::Notification,
    kind: &ever_now_payments_api::RailEventKind,
) -> Result<Acted> {
    let Some(reference) = notification.reference.clone() else {
        return Ok(Acted::Done("ignored:no-reference".to_owned()));
    };
    if !matches!(
        kind,
        ever_now_payments_api::RailEventKind::CaptureFailed { .. }
    ) {
        return Ok(Acted::Done("ignored:capture-fact".to_owned()));
    }
    let inspected = deps
        .backend
        .rail()
        .inspect(entity, &reference)
        .await
        .map_err(|error| ever_now_core::EverNowError::Upstream {
            service: "rail".to_owned(),
            message: error.to_string(),
        })?;
    match (&inspected.status, &inspected.capture_reference) {
        (ever_now_payments_api::InspectedStatus::Failed { .. }, None) => {}
        (ever_now_payments_api::InspectedStatus::Failed { reason }, Some(_)) => {
            warn!(
                reference = reference.id,
                reason, "a payment failed after taking part of the money; left for reconciliation"
            );
            return Ok(Acted::Done("capture:partially-paid".to_owned()));
        }
        // The flow is closed and its final capture has not landed: not known yet, so asked again.
        (ever_now_payments_api::InspectedStatus::Processing, _) => {
            return Ok(Acted::Later("capture-pending".to_owned()));
        }
        _ => return Ok(Acted::Done("capture:not-failed-at-the-rail".to_owned())),
    }
    let mut conn = pool.acquire().await.map_err(upstream)?;
    let inserted = outcomes::record_fact(
        &mut conn,
        &deps.scope.rail,
        &format!("{}:{}", deps.scope.rail, notification.event_id),
        &RailEvent {
            reference: reference.clone(),
            kind: kind.clone(),
            occurred_at: notification.occurred_at,
            raw: notification.raw.clone(),
        },
    )
    .await?;
    drop(conn);
    // The refused payment holds nothing: it is cancelled at the rail too, so it does not linger
    // open. After the fact is recorded; when the cancel fails the delivery fails with it, so the
    // rail delivers it again — the fact is recorded once (`record_fact` dedupes on the event id)
    // and the cancel is tried again until it holds.
    if let Err(error) = deps.backend.rail().void(entity, &reference).await {
        warn!(reference = reference.id, %error, "could not cancel a declined payment at the rail");
        return Err(ever_now_core::EverNowError::Upstream {
            service: "rail".to_owned(),
            message: format!("cancelling the declined payment: {error}"),
        });
    }
    Ok(Acted::Done(if inserted {
        "inbox".to_owned()
    } else {
        "inbox:duplicate".to_owned()
    }))
}

async fn payment_event(
    pool: &PgPool,
    deps: &CheckoutDeps,
    entity: &PlatformEntity,
    notification: &ever_now_payments_api::Notification,
    now: OffsetDateTime,
) -> Result<Acted> {
    let mut conn = pool.acquire().await.map_err(upstream)?;
    let rail = deps.scope.rail.as_str();
    // By our own id in the payment's metadata first (a hosted page's payment carries it too),
    // then by the rail reference, then by the hosted page the payment came from.
    let mut checkout = match notification.metadata.get("checkout_id") {
        Some(id) => store::by_id(&mut conn, id).await?,
        None => None,
    };
    if checkout.is_none()
        && let Some(reference) = &notification.reference
    {
        checkout = store::by_rail_ref(&mut conn, rail, &reference.id).await?;
    }
    if checkout.is_none()
        && let Some(hosted) = &notification.hosted
    {
        if let Some(id) = deps.backend.hosted_checkout(&mut conn, hosted).await? {
            checkout = store::by_id(&mut conn, &id).await?;
        } else {
            checkout = store::by_rail_ref(&mut conn, rail, &hosted.id).await?;
        }
    }
    if checkout.is_none()
        && notification.kind == NotificationKind::HostedCompleted
        && notification.hosted.is_none()
        && let Some(payer) = &notification.reference
    {
        // Ever Pay's "the payer saved a method" names the payer, not the page: no checkout
        // carries a payer as its reference, so the lookups above match nothing. The payer's own
        // open checkouts are read back at the rail now instead of at the next sweep.
        let ids = deps.backend.payer_checkouts(&mut conn, payer).await?;
        drop(conn);
        return payer_saved_method(pool, deps, &ids, now).await;
    }
    let Some(checkout) = checkout else {
        // Somebody else's test traffic, or an object this deployment never prepared: answered,
        // never retried — a 5xx here would make the rail redeliver for three days.
        return Ok(Acted::Done("ignored:no-checkout".to_owned()));
    };
    let Some(reference) = notification.reference.clone() else {
        return Ok(Acted::Done(
            if notification.kind == NotificationKind::HostedCompleted {
                "ignored:unpaid-session".to_owned()
            } else {
                "ignored:no-reference".to_owned()
            },
        ));
    };
    if notification.kind == NotificationKind::HostedCompleted
        && let Some(hosted) = &notification.hosted
    {
        // The page produced a payment: from here on the payment is the checkout's reference, so
        // a later fact about it resolves to this row whether or not it carries our metadata.
        let mut tx = conn.begin().await.map_err(upstream)?;
        deps.backend
            .hosted_completed(&mut tx, hosted, &reference, now)
            .await?;
        if checkout.rail_ref.as_deref() == Some(hosted.id.as_str()) {
            store::set_rail_ref(&mut tx, &checkout.id, &reference.id).await?;
        }
        tx.commit().await.map_err(upstream)?;
    }
    drop(conn);

    // The read-back, with no transaction open.
    let inspected = deps
        .backend
        .rail()
        .inspect(entity, &reference)
        .await
        .map_err(|error| ever_now_core::EverNowError::Upstream {
            service: "rail".to_owned(),
            message: error.to_string(),
        })?;
    match booking::book(pool, deps, &checkout.id, &inspected, now).await? {
        BookingOutcome::Deferred(why) if why == "superseding" => Ok(Acted::Later(why)),
        outcome => Ok(Acted::Done(outcome.token())),
    }
}

/// Reads back each still-open checkout of a payer who just saved a method, as the sweep would.
///
/// Always answered `Done`: what the read-back could not settle yet (the page not complete at the
/// rail, the rail unavailable) the sweep reads again, so a redelivery would add nothing but load.
async fn payer_saved_method(
    pool: &PgPool,
    deps: &CheckoutDeps,
    ids: &[String],
    now: OffsetDateTime,
) -> Result<Acted> {
    let mut outcomes = Vec::new();
    for id in ids {
        // Each checkout in its own error boundary, as in the sweep: one whose read-back throws
        // every time must not fail the delivery (the rail would redeliver it for days) nor stop
        // the payer's other checkouts from being read. It is counted, and the sweep reads it again.
        let report = match read_back_if_open(pool, deps, id, now).await {
            Ok(Some(report)) => report,
            Ok(None) => continue,
            Err(error) => {
                warn!(
                    checkout = id,
                    %error,
                    "a saved method's read-back failed; the sweep reads it again"
                );
                crate::sweep::SweepReport {
                    failed: 1,
                    ..crate::sweep::SweepReport::default()
                }
            }
        };
        outcomes.push(format!("{id}:{}", read_back_token(&report)));
    }
    Ok(Acted::Done(if outcomes.is_empty() {
        "ignored:no-checkout".to_owned()
    } else {
        format!("read-back:{}", outcomes.join(","))
    }))
}

/// One checkout read back, when it is still open (`None` when it is not, or is gone).
async fn read_back_if_open(
    pool: &PgPool,
    deps: &CheckoutDeps,
    id: &str,
    now: OffsetDateTime,
) -> Result<Option<crate::sweep::SweepReport>> {
    let row = {
        let mut conn = pool.acquire().await.map_err(upstream)?;
        store::by_id(&mut conn, id).await?
    };
    match row.filter(|row| row.state == "pending") {
        Some(row) => Ok(Some(crate::sweep::read_back(pool, deps, &row, now).await?)),
        None => Ok(None),
    }
}

/// One word for what a single read-back did.
const fn read_back_token(report: &crate::sweep::SweepReport) -> &'static str {
    if report.booked > 0 {
        "booked"
    } else if report.closed > 0 {
        "closed"
    } else if report.expired > 0 {
        "expired"
    } else if report.failed > 0 {
        "failed"
    } else {
        "deferred"
    }
}

fn upstream(error: impl core::fmt::Display) -> ever_now_core::EverNowError {
    ever_now_core::EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}

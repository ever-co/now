// SPDX-License-Identifier: Apache-2.0
//! A paid trial is a sold slot (spec 040 FR-014, ruling D124).
//!
//! The application, the seller's decision and the one-trial-per-company rule belong to the trials
//! plugin. What is here is the sale: where the trial starts, the money it books, and the seller's
//! cancellation before it starts. The composition root locks the application, calls in, and applies
//! the effects in the same transaction.
//!
//! # How its money differs from every other sale's
//!
//! The fee is the seller's whole: one capture, one [`MoneyCommand::SettlePassThrough`], no buyer fee
//! and no seller fee. It is settled when it is paid, on an escrow listing too, because there is
//! nothing for the buyer to release: the fee pays for the seller's check of who they are, and it is
//! not returned (D124). It moves to the seller counting from the start, not from a refusal window's
//! close, for the same reason.
//!
//! # Where it starts
//!
//! In the operator window the approval held, or after the seller's queue, worked out again now. An
//! open auction round keeps the start its bidders were shown: the trial goes after the last instant
//! the round's own slot could end, and [`store::keep_round_queue`] leaves the round its queue.

use ever_now_core::{
    EverNowError, JobSpec, Money, MoneyCommand, PendingEvent, ReplayConflict, RequestFingerprint,
    Result, check_replay, key_label,
};
use ever_now_plugin_api::Effects;
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};

use crate::engine::{self, DisplacedMoney, PendingRelease, SlotCommitment, SoldFacts};
use crate::operator::{self, Holder};
use crate::service::{self, GateAction, KeyTaken, Placed};
use crate::store;

/// What the fee is for, as the host's list of fee-free settlements names it
/// (`ever_now_core::PASS_THROUGH_PURPOSES`).
pub const PURPOSE: &str = "trial-fee";

/// A trial's fee is not returned (D124), and this is the sentence both of the buyer's gates answer
/// with.
pub const NOT_REFUNDABLE: &str = "this is a trial: its verification fee is not refundable, so it \
                                  cannot be cancelled or refused by the buyer. Ask the seller to \
                                  cancel it if the time cannot be given";

/// Where an approved trial starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrialStart {
    /// After what the listing has sold, worked out now.
    Queue,
    /// The start the approval held a window for.
    Held(OffsetDateTime),
}

/// A paid trial, as the composition root read it off the locked application.
#[derive(Debug, Clone, PartialEq)]
pub struct TrialSale {
    /// The application.
    pub application_id: String,
    /// The applicant.
    pub buyer: String,
    /// How long the trial lasts.
    pub length: Duration,
    /// The fee the approval froze: the whole charge.
    pub fee: Money,
    /// Where it starts.
    pub start: TrialStart,
    /// The payment's idempotency key.
    pub idempotency_key: String,
    /// The payment the applicant's own checkout placed, adopted rather than charged again.
    pub rail_ref: Option<String>,
    /// What the rail says of the card (FR-018), for the sale's event.
    pub risk: Value,
}

/// The version of the field set a trial's fingerprint covers.
const FINGERPRINT_VERSION: u16 = 1;

fn fingerprint(seller: &str, sale: &TrialSale) -> String {
    RequestFingerprint::new("auction.trial", FINGERPRINT_VERSION)
        .field(seller)
        .field(&sale.buyer)
        .field(&sale.application_id)
        .finish()
}

/// The refusal for a key already spent on something else. The key is named by a hash, never echoed.
fn conflicting_key(idempotency_key: &str, conflict: &ReplayConflict) -> EverNowError {
    EverNowError::invalid(format!(
        "idempotency key `{}` was already spent on a different sale: {conflict}. No slot was sold \
         and no money moved for this request",
        key_label(idempotency_key)
    ))
}

/// The capture a trial's payment is booked as. Its own namespace, beside a bid's and a purchase's.
fn capture_key(idempotency_key: &str) -> String {
    format!("trial:{idempotency_key}:capture")
}

/// The key the fee-free settlement of `capture_ref` is booked under. Derived from the capture, so the
/// cancellation that undoes it can name it from the slot alone.
fn settle_key(capture_ref: &str) -> String {
    format!("{capture_ref}:settle")
}

/// Sells an approved and paid trial: the slot, the window or the queue it takes, and the effects that
/// book its money and announce it.
///
/// A replay of the same key answers with what the first one did and moves nothing. A second payment of
/// one application under another key is refused by the slot's unique index, if the caller's lock on the
/// application somehow let it through.
///
/// The seller's pause does not stop it: a pause takes the listing off sale, and this one the seller
/// has already approved by name.
///
/// # Errors
/// [`EverNowError::NotFound`] if the seller lists nothing; [`EverNowError::Invalid`] for a key spent on
/// a different request; [`EverNowError::Upstream`] on storage failure. No free start is a `rejected`
/// response with no effects, as every sale's refusal is.
pub async fn place_trial(
    conn: &mut PgConnection,
    seller: &str,
    sale: &TrialSale,
    now: OffsetDateTime,
    concurrency: i32,
) -> Result<Placed> {
    let Some(listing) = store::lock_listing(conn, seller).await? else {
        return Err(EverNowError::not_found(format!(
            "seller `{seller}` lists no time"
        )));
    };
    let fingerprint = fingerprint(seller, sale);
    if let Some(spent) = store::claim_bid_key(conn, &sale.idempotency_key).await? {
        check_replay(&spent.request_fingerprint, &fingerprint)
            .map_err(|conflict| conflicting_key(&sale.idempotency_key, &conflict))?;
        return Ok(Placed {
            effects: Effects::none(),
            response: spent.response,
        });
    }
    let found = match find_start(conn, &listing, sale, now, concurrency).await? {
        Ok(found) => found,
        Err(reason) => {
            return Ok(Placed {
                effects: Effects::none(),
                response: json!({ "outcome": "rejected", "reason": reason }),
            });
        }
    };
    let slot = SlotCommitment {
        start: found.start,
        end: found.start + sale.length,
    };
    let capture_ref = capture_key(&sale.idempotency_key);
    let slot_id = store::new_slot_id();
    let response = answer(sale, &slot_id, slot);
    // The key is taken before anything is written, as on every sale.
    if let KeyTaken::Replay(stored) = service::take_key_as(
        conn,
        seller,
        &sale.idempotency_key,
        &fingerprint,
        &response,
        conflicting_key,
    )
    .await?
    {
        return Ok(Placed {
            effects: Effects::none(),
            response: stored,
        });
    }
    let row = store::Sale {
        id: &slot_id,
        seller,
        round_id: None,
        buyer: &sale.buyer,
        amount: sale.fee,
        slot,
        pending_floor: None,
        money: store::SaleMoney {
            charged: sale.fee,
            capture_ref: capture_ref.clone(),
            release_at: None,
        },
        trial: Some(&sale.application_id),
        pool: false,
    };
    if let Some(window) = found.window {
        store::record_windowed_trial(conn, &row).await?;
        let own = Holder::Trial(&sale.application_id);
        operator::book(conn, seller, window, &slot_id, Some(own), now).await?;
    } else {
        if let Some(round) = &found.round {
            store::keep_round_queue(conn, round).await?;
        }
        store::record_purchase(conn, &row, found.lane).await?;
    }
    Ok(Placed {
        effects: sold(
            seller,
            sale,
            &capture_ref,
            slot,
            &slot_id,
            found.window.is_some(),
        ),
        response,
    })
}

/// What the payment answers, in the fields every sale's answer has: the fee, no platform fee on it, and
/// the block it bought.
fn answer(sale: &TrialSale, slot_id: &str, slot: SlotCommitment) -> Value {
    json!({
        "outcome": "won",
        "sale_type": "trial",
        "slot_id": slot_id,
        "trial_application_id": sale.application_id,
        "amount_minor": sale.fee.minor(),
        "buyer_fee_minor": 0,
        "charged_minor": sale.fee.minor(),
        "total_minor": sale.fee.minor(),
        "currency": sale.fee.currency().code(),
        "escrow": false,
        "release_at": null,
        "starts_at": engine::wire(slot.start),
        "slot": slot,
        "settlement": "block",
    })
}

/// Where a trial starts, and what taking that start has to write.
struct Found {
    start: OffsetDateTime,
    /// The operator window it is in.
    window: Option<OffsetDateTime>,
    /// The lane whose queue it joins, without a window.
    lane: i16,
    /// The open round whose start must not move.
    round: Option<engine::OpenAuction>,
}

async fn find_start(
    conn: &mut PgConnection,
    listing: &store::ListingRow,
    sale: &TrialSale,
    now: OffsetDateTime,
    concurrency: i32,
) -> Result<core::result::Result<Found, &'static str>> {
    let own = Holder::Trial(&sale.application_id);
    if let TrialStart::Held(held) = sale.start {
        // The start the applicant was told, or the first instant left in its window when it was paid
        // for after that. With the window over, whatever the seller has free next.
        let earliest = core::cmp::max(held, now);
        let windows = operator::windows(conn, &listing.seller, now, true, Some(own)).await?;
        let found =
            service::preferred_start(conn, &listing.seller, &windows, earliest, Some(own)).await?;
        return Ok(found
            .map(|(window, start)| Found {
                start,
                window: Some(window),
                lane: 0,
                round: None,
            })
            .ok_or(operator::NO_START));
    }
    let mut after = listing.clone();
    let mut lanes = concurrency;
    let mut open = None;
    if !listing.is_fixed_price() {
        // An auction sells one slot after another, so there is one queue to join.
        lanes = 1;
        open = store::open_round(conn, listing).await?;
        if let Some(round) = &open {
            let latest = engine::slot_commitment(
                round.hard_cap,
                round.queue_until,
                round.lead_offset,
                round.block,
            );
            after.queue_until = core::cmp::max(after.queue_until, latest.end);
        }
    }
    let start = service::purchase_start(conn, &after, now, lanes, Some(own), true).await?;
    Ok(start.map(|start| Found {
        start: start.start,
        window: start.window,
        lane: start.lane,
        round: open,
    }))
}

/// The effects of a sold trial: the payment, the whole of it to the seller, the sale's announcement
/// and the three instants that follow it.
fn sold(
    seller: &str,
    sale: &TrialSale,
    capture_ref: &str,
    slot: SlotCommitment,
    slot_id: &str,
    windowed: bool,
) -> Effects {
    let mut won = engine::slot_won_data(&SoldFacts {
        sale: capture_ref,
        auction: None,
        seller,
        buyer: &sale.buyer,
        amount: sale.fee,
        charged: sale.fee,
        escrow: false,
        slot,
        sale_type: "trial",
        starts_kind: if windowed { "operator_slot" } else { "queue" },
    });
    won["slot_id"] = json!(slot_id);
    won["trial_application_id"] = json!(sale.application_id);
    won["risk"] = sale.risk.clone();
    won["block_hours"] = engine::block_hours(sale.length);
    // Nothing is taken from either side, and that is known now: both are settled with the payment.
    won["price"]["seller_fee_minor"] = json!(0);
    won["price"]["net_minor"] = json!(sale.fee.minor());
    Effects::none()
        .money(MoneyCommand::Capture {
            hold_id: None,
            payer: sale.buyer.clone(),
            amount: sale.fee,
            idempotency_key: capture_ref.to_owned(),
            rail_ref: sale.rail_ref.clone(),
        })
        .money(MoneyCommand::SettlePassThrough {
            capture_id: capture_ref.to_owned(),
            payer: sale.buyer.clone(),
            payee: seller.to_owned(),
            amount: sale.fee,
            purpose: PURPOSE.to_owned(),
            idempotency_key: settle_key(capture_ref),
        })
        .event(PendingEvent::new(
            format!("seller/{seller}"),
            engine::SLOT_WON,
            won,
        ))
        .job(engine::started_job(capture_ref, slot.start))
        .job(engine::ended_job(capture_ref, slot.end))
        .job(JobSpec::at(
            engine::TRANSFER_JOB,
            json!({ "seller": seller, "capture_ref": capture_ref }),
            slot.start,
        ))
}

/// The seller calls a paid trial off before it starts (FR-016): the fee is taken back from the seller
/// exactly as it was credited and the applicant is refunded all of it. The hour, or the window, is the
/// seller's again.
///
/// Strictly before the start, by the database's clock read after the slot's lock, as a buyer's
/// cancellation is. `None` when the application has no standing sale.
///
/// # Errors
/// [`EverNowError::Invalid`] once the trial has started, or while its payment is unknown or after it
/// failed; [`EverNowError::Upstream`] on storage failure.
pub async fn cancel_trial(conn: &mut PgConnection, application_id: &str) -> Result<Option<Placed>> {
    let Some(slot_id) = store::slot_of_trial(conn, application_id).await? else {
        return Ok(None);
    };
    let Some(slot) = store::lock_slot(conn, &slot_id).await? else {
        return Ok(None);
    };
    service::refuse_unpaid(conn, &slot, GateAction::Cancel, true).await?;
    if slot.release_state != "none" {
        return Err(EverNowError::invalid(format!(
            "this trial is `{}` and cannot be cancelled",
            slot.release_state
        )));
    }
    let Some(start) = store::slot_start(conn, &slot_id).await? else {
        return Err(EverNowError::not_found(format!("slot `{slot_id}` start")));
    };
    let db_now = store::db_clock(conn).await?;
    if db_now >= start {
        return Err(EverNowError::invalid(format!(
            "this trial started at {start}, so it can no longer be cancelled"
        )));
    }
    store::set_release_state(
        conn,
        &slot_id,
        "refunded",
        Some("cancelled by the seller before the trial started"),
        db_now,
    )
    .await?;
    // The queue before the windows: the order every sale locks them in.
    store::give_back_queue_time(conn, &slot_id).await?;
    operator::release_booking(conn, &slot_id, db_now).await?;
    Ok(Some(Placed {
        effects: cancelled(&slot.pending, application_id),
        response: json!({ "outcome": "cancelled", "slot_id": slot_id }),
    }))
}

/// The effects of the seller's cancellation: the credit undone, the charge refunded, both told.
fn cancelled(pending: &PendingRelease, application_id: &str) -> Effects {
    let refund_key = engine::seller_cancellation_refund_key(pending);
    Effects::none()
        .money(MoneyCommand::ReversePassThrough {
            capture_id: pending.capture_ref.clone(),
            payer: pending.buyer.clone(),
            payee: pending.seller.clone(),
            amount: pending.charged,
            settle_key: settle_key(&pending.capture_ref),
        })
        .money(MoneyCommand::Refund {
            capture_id: pending.capture_ref.clone(),
            payer: pending.buyer.clone(),
            amount: pending.charged,
            idempotency_key: refund_key.clone(),
        })
        .event(PendingEvent::new(
            format!("seller/{}", pending.seller),
            engine::SLOT_CANCELLED,
            json!({
                "schema_version": engine::SALE_SCHEMA_VERSION,
                "slot": pending.slot_id,
                "slot_id": pending.slot_id,
                "seller": pending.seller,
                "buyer": pending.buyer,
                "charged_minor": pending.charged.minor(),
                "currency": pending.charged.currency().code(),
                "outcome": "cancelled",
                "why": "seller_cancelled",
                "slot_window": pending.window(),
                "trial_application_id": application_id,
                "movement_key":
                    DisplacedMoney::refund(&pending.capture_ref, &refund_key).movement_key(),
            }),
        ))
}

/// Names the application on the events of a trial's slot, so a consumer can tell a trial that started
/// or ended from time somebody bought. Every other slot's effects are returned as they are.
pub(crate) fn named(effects: Effects, slot: &store::SlotRow) -> Effects {
    let Some(application) = slot.trial.as_deref() else {
        return effects;
    };
    effects
        .as_slice()
        .iter()
        .cloned()
        .map(|effect| match effect {
            ever_now_plugin_api::Effect::Event(mut event) => {
                event.data["trial_application_id"] = json!(application);
                ever_now_plugin_api::Effect::Event(event)
            }
            other => other,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::PURPOSE;

    /// The applier settles without a fee for the purposes in its list and no other, so a name that
    /// drifted from it would make every trial's payment fail.
    #[test]
    fn a_trial_fee_is_a_purpose_the_host_settles_without_a_fee() {
        assert!(ever_now_core::PASS_THROUGH_PURPOSES.contains(&PURPOSE));
    }
}

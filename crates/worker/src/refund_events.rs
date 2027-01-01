// SPDX-License-Identifier: Apache-2.0
//! The refund's own lifecycle, published as facts (D13's outbox, 019 FR-005).
//!
//! # Why these events did not exist, and what was wrong without them
//!
//! A refund in this product is three separate facts spread over hours or days: it is **booked**
//! (`money.refund_committed` in the ledger), it is **sent** (the rail accepts the call and the
//! `ever_now_rail_call` row goes `succeeded`), and it is **resolved** — `RefundSettled` when the money
//! reached the buyer, `RefundFailed` when it could not.
//!
//! Every one of those is something the payer is entitled to be told, and none of them reached the
//! outbox. The auction's own events say what happened to the AUCTION; the rail's facts stayed
//! inside the worker's transaction, went to the ledger, and stopped. So a buyer whose refund
//! failed learned nothing, and a buyer whose refund settled learned nothing either — which is
//! worse than it sounds, because the outbid mail can only ever say "on its way" and something has
//! to say "it arrived".
//!
//! # The events name the movement, not the money's position
//!
//! Each payload carries the `movement_key`, and the fan-out **reads the position back** from
//! `ever_now_rail_call` when it renders. That is deliberate: an event is a record of a transition at
//! a moment, and by the time a mail is written the movement may have moved on (a settle can
//! arrive while the "on its way" mail is still queued). The reader wants the position now, not
//! the position then, and the only honest way to have both is to publish the transition and read
//! the state.
//!
//! # The seller hears the refunds of their own sales (spec 033 FR-013)
//!
//! A refund was told to the payer alone, on `money/{payer}`, so a seller's endpoint — and the Ever Now
//! Ops instance behind it — learned that a sale had been cancelled or refunded from nothing at all.
//! Version 2 writes a **seller copy** of the same fact, of the same type, on `seller/{handle}`, in
//! the same transaction as the payer's: the body is identical (the sale, its slot, both parties and
//! why), only the topic differs. It is written only when the refund's ORIGINATING command names a
//! sold slot (`engine::sale_refund`, confirmed against the slot row by `store::sale_parties`): a
//! displaced leader's refund and a refused prepaid payment returned money that never bought a
//! slot, so they have no seller to tell (OP-033-2 — every seller, never an outbid).
//!
//! The two copies are ONE fact: the notification fan-out keys the payer's mail on the movement and
//! the type (`{movement_key}#{type}`), so whichever copy it reads first mails the buyer and the
//! other finds the mail already claimed (FR-014, SC-003).
//!
//! # The topics are private and publish nothing
//!
//! `money/{payer}` carries an account ULID and `/rt/sse` takes no credential, so the payload is
//! classified in `PublicProjection::ever_now_defaults` with an **empty** allowlist — the same
//! deliberate silence the escrow gate has. A stranger who guesses the topic gets envelopes. The
//! seller copy names the buyer's account too, and `seller/{handle}` is a public topic, so the
//! same empty allowlist is what keeps that account off the credential-free wire (D74 §2.14).

use ever_now_core::{MoneyCommand, PendingEvent};
use ever_now_db::outbox::OutboxWriter;
use ever_now_plugin_auction::{MANIFEST as AUCTION, engine, pool, store};
use sqlx::PgConnection;

/// A refund has been accepted by the rail and is on its way to the buyer.
pub const REFUND_STARTED: &str = "money.refund_started";
/// The rail confirmed the refund reached the buyer.
pub const REFUND_SETTLED: &str = "money.refund_settled";
/// The rail could not return the money; the payer is still owed it.
pub const REFUND_FAILED: &str = "money.refund_failed";
/// The `schema_version` the three refund facts carry (spec 033 FR-002). Version 2 adds the sale
/// the refund returns (`slot_id`, `sale`, `seller`, `buyer`, `reason`, `minutes_refunded`) — null
/// on a refund of money that never bought a slot — and the seller's copy (FR-013).
pub const REFUND_SCHEMA_VERSION: u32 = 2;

/// The payer and amount of a refund-shaped command, or `None` when it is not one.
///
/// Reads the ORIGINATING command rather than the rail's account of it, for the same reason
/// `resolution_command` does: a webhook is an unauthenticated stranger's story, and letting it
/// name the sum would let it name a different one.
#[must_use]
pub fn refund_party(command: &MoneyCommand) -> Option<(String, i64, &'static str)> {
    match command {
        MoneyCommand::Refund { payer, amount, .. }
        | MoneyCommand::RefundFailed { payer, amount, .. } => {
            Some((payer.clone(), amount.minor(), amount.currency().code()))
        }
        _ => None,
    }
}

/// The sold slot a refund returns the money of — what both copies carry and the seller's is
/// addressed by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefundedSale {
    /// The sold slot (`p_auction.slot.id`).
    pub slot_id: String,
    /// The sale: the capture the refund returns, as `time.slot_won.sale` names it.
    pub sale: String,
    /// The seller's handle — the topic the seller's copy is published on.
    pub seller: String,
    /// The buyer's account.
    pub buyer: String,
    /// `cancellation` | `refusal` | `dispute_upheld` | `money_back`.
    pub reason: &'static str,
    /// The minutes of a pool it returns; `None` for a block, which comes back whole.
    pub minutes: Option<i32>,
}

/// The sold slot the ORIGINATING refund command names, or `None` when it names none — a refund
/// another plugin booked, a displaced leader's, a refused prepaid payment's, or a key whose slot
/// is not funded by the capture the refund returns.
///
/// # Errors
/// [`ever_now_core::EverNowError::Upstream`] on storage failure.
pub async fn refunded_sale(
    conn: &mut PgConnection,
    plugin: &str,
    originating: &MoneyCommand,
) -> ever_now_core::Result<Option<RefundedSale>> {
    let MoneyCommand::Refund {
        capture_id,
        idempotency_key,
        ..
    } = originating
    else {
        return Ok(None);
    };
    if plugin != AUCTION.id.as_str() {
        return Ok(None);
    }
    let Some((slot_id, reason)) = engine::sale_refund(idempotency_key) else {
        return Ok(None);
    };
    let Some((seller, buyer)) = store::sale_parties(conn, slot_id, capture_id).await? else {
        return Ok(None);
    };
    Ok(Some(RefundedSale {
        slot_id: slot_id.to_owned(),
        sale: capture_id.clone(),
        seller,
        buyer,
        reason: reason.token(),
        minutes: pool::minutes_refunded(conn, idempotency_key).await?,
    }))
}

/// Publishes one refund-lifecycle fact, inside the caller's transaction: the payer's copy on
/// `money/{payer}`, and — when `sale` names the sold slot it returns — the seller's copy on
/// `seller/{handle}` beside it, with the same body.
///
/// Called from the transaction that records the outcome, never after it: an event published
/// outside it could describe a movement whose ledger entry rolled back.
///
/// # Errors
/// The caller's error type on a storage failure.
pub async fn publish_refund(
    tx: &mut PgConnection,
    event_type: &'static str,
    movement_key: &str,
    payer: &str,
    amount_minor: i64,
    currency: &str,
    sale: Option<&RefundedSale>,
) -> Result<(), sqlx::Error> {
    let data = serde_json::json!({
        "schema_version": REFUND_SCHEMA_VERSION,
        "movement_key": movement_key,
        "payer": payer,
        "amount_minor": amount_minor,
        "currency": currency,
        "slot_id": sale.map(|sale| sale.slot_id.as_str()),
        "sale": sale.map(|sale| sale.sale.as_str()),
        "seller": sale.map(|sale| sale.seller.as_str()),
        "buyer": sale.map(|sale| sale.buyer.as_str()),
        "reason": sale.map(|sale| sale.reason),
        // A block comes back whole, so no minutes are counted (spec 039 FR-020).
        "minutes_refunded": sale.and_then(|sale| sale.minutes),
    });
    append(
        tx,
        &PendingEvent::new(format!("money/{payer}"), event_type, data.clone()),
    )
    .await?;
    if let Some(sale) = sale {
        append(
            tx,
            &PendingEvent::new(format!("seller/{}", sale.seller), event_type, data),
        )
        .await?;
    }
    Ok(())
}

/// [`publish_refund`] for a refund that returns no sold slot's money: the payer's copy alone.
///
/// # Errors
/// The caller's error type on a storage failure.
pub async fn publish(
    tx: &mut PgConnection,
    event_type: &'static str,
    movement_key: &str,
    payer: &str,
    amount_minor: i64,
    currency: &str,
) -> Result<(), sqlx::Error> {
    publish_refund(
        tx,
        event_type,
        movement_key,
        payer,
        amount_minor,
        currency,
        None,
    )
    .await
}

async fn append(tx: &mut PgConnection, event: &PendingEvent) -> Result<(), sqlx::Error> {
    OutboxWriter::append(tx, event)
        .await
        .map(|_| ())
        .map_err(|error| sqlx::Error::Protocol(error.to_string()))
}

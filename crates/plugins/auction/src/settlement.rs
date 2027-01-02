// SPDX-License-Identifier: Apache-2.0
//! The settlement window's contact exchange (D25, ruled by D86).
//!
//! # What "settlement" is here, and what it deliberately is not
//!
//! D25 leaves a **settlement window** between the auction's close and the slot's start "for
//! capture, notification and contact exchange". D86 says what is exchanged in it: the buyer's
//! email address and, when they have one, their handle. D86's own section on timing is emphatic
//! that this belongs to the **purchase, not the payout** — "contact exchanged at escrow release
//! would reach the seller *after* the hour they were supposed to deliver".
//!
//! So the gate is the CAPTURE, not the settle and not the release. A sale's `capture_ref` names a
//! `money.captured` ledger entry, that entry is dispatched to the rail as one `ever_now_rail_call`
//! row, and this pass exchanges contact when that row says `succeeded`. Three things follow:
//!
//! - **An escrowed sale exchanges contact at once**, with its money still held against the
//!   release gate. That is the ruling's whole point.
//! - **A slot alone is not settlement.** A slot row exists the instant an auction closes, while
//!   the buyer's charge may still be in flight — or may yet be declined. Reading the slot's
//!   existence as settlement would hand a seller a stranger's email address for a payment that
//!   never happened.
//! - **The fact is stored, once, in one column.** `contact_exchanged_at` is what every surface
//!   asks. A dashboard that re-derived "has this settled" from the rail itself would be a second
//!   opinion, and two opinions about whether an address may be disclosed is one too many.
//!
//! # Why a pass rather than a hook on the capture
//!
//! The capture's answer arrives in the worker's rail dispatcher, which knows about movements and
//! nothing about slots — and for the hold lane it arrives in a job that runs after the close
//! transaction has long committed. A pass that asks "which sold slots have a succeeded capture
//! and no exchange yet" needs no coupling in either direction and is correct after a crash, a
//! restart, or a rail that answered three days late.
//!
//! The claim is the `UPDATE`, not the `SELECT` — the same discipline, and for the same reason, as
//! `ever-now-plugin-notify`'s `done` marker: under `READ COMMITTED` a second pass can select a row
//! a first pass has already finished, so the row lock is not the arbiter. `contact_exchanged_at`
//! going from NULL to non-NULL is, and the pass that wins the update is the only one that emits
//! the event.

use ever_now_core::{PendingEvent, Result};
use ever_now_db::outbox::OutboxWriter;
use sqlx::{PgConnection, Row as _};
use time::OffsetDateTime;

use crate::engine::{CONTACT_EXCHANGE_READY, SALE_SCHEMA_VERSION, capture_movement_key, wire};
use crate::store::upstream;

/// What one settlement pass did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SettlementReport {
    /// Sales whose capture has succeeded and whose contact exchange this pass claimed.
    pub exchanged: usize,
}

impl SettlementReport {
    /// Whether the pass found nothing to do.
    #[must_use]
    pub const fn is_idle(&self) -> bool {
        self.exchanged == 0
    }
}

/// One settlement pass: sold slots whose capture succeeded at the rail get their contact
/// exchange, once each.
///
/// # Errors
/// [`ever_now_core::EverNowError::Upstream`] on storage failure — the transaction rolls back whole,
/// so a slot is either exchanged and announced or neither.
pub async fn settlement_pass(
    conn: &mut PgConnection,
    now: OffsetDateTime,
    batch: i64,
) -> Result<SettlementReport> {
    let mut tx = sqlx::Acquire::begin(&mut *conn).await.map_err(upstream)?;
    // The join is on the movement key the host composes for a capture. Building it in SQL rather
    // than looking each slot up separately keeps the pass one query, and `capture_movement_key`
    // is the single place that composition lives.
    let rows = sqlx::query(
        "SELECT s.id, s.seller, s.buyer, s.amount_minor, s.charged_minor, s.currency,
                s.start_at, s.end_at, s.release_state, b.handle AS buyer_handle,
                p.minutes_total AS pool_minutes
           FROM p_auction.slot s
           JOIN ever_now_rail_call rc
             ON rc.movement_key = $2 || s.capture_ref
           LEFT JOIN account b ON b.id = s.buyer
           LEFT JOIN p_auction.pool p ON p.slot_id = s.id
          WHERE s.contact_exchanged_at IS NULL
            AND s.capture_ref IS NOT NULL
            AND rc.state = 'succeeded'
          ORDER BY s.created_at
          LIMIT $1
          FOR UPDATE OF s SKIP LOCKED",
    )
    .bind(batch.clamp(1, 500))
    .bind(capture_movement_key(""))
    .fetch_all(&mut *tx)
    .await
    .map_err(upstream)?;

    let mut report = SettlementReport::default();
    for row in &rows {
        let id: String = row.try_get("id").map_err(upstream)?;
        // The claim. A second pass that selected this row before this one committed finds zero
        // rows here and emits nothing.
        let claimed = sqlx::query(
            "UPDATE p_auction.slot SET contact_exchanged_at = $2
              WHERE id = $1 AND contact_exchanged_at IS NULL",
        )
        .bind(&id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(upstream)?;
        if claimed.rows_affected() == 0 {
            continue;
        }
        let seller: String = row.try_get("seller").map_err(upstream)?;
        let start: OffsetDateTime = row.try_get("start_at").map_err(upstream)?;
        let end: OffsetDateTime = row.try_get("end_at").map_err(upstream)?;
        let mut data = serde_json::json!({
            "schema_version": SALE_SCHEMA_VERSION,
            "slot": id,
            // Equal to `slot`, under the name every version 2 event uses (spec 033 FR-010).
            // Nothing personal is added: the contact is read back, never written here (D86).
            "slot_id": id,
            "seller": seller,
            // The buyer's public handle, when they hold one — named to the seller HERE, at
            // the exchange, and never on the sale event (spec 033): the
            // seller's console shows it only inside the contact, from this moment on.
            "buyer_handle": row
                .try_get::<Option<String>, _>("buyer_handle")
                .map_err(upstream)?,
            "buyer": row.try_get::<String, _>("buyer").map_err(upstream)?,
            "amount_minor": row.try_get::<i64, _>("amount_minor").map_err(upstream)?,
            "charged_minor": row
                .try_get::<Option<i64>, _>("charged_minor")
                .map_err(upstream)?,
            "currency": row.try_get::<String, _>("currency").map_err(upstream)?,
            "escrow": row.try_get::<String, _>("release_state").map_err(upstream)? == "pending",
            "slot_window": { "start": wire(start), "end": wire(end) },
        });
        // Hours that are used over weeks: the window is when they can be used, and no appointment.
        if let Some(minutes) = row
            .try_get::<Option<i32>, _>("pool_minutes")
            .map_err(upstream)?
        {
            data["pool_minutes"] = minutes.into();
        }
        let event = PendingEvent::new(format!("seller/{seller}"), CONTACT_EXCHANGE_READY, data);
        OutboxWriter::append(&mut tx, &event)
            .await
            .map_err(upstream)?;
        report.exchanged += 1;
    }
    tx.commit().await.map_err(upstream)?;
    Ok(report)
}

/// Whether a sale's contact exchange has happened — the one predicate every surface asks.
///
/// # Errors
/// [`ever_now_core::EverNowError::Upstream`] on storage failure.
pub async fn contact_exchanged_at(
    conn: &mut PgConnection,
    slot_id: &str,
) -> Result<Option<OffsetDateTime>> {
    sqlx::query_scalar("SELECT contact_exchanged_at FROM p_auction.slot WHERE id = $1")
        .bind(slot_id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(upstream)
        .map(Option::flatten)
}

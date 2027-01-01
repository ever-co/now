// SPDX-License-Identifier: Apache-2.0
//! The outbox pass and the hold pass: committed facts become records (spec 041 FR-005, FR-006).
//!
//! # Committed rows only, each marked once
//!
//! D13: the connector reads `ever_now_outbox`, which holds an event only if the change that produced
//! it committed. Each consumed row is MARKED in `p_gauzy.seen`, in the same transaction as the
//! records it builds — the claim is the `seen` insert, as `p_notify.done` is one plugin over, so a
//! second pass, a second replica or a replay builds nothing new. There is no outbox-id cursor: ids
//! are minted in time order, not commit order, and a watermark would step over a row that commits
//! late. Replay from anywhere is safe anyway: `record_key` is the idempotency key, and a version
//! that is not higher than the stored one changes nothing.
//!
//! # What each event does
//!
//! - `time.slot_ended` — the slot's records, built now and HELD until the refusal window closes
//!   (`refusal_closes` + [`HOLD_GRACE`]). The slot is found by `slot_id` (version 2, which spec
//!   033 writes) or, for a version 1 row written before it, by `sale` — through [`SlotLookup`],
//!   which the composition root implements over the auction plugin's store. A pool sale builds
//!   nothing.
//! - `escrow.resolved` with outcome `refunded`, and `time.slot_cancelled` — whichever its `why`:
//!   the buyer's cancellation before the start, or `capture_declined`, a block whose money never
//!   arrived (its gate is `void`, and it gets this event INSTEAD of `time.slot_ended`). Either way
//!   nothing was sold: the slot's records become corrections to zero. Held ones never reach Gauzy;
//!   a written one is soft-deleted there.
//! - `usage.accepted` — one record per worker entry of the accepted version (Feature 039). A
//!   refund of the pool corrects none of these: the minutes were worked, whoever paid in the end.
//!
//! # The hold
//!
//! `time.slot_ended` fires at the slot's end, which is when the buyer's right to refuse OPENS. A
//! refusal, or a dispute later upheld, refunds the slot in full — and a refunded slot has no
//! record. So a slot record is not released to the writer until the window has closed and the
//! slot's gate says the time stands ([`crate::record::gate`]); a slot still disputed is looked at
//! again later, and one refunded is settled as a correction to zero that never reaches Gauzy.

use ever_now_core::Result;
use serde_json::Value;
use sqlx::{PgConnection, Row as _};
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};

use crate::record::{Gate, SlotFacts, UsageAccepted, gate, slot_drafts};
use crate::store::{self, Owner};
use crate::upstream;

/// How long after the refusal window closes a slot record is still held: a refusal that began a
/// moment before the close may commit a moment after it, and the gate must see it.
pub const HOLD_GRACE: Duration = Duration::minutes(10);
/// How long a slot under an open dispute waits before its gate is read again.
pub const DISPUTE_RECHECK: Duration = Duration::hours(1);

/// The event types this pass consumes.
pub const CONSUMED: [&str; 4] = [
    "time.slot_ended",
    "usage.accepted",
    "escrow.resolved",
    "time.slot_cancelled",
];

/// Reads a sold slot. Implemented by the composition root over the auction plugin's store, so this
/// plugin never reads `p_auction` itself (constitution I).
#[async_trait::async_trait]
pub trait SlotLookup: Send + Sync {
    /// The slot by id.
    async fn by_id(&self, conn: &mut PgConnection, slot_id: &str) -> Result<Option<SlotFacts>>;
    /// The slot by its sale (capture reference) — how a v1 `time.slot_ended` row names it.
    async fn by_sale(&self, conn: &mut PgConnection, sale: &str) -> Result<Option<SlotFacts>>;
}

/// What one outbox pass did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct IntakeReport {
    /// Rows claimed and marked.
    pub handled: usize,
    /// Records built or raised to a higher version.
    pub built: usize,
    /// Records corrected to zero by a refund.
    pub corrected: usize,
}

impl IntakeReport {
    /// Whether the pass found nothing to do.
    #[must_use]
    pub fn is_idle(&self) -> bool {
        self.handled == 0
    }
}

/// The connection a seller's time feeds, and the owner part of its record keys: the workspace id,
/// or the seller's handle when the account has no workspace.
async fn feed_of(
    conn: &mut PgConnection,
    seller: &str,
) -> Result<Option<(store::Connection, String)>> {
    let Some(account) = ever_now_auth::account_by_handle(conn, seller).await? else {
        return Ok(None);
    };
    let (owner, owner_ref) = match account.workspace_id {
        Some(workspace) => (Owner::Workspace(workspace.clone()), workspace),
        None => (Owner::Account(account.id), seller.to_owned()),
    };
    Ok(store::connection_for(conn, &owner)
        .await?
        .map(|connection| (connection, owner_ref)))
}

fn text<'a>(data: &'a Value, key: &str) -> Option<&'a str> {
    data.get(key).and_then(Value::as_str)
}

/// The slot a refund event names: `slot_id` (v2), else `slot` when it is an id rather than a window.
fn refunded_slot(data: &Value) -> Option<&str> {
    text(data, "slot_id").or_else(|| text(data, "slot"))
}

async fn slot_ended(
    conn: &mut PgConnection,
    lookup: &dyn SlotLookup,
    data: &Value,
) -> Result<usize> {
    let Some(seller) = text(data, "seller") else {
        return Ok(0);
    };
    let Some((connection, owner_ref)) = feed_of(conn, seller).await? else {
        return Ok(0);
    };
    // v2 names the slot; a v1 row (written before spec 033's version 2) names only the sale.
    let facts = match (text(data, "slot_id"), text(data, "sale")) {
        (Some(slot_id), _) => lookup.by_id(conn, slot_id).await?,
        (None, Some(sale)) => lookup.by_sale(conn, sale).await?,
        (None, None) => None,
    };
    let Some(facts) = facts else {
        tracing::warn!(
            seller,
            "time.slot_ended names a slot this build cannot find"
        );
        return Ok(0);
    };
    let closes = text(data, "refusal_closes")
        .and_then(|at| OffsetDateTime::parse(at, &Rfc3339).ok())
        .unwrap_or(facts.end + Duration::DAY);
    let mut built = 0;
    for draft in slot_drafts(&owner_ref, &facts) {
        if store::upsert_draft(conn, &connection.id, &draft, Some(closes + HOLD_GRACE)).await? {
            built += 1;
        }
    }
    Ok(built)
}

async fn usage_accepted(conn: &mut PgConnection, topic: &str, data: &Value) -> Result<usize> {
    // FR-024a publishes on `seller/{handle}` and does not repeat the handle in the body.
    let Some(seller) = topic.strip_prefix("seller/") else {
        return Ok(0);
    };
    let usage = match UsageAccepted::parse(data) {
        Ok(usage) => usage,
        Err(why) => {
            tracing::warn!(seller, why, "usage.accepted cannot be read");
            return Ok(0);
        }
    };
    let Some((connection, owner_ref)) = feed_of(conn, seller).await? else {
        return Ok(0);
    };
    store::apply_usage(conn, &connection.id, &owner_ref, seller, &usage).await
}

/// One outbox pass: claim each unconsumed row of the four types, build what it implies — in ONE
/// transaction, so a crash rebuilds rather than half-builds.
///
/// # Errors
/// [`ever_now_core::EverNowError::Upstream`] on storage failure — the transaction rolls back whole.
pub async fn intake_pass(
    conn: &mut PgConnection,
    lookup: &dyn SlotLookup,
    batch: i64,
) -> Result<IntakeReport> {
    let mut tx = sqlx::Acquire::begin(&mut *conn).await.map_err(upstream)?;
    // No row lock on the outbox: the realtime dispatcher and the notify pass read the same rows,
    // and the `seen` insert below is the claim (it serialises two passes on its primary key).
    let rows = sqlx::query(
        "SELECT o.id, o.topic, o.event_type, o.data FROM ever_now_outbox o
           LEFT JOIN p_gauzy.seen s ON s.outbox_id = o.id
          WHERE s.outbox_id IS NULL AND o.event_type = ANY($1)
          ORDER BY o.id
          LIMIT $2",
    )
    .bind(CONSUMED.as_slice())
    .bind(batch)
    .fetch_all(&mut *tx)
    .await
    .map_err(upstream)?;
    let mut report = IntakeReport::default();
    for row in &rows {
        let id: String = row.try_get("id").map_err(upstream)?;
        let claimed =
            sqlx::query("INSERT INTO p_gauzy.seen (outbox_id) VALUES ($1) ON CONFLICT DO NOTHING")
                .bind(&id)
                .execute(&mut *tx)
                .await
                .map_err(upstream)?;
        if claimed.rows_affected() == 0 {
            continue;
        }
        report.handled += 1;
        let event_type: String = row.try_get("event_type").map_err(upstream)?;
        let topic: String = row.try_get("topic").map_err(upstream)?;
        let data: Value = row.try_get("data").map_err(upstream)?;
        match event_type.as_str() {
            "time.slot_ended" => report.built += slot_ended(&mut tx, lookup, &data).await?,
            "usage.accepted" => report.built += usage_accepted(&mut tx, &topic, &data).await?,
            "escrow.resolved" if text(&data, "outcome") == Some("refunded") => {
                if let Some(slot) = refunded_slot(&data) {
                    let corrected = store::correct_slot_to_zero(&mut tx, slot).await?;
                    report.corrected += usize::try_from(corrected).unwrap_or(usize::MAX);
                }
            }
            "time.slot_cancelled" => {
                if let Some(slot) = refunded_slot(&data) {
                    let corrected = store::correct_slot_to_zero(&mut tx, slot).await?;
                    report.corrected += usize::try_from(corrected).unwrap_or(usize::MAX);
                }
            }
            _ => {}
        }
    }
    tx.commit().await.map_err(upstream)?;
    Ok(report)
}

/// What one hold pass did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HoldReport {
    /// Slots whose records went to the writer.
    pub released: usize,
    /// Slots refunded meanwhile: their records were settled at zero, unwritten.
    pub refunded: usize,
    /// Slots still under an open dispute.
    pub waiting: usize,
}

/// Releases the slot records whose refusal window has closed, by what each slot's gate says now.
///
/// `only` restricts the pass to one connection (a test's); the worker passes `None`.
///
/// # Errors
/// [`ever_now_core::EverNowError::Upstream`] on storage failure.
pub async fn hold_pass(
    conn: &mut PgConnection,
    lookup: &dyn SlotLookup,
    now: OffsetDateTime,
    only: Option<&str>,
    batch: i64,
) -> Result<HoldReport> {
    let slots: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT slot_id FROM p_gauzy.record
          WHERE hold_until IS NOT NULL AND hold_until <= $1
            AND ($2::TEXT IS NULL OR connection_id = $2)
          LIMIT $3",
    )
    .bind(now)
    .bind(only)
    .bind(batch)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    let mut report = HoldReport::default();
    for slot_id in slots {
        let verdict = match lookup.by_id(conn, &slot_id).await? {
            Some(facts) => gate(&facts),
            // A slot that no longer exists sold nothing anybody can be billed for.
            None => Gate::NoRecord,
        };
        let query = match verdict {
            Gate::Release => {
                report.released += 1;
                sqlx::query(
                    "UPDATE p_gauzy.record SET hold_until = NULL, next_at = now(), updated_at = now()
                      WHERE slot_id = $1 AND hold_until IS NOT NULL",
                )
                .bind(&slot_id)
            }
            Gate::Wait => {
                report.waiting += 1;
                sqlx::query(
                    "UPDATE p_gauzy.record SET hold_until = $2, updated_at = now()
                      WHERE slot_id = $1 AND hold_until IS NOT NULL",
                )
                .bind(&slot_id)
                .bind(now + DISPUTE_RECHECK)
            }
            Gate::NoRecord => {
                report.refunded += 1;
                sqlx::query(
                    "UPDATE p_gauzy.record
                        SET hold_until = NULL, minutes = 0, state = 'corrected_to_zero',
                            updated_at = now()
                      WHERE slot_id = $1 AND hold_until IS NOT NULL AND gauzy_time_log_id IS NULL",
                )
                .bind(&slot_id)
            }
        };
        query.execute(&mut *conn).await.map_err(upstream)?;
    }
    Ok(report)
}

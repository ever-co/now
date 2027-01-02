// SPDX-License-Identifier: Apache-2.0
//! The seller's transfer (D77 Express; D91/D92 timing): the `payout.transfer` job's body.
//!
//! Scheduled by the auction engine for the refusal window's close. When it runs, the seller's
//! tier guard is added on top (window close + 72 h at tier 0, + 24 h at tier 1, + 0 at tier 2);
//! a job that is early re-queues itself for the exact due moment rather than spinning on the
//! backoff ladder. One `Transfer` per capture, for the amount the settle credited the seller —
//! read from the ledger, never recomputed.

use ever_now_core::{Currency, EverNowError, JobSpec, Money, Result};
use ever_now_plugin_auction::engine::TRANSFER_JOB;
use ever_now_plugin_auction::{MANIFEST as AUCTION, pool, service};
use ever_now_plugin_host::{MoneyScope, apply};
use ever_now_plugin_wallet::store as wallet;
use sqlx::{Acquire as _, PgConnection, PgPool, Row as _};
use time::OffsetDateTime;
use tracing::info;

/// What running the job did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferReport {
    /// The transfer is booked and dispatched to the rail.
    Transferred {
        /// The transfer's idempotency key.
        key: String,
    },
    /// Too early: re-queued for `due`.
    Rescheduled {
        /// When it will run.
        due: OffsetDateTime,
    },
    /// Nothing to transfer.
    Skipped(String),
}

/// Runs one `payout.transfer` job.
///
/// # Errors
/// [`EverNowError::NotFound`] for an unknown capture; [`EverNowError::Upstream`] on storage failure.
pub async fn run_transfer(
    pool: &PgPool,
    scope: &MoneyScope,
    capture_ref: &str,
    seller: &str,
) -> Result<TransferReport> {
    let mut conn = pool.acquire().await.map_err(upstream)?;
    let mut tx = conn.begin().await.map_err(upstream)?;
    // The guard is the seller's tier's (D3's ladder, re-based on window close by D92).
    let tier = wallet::tier(&mut tx, seller).await?;
    let guard_hours = wallet::guard_hours(tier);
    let seller_net = settled_credit(&mut tx, capture_ref, seller).await?;
    // Due by the database's clock alone, read after the slot's lock (spec 033).
    let decision = service::transfer_due(&mut tx, capture_ref, seller_net, guard_hours).await?;
    let report = match decision {
        service::TransferDecision::Transfer(placed) => {
            apply(
                &mut tx,
                AUCTION.id,
                AUCTION.capabilities,
                scope,
                &placed.effects,
            )
            .await?;
            let key = placed.response["key"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            info!(capture_ref, seller, tier, key, "transfer booked");
            TransferReport::Transferred { key }
        }
        service::TransferDecision::Later { due } => {
            ever_now_db::enqueue_job_once(
                &mut tx,
                &JobSpec::at(
                    TRANSFER_JOB,
                    serde_json::json!({ "seller": seller, "capture_ref": capture_ref }),
                    due,
                ),
                &format!("{TRANSFER_JOB}:{capture_ref}:{}", due.unix_timestamp()),
            )
            .await
            .map_err(upstream)?;
            TransferReport::Rescheduled { due }
        }
        service::TransferDecision::Skip { why } => TransferReport::Skipped(why),
    };
    tx.commit().await.map_err(upstream)?;
    Ok(report)
}

/// What the settle credited the seller for this capture — the amount that is actually owed.
///
/// The settle entry's reference is `auction:{capture}:{settle key}`, and its credit leg on
/// `seller:{handle}` is the net after the seller fee at the rate in force then. Reading it back
/// is D72's "carried rather than recomputed": a rate change tomorrow must not change what a sale
/// made today pays out. A trial's fee is credited by its own entry, whole (spec 040 FR-012).
async fn settled_credit(
    conn: &mut PgConnection,
    capture_ref: &str,
    seller: &str,
) -> Result<Option<Money>> {
    let prefix = format!("auction:{capture_ref}:");
    let row = sqlx::query(
        "SELECT -p.amount_minor AS credited, p.currency
           FROM ledger_entry e
           JOIN ledger_posting p ON p.entry_id = e.id
           JOIN ledger_account a ON a.id = p.account_id
          WHERE e.kind IN ('money.settled', 'money.settled_pass_through')
            AND left(e.reference, length($1)) = $1
            AND a.key = $2
            AND p.amount_minor < 0
          ORDER BY e.id DESC
          LIMIT 1",
    )
    .bind(&prefix)
    .bind(format!("seller:{seller}"))
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.map(|row| {
        let minor: i64 = row.try_get("credited").map_err(upstream)?;
        let code: String = row.try_get("currency").map_err(upstream)?;
        Ok(Money::from_minor(minor, Currency::from_code(&code)?))
    })
    .transpose()
}

/// Runs one `pool.transfer` job (spec 039 FR-016), in the caller's transaction: pays one slice of a pool
/// out, less what corrections of slices paid earlier took back from the seller. `Some(at)` is not yet.
///
/// Both sides are read from the ledger, under the references their entries were booked with, for the
/// reason [`settled_credit`]'s note gives.
///
/// # Errors
/// [`EverNowError::NotFound`] for an unknown slice; [`EverNowError::Upstream`] on storage failure.
pub async fn run_slice_transfer(
    tx: &mut PgConnection,
    scope: &MoneyScope,
    slice_id: &str,
    seller: &str,
) -> Result<Option<OffsetDateTime>> {
    let tier = wallet::tier(tx, seller).await?;
    let guard_hours = wallet::guard_hours(tier);
    let slice = match pool::payment_due(tx, slice_id, guard_hours).await? {
        pool::Payment::Due(slice) => slice,
        pool::Payment::Later(at) => return Ok(Some(at)),
        pool::Payment::Never => return Ok(None),
    };
    let booked = seller_side(tx, &slice.capture_ref, &pool::slice_key(slice_id), seller).await?;
    let mut amount = booked.ok_or_else(|| {
        EverNowError::internal(format!(
            "slice `{slice_id}` credited its seller nothing in the ledger"
        ))
    })?;
    for reversal in &slice.reversals {
        let key = pool::reversal_key(reversal);
        if let Some(back) = seller_side(tx, &slice.capture_ref, &key, seller).await? {
            amount = amount.checked_add(back)?;
        }
    }
    let mut kept_back = Vec::new();
    for owed in pool::owed_by(tx, seller, amount.currency()).await? {
        if !amount.is_positive() {
            break;
        }
        let key = pool::reversal_key(&owed.reversal_id);
        let back = seller_side(tx, &owed.capture_ref, &key, seller).await?;
        let owes = back.map_or(0, Money::minor).saturating_neg() - owed.netted_minor;
        let keeps = owes.min(amount.minor());
        if keeps <= 0 {
            continue;
        }
        let keeps = Money::from_minor(keeps, amount.currency());
        amount = amount.checked_sub(keeps)?;
        kept_back.push(pool::Netting {
            reversal_id: owed.reversal_id,
            amount: keeps,
            whole: keeps.minor() == owes,
        });
    }
    let effects = pool::pay(tx, &slice, amount, &kept_back).await?;
    apply(tx, AUCTION.id, AUCTION.capabilities, scope, &effects).await?;
    info!(slice_id, seller, tier, amount = %amount, "slice paid out");
    Ok(None)
}

/// A part of a sale its seller was credited and has not been sent: hours already used, waiting for
/// their day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    /// The sale.
    pub slot_id: String,
    /// What the seller holds of it, after their fee and its corrections.
    pub net_minor: i64,
    /// When it was credited.
    pub settled_at: OffsetDateTime,
    /// When its payout guard starts to count.
    pub guard_from: OffsetDateTime,
    /// Whether the sale's buyer has reported a problem, which stops it.
    pub disputed: bool,
}

/// What `seller` was credited for used hours and not sent yet, as the ledger holds it.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn waiting_slices(conn: &mut PgConnection, seller: &str) -> Result<Vec<Waiting>> {
    let mut waiting = Vec::new();
    for slice in pool::unpaid(conn, seller).await? {
        let mut net_minor: i64 = 0;
        for key in &slice.entries {
            let booked = seller_side(conn, &slice.capture_ref, key, seller).await?;
            net_minor = net_minor.saturating_add(booked.map_or(0, Money::minor));
        }
        waiting.push(Waiting {
            slot_id: slice.slot_id,
            net_minor,
            settled_at: slice.settled_at,
            guard_from: slice.settled_at + pool::TRANSFER_AFTER,
            disputed: slice.disputed,
        });
    }
    Ok(waiting)
}

/// What the entry booked under `key` against a capture moved on the seller's own account: positive for
/// a credit, negative for what a correction took back, `None` when nothing was booked under it.
async fn seller_side(
    conn: &mut PgConnection,
    capture_ref: &str,
    key: &str,
    seller: &str,
) -> Result<Option<Money>> {
    let row: Option<(i64, String)> = sqlx::query_as(
        "SELECT -p.amount_minor, p.currency
           FROM ledger_entry e
           JOIN ledger_posting p ON p.entry_id = e.id
           JOIN ledger_account a ON a.id = p.account_id
          WHERE e.kind IN ('money.settled_slice', 'money.slice_reversed')
            AND e.reference = $1 AND a.key = $2",
    )
    .bind(format!("{}:{capture_ref}:{key}", AUCTION.id))
    .bind(format!("seller:{seller}"))
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.map(|(minor, code)| Ok(Money::from_minor(minor, Currency::from_code(&code)?)))
        .transpose()
}

fn upstream(error: impl core::fmt::Display) -> EverNowError {
    EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}

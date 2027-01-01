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
use ever_now_plugin_auction::{MANIFEST as AUCTION, service};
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

fn upstream(error: impl core::fmt::Display) -> EverNowError {
    EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}

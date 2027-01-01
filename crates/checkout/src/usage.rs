// SPDX-License-Identifier: Apache-2.0
//! A usage report, from the auction plugin's decision to the books and the queue (spec 039).
//!
//! The plugin that holds the sales judges a report and writes it down; what it cannot do is move the
//! money or reach another component's job. Both happen here, in the transaction the report is stored
//! in, so a report is accepted with everything it causes or not at all (D13).

use ever_now_core::{EverNowError, Result};
use ever_now_plugin_auction::{MANIFEST as AUCTION, pool};
use ever_now_plugin_host::{MoneyScope, apply};
use serde_json::Value;
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};

/// Makes the job that announces a sale's end due now: a pool whose last minute was used ends today,
/// and that job was queued for the last day it could have been used. A sale whose end was announced
/// already has no such job left, so it is announced once whatever a correction does to it.
///
/// The predicate repeats the partial index `ever_now_job_block_capture`'s, so the planner can use it.
const END_NOW: &str = "UPDATE ever_now_job SET run_at = now()
  WHERE kind IN ('slot.started', 'slot.ended') AND completed_at IS NULL AND parked_at IS NULL
    AND payload->>'capture_ref' = $1
    AND kind = 'slot.ended' AND claimed_at IS NULL AND run_at > now()";

/// Takes one report of `workspace_id`, whose accounts are `handles`, and applies what it settles.
///
/// # Errors
/// `Ok(Err(refusal))` with nothing written; [`EverNowError::Money`] when the books refuse a part;
/// [`EverNowError::Upstream`] on storage failure.
pub async fn accept(
    tx: &mut PgConnection,
    scope: &MoneyScope,
    workspace_id: &str,
    handles: &[String],
    report: &pool::Report,
) -> Result<core::result::Result<pool::Recorded, pool::Refusal>> {
    let recorded = match pool::take_report(tx, workspace_id, handles, report).await? {
        Ok(recorded) => recorded,
        Err(refusal) => return Ok(Err(refusal)),
    };
    apply(
        tx,
        AUCTION.id,
        AUCTION.capabilities,
        scope,
        &recorded.effects,
    )
    .await?;
    for capture_ref in &recorded.ended {
        end_now(tx, capture_ref).await?;
    }
    Ok(Ok(recorded))
}

async fn end_now(tx: &mut PgConnection, capture_ref: &str) -> Result<()> {
    sqlx::query(END_NOW)
        .bind(capture_ref)
        .execute(&mut *tx)
        .await
        .map_err(|error| EverNowError::Upstream {
            service: "postgres".to_owned(),
            message: error.to_string(),
        })?;
    Ok(())
}

/// Takes a buyer's request for the unused hours of their purchase (spec 039 FR-020).
///
/// # Errors
/// `Ok(Err(refusal))` with nothing written; [`EverNowError::NotFound`] for a purchase that is not
/// `buyer`'s; [`EverNowError::Upstream`] on storage failure.
pub async fn ask_money_back(
    tx: &mut PgConnection,
    scope: &MoneyScope,
    slot_id: &str,
    buyer: &str,
    wait: Duration,
) -> Result<core::result::Result<Value, pool::Refusal>> {
    let request = match pool::ask_money_back(tx, slot_id, buyer, wait).await? {
        Ok(request) => request,
        Err(refusal) => return Ok(Err(refusal)),
    };
    apply(
        tx,
        AUCTION.id,
        AUCTION.capabilities,
        scope,
        &request.effects,
    )
    .await?;
    Ok(Ok(request.answer))
}

/// Runs the decision of one request, and answers when to ask again if it cannot be taken yet.
///
/// # Errors
/// [`EverNowError::Money`] when the books refuse the refund; [`EverNowError::Upstream`] on storage
/// failure.
pub async fn decide_money_back(
    tx: &mut PgConnection,
    scope: &MoneyScope,
    slot_id: &str,
) -> Result<Option<OffsetDateTime>> {
    let (effects, ended) = match pool::decide_money_back(tx, slot_id).await? {
        pool::Decision::Returned { effects, ended } => (effects, ended),
        pool::Decision::Later(at) => return Ok(Some(at)),
        pool::Decision::Never => return Ok(None),
    };
    apply(tx, AUCTION.id, AUCTION.capabilities, scope, &effects).await?;
    if let Some(capture_ref) = ended {
        end_now(tx, &capture_ref).await?;
    }
    Ok(None)
}

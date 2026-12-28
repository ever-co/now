// SPDX-License-Identifier: Apache-2.0
//! Paying with a card the buyer saved before (Ever Pay).
//!
//! A signed-in buyer whose payer already holds an active card is not sent to a card page: the rail
//! prepares a checkout that card pays, and it stays a mere intention until the buyer presses Pay
//! on the sheet, the terms agreed. [`confirm`] is that press. It records it (from then on the
//! checkout is a commitment, the way a completed card page is) and reads the checkout back at the
//! rail at once, exactly as the sweep would: what it books is the rail's own answer, never the
//! request's.
//!
//! The press is the signed-in buyer's own: the checkout's read token AND the session's account
//! must match the checkout's, so neither a leaked token nor another account can spend the card.

use ever_now_core::Result;
use ever_now_payments_api::{InspectedStatus, RailRef};
use sqlx::PgPool;
use time::OffsetDateTime;

use crate::CheckoutDeps;
use crate::sessions::constant_time_eq;
use crate::store::{self, CheckoutRow};

/// Why a confirm was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmRefusal {
    /// No such checkout, a token that does not match, or another account's checkout: one answer,
    /// so the id space cannot be probed.
    NotFound,
    /// The checkout cannot be confirmed as it stands (`409`): it is paid on a card page, or it
    /// has no payment.
    Conflict(String),
}

/// Confirms a checkout a saved card pays, and books it when the rail says it can.
///
/// Answers the checkout as it stands afterwards. A checkout that is no longer open (booked by an
/// earlier press, closed, expired) is answered as it is, so a second press reads the first one's
/// outcome instead of failing.
///
/// # Errors
/// [`ever_now_core::EverNowError::Upstream`] on storage failure, or when the booking itself
/// fails as the sweep's would.
pub async fn confirm(
    pool: &PgPool,
    deps: &CheckoutDeps,
    checkout_id: &str,
    token: &str,
    account_id: &str,
    now: OffsetDateTime,
) -> Result<std::result::Result<CheckoutRow, ConfirmRefusal>> {
    let row = {
        let mut conn = pool.acquire().await.map_err(upstream)?;
        store::by_id(&mut conn, checkout_id).await?
    };
    let Some(row) = row else {
        return Ok(Err(ConfirmRefusal::NotFound));
    };
    if !constant_time_eq(row.public_token.as_bytes(), token.as_bytes())
        || row.account_id.as_deref() != Some(account_id)
    {
        return Ok(Err(ConfirmRefusal::NotFound));
    }
    if row.state != "pending" {
        return Ok(Ok(row));
    }
    let Some(payment) = row.rail_ref.clone() else {
        return Ok(Err(ConfirmRefusal::Conflict(
            "this checkout has no payment to confirm".to_owned(),
        )));
    };
    let reference = RailRef::new(deps.scope.rail.clone(), payment);
    let confirmed = {
        let mut conn = pool.acquire().await.map_err(upstream)?;
        deps.backend
            .confirm_saved_method(&mut conn, &reference, now)
            .await?
    };
    if !confirmed {
        return Ok(Err(ConfirmRefusal::Conflict(
            "this checkout is paid on the payment page, not with a saved card".to_owned(),
        )));
    }
    // The rail's answer for the press, before anything books: a card removed since the sheet
    // named it cannot pay. Then the checkout is voided at once (locally: it holds no money) and
    // the buyer is told to use another card, so nothing confirmed lingers to be booked later
    // beside the purchase they make instead.
    let rail = deps.backend.rail();
    let entity = &deps.scope.platform_entity;
    let inspected = rail
        .inspect(entity, &reference)
        .await
        .map_err(rail_failure)?;
    if inspected.status != InspectedStatus::Held {
        rail.void(entity, &reference).await.map_err(rail_failure)?;
        return Ok(Err(ConfirmRefusal::Conflict(
            "your saved card can no longer pay for this: use another card".to_owned(),
        )));
    }
    crate::sweep::read_back(pool, deps, &row, now).await?;
    let after = {
        let mut conn = pool.acquire().await.map_err(upstream)?;
        store::by_id(&mut conn, checkout_id).await?
    };
    Ok(Ok(after.unwrap_or(row)))
}

fn rail_failure(error: impl core::fmt::Display) -> ever_now_core::EverNowError {
    ever_now_core::EverNowError::Upstream {
        service: "rail".to_owned(),
        message: error.to_string(),
    }
}

fn upstream(error: impl core::fmt::Display) -> ever_now_core::EverNowError {
    ever_now_core::EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}

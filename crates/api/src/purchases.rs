// SPDX-License-Identifier: Apache-2.0
//! A buyer's hours: how a purchase of hours is being used, and the unused ones back (spec 039 FR-020,
//! FR-025).
//!
//! Both answers are the buyer's alone. A purchase that is somebody else's and one that does not exist
//! get the same `404`. `GET /v1/slots/{id}` says none of this: it takes no credential.

use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
};
use ever_now_core::{EverNowError, Result as CoreResult};
use ever_now_plugin_auction::{pool, store};
use sqlx::Acquire as _;
use time::{Duration, OffsetDateTime};

use crate::AppState;

type Refusal = (StatusCode, String);

/// How many minutes a money-back waits for the seller's last reports, and its range.
const WAIT_ENV: &str = "EVER_NOW_REFUND_REPORT_WAIT";
/// An hour (OP-039-6).
pub const DEFAULT_WAIT: Duration = Duration::hours(1);
/// The longest a deployment may make a buyer wait.
const LONGEST_WAIT_MINUTES: i64 = 24 * 60;

/// Reads the wait from the environment: whole minutes, a day at most.
///
/// # Errors
/// [`EverNowError::Invalid`] naming the key, for a value that is not a number or out of range.
pub fn wait_from_env() -> CoreResult<Duration> {
    wait_from(std::env::var(WAIT_ENV).ok().as_deref())
}

fn wait_from(value: Option<&str>) -> CoreResult<Duration> {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(DEFAULT_WAIT);
    };
    value
        .parse()
        .ok()
        .filter(|minutes| (0..=LONGEST_WAIT_MINUTES).contains(minutes))
        .map(Duration::minutes)
        .ok_or_else(|| {
            EverNowError::invalid(format!(
                "{WAIT_ENV}={value} is not a number of minutes from 0 to {LONGEST_WAIT_MINUTES}"
            ))
        })
}

fn unavailable<E: core::fmt::Display>(error: E) -> Refusal {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

fn not_yours() -> Refusal {
    (
        StatusCode::NOT_FOUND,
        "unknown_purchase: you bought nothing with that id".to_owned(),
    )
}

/// GET `/v1/my/purchases/{slot_id}/usage` — the hours of one purchase: bought, used each day, returned
/// and left, and whether the unused ones can go back.
///
/// # Errors
/// `401` without a credential; `404` for a purchase that is not the caller's; `422 not_a_pool` for one
/// block of time, which has no hours to count; `503` without a database.
pub async fn usage(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(slot_id): Path<String>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let account = crate::auth::request_account(&state, &headers)
        .await?
        .ok_or((StatusCode::UNAUTHORIZED, "no live session".to_owned()))?;
    let Some(db) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = db.acquire().await.map_err(unavailable)?;
    let buyer = store::buyer_of(&mut conn, &slot_id)
        .await
        .map_err(unavailable)?;
    if buyer.as_deref() != Some(account.id.as_str()) {
        return Err(not_yours());
    }
    pool::for_buyer(&mut conn, &slot_id, OffsetDateTime::now_utc())
        .await
        .map_err(unavailable)?
        .map(Json)
        .ok_or_else(|| {
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                "not_a_pool: this purchase is one block of time, so its hours are not counted"
                    .to_owned(),
            )
        })
}

/// POST `/v1/my/purchases/{slot_id}/money-back` — asks for the unused hours of a first purchase back,
/// within 30 days of it. `202`: the seller's last reports are waited for first, then what nobody used
/// is refunded with its share of the buyer fee.
///
/// # Errors
/// `401` without a session; `403` to an API key, which may not end its owner's purchase; `404` for a
/// purchase that is not the caller's; `422` with the rule that refuses it; `503` without a database.
pub async fn money_back(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(slot_id): Path<String>,
) -> Result<(StatusCode, Json<serde_json::Value>), Refusal> {
    let account = crate::auth::console_account(&state, &headers, "ask for your money back").await?;
    let Some(db) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = db.acquire().await.map_err(unavailable)?;
    let mut tx = conn.begin().await.map_err(unavailable)?;
    let answer = ever_now_checkout::usage::ask_money_back(
        &mut tx,
        &state.money_scope,
        &slot_id,
        &account.id,
        state.refund_report_wait,
    )
    .await
    .map_err(|error| match error {
        EverNowError::NotFound { .. } => not_yours(),
        other => unavailable(other),
    })?
    .map_err(|refusal| {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("{}: {}", refusal.code, refusal.sentence),
        )
    })?;
    tx.commit().await.map_err(unavailable)?;
    Ok((StatusCode::ACCEPTED, Json(answer)))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, reason = "a failed expect is the test failing")]

    use time::Duration;

    use super::{DEFAULT_WAIT, wait_from};

    #[test]
    fn the_wait_is_an_hour_or_what_the_deployment_says() {
        assert_eq!(wait_from(None).expect("none"), DEFAULT_WAIT);
        assert_eq!(wait_from(Some("  ")).expect("blank"), DEFAULT_WAIT);
        assert_eq!(wait_from(Some("0")).expect("none at all"), Duration::ZERO);
        assert_eq!(wait_from(Some("90")).expect("90"), Duration::minutes(90));
        for wrong in ["1h", "-1", "1441", "1.5"] {
            let refused = wait_from(Some(wrong)).expect_err(wrong).to_string();
            assert!(refused.contains("EVER_NOW_REFUND_REPORT_WAIT"), "{refused}");
        }
    }
}

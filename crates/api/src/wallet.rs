// SPDX-License-Identifier: Apache-2.0
//! The wallet's one HTTP lane: `GET /v1/my/wallet`.
//!
//! Session-derived like everything under `/v1/my` — "whose wallet" comes from the session and from
//! nowhere else, so there is no handle to guess and no wallet to enumerate.
//!
//! What this endpoint is NOT: a bank balance. Ever Now holds no stored value (D2). Every number is
//! read out of the ledger at request time, and `available_minor` is what a payout *could* move
//! once the rail exists — not money sitting in an account with Ever Now's name on it. Any surface
//! rendering this must keep that distinction; a "withdraw" control that implies money can leave
//! today would be describing a rail nobody has built.

use axum::{Json, extract::State, http::HeaderMap, http::StatusCode};
use ever_now_plugin_wallet::store::{self, WalletView};
use time::OffsetDateTime;

use crate::AppState;
use crate::auth::request_account;

fn service_unavailable<E: core::fmt::Display>(error: E) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

/// GET `/v1/my/wallet` — the session's own earnings, holds and D3 tier.
///
/// Requires a claimed handle for the same reason the profile editor does: earnings are recorded
/// against `seller:{handle}`, so an account without one has no wallet to read rather than an empty
/// one.
///
/// # Errors
/// `401` without a live session; `409` before a handle is claimed; `503` without a database or if
/// the ledger read fails.
pub async fn my_wallet(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<WalletView>, (StatusCode, String)> {
    let account = request_account(&state, &headers)
        .await?
        .ok_or((StatusCode::UNAUTHORIZED, "no live session".to_owned()))?;
    let Some(handle) = account.handle else {
        return Err((
            StatusCode::CONFLICT,
            "claim a handle first: earnings are recorded against now.ever.co/@<handle>".to_owned(),
        ));
    };
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };

    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    // The refusals, from the plugin that owns the gate, converted to the seller's NET by the fee
    // policy in force. Composed here rather than inside either plugin because `p_auction` is the
    // auction's alone (D21.1) and the wallet is derived from the ledger, which a refusal never
    // touches — so the API is the one place that can hold both facts at once.
    let mut refusals = frozen_refusals(&mut conn, &state, &handle).await?;
    let now = OffsetDateTime::now_utc();
    let mut later = waiting_trials(&mut conn, &handle, now).await?;
    used_hours(&mut conn, &handle, &mut refusals, &mut later).await?;
    let view = store::wallet_with(&mut conn, &handle, now, &refusals, &later)
        .await
        .map_err(service_unavailable)?;
    Ok(Json(view))
}

/// The seller's trials whose fee may still be held: it is paid out counting from the trial's start
/// (spec 040 FR-015), so every one that starts after the longest guard ago is handed in, and the
/// wallet applies the seller's own.
///
/// # Errors
/// `503` on storage failure.
async fn waiting_trials(
    conn: &mut sqlx::PgConnection,
    handle: &str,
    now: OffsetDateTime,
) -> Result<Vec<store::GuardedLater>, (StatusCode, String)> {
    let longest = time::Duration::hours(store::guard_hours(0));
    let trials = ever_now_plugin_auction::store::trials_starting_after(conn, handle, now - longest)
        .await
        .map_err(service_unavailable)?;
    Ok(trials
        .iter()
        .map(|trial| store::GuardedLater {
            amount_minor: trial.fee.minor(),
            settled_at: trial.settled_at,
            guard_from: trial.start_at,
        })
        .collect())
}

/// Adds what the seller was credited for used hours and has not been sent (spec 039): frozen with the
/// sale its buyer refused, and otherwise waiting a day longer than a sale paid out at once.
///
/// # Errors
/// `503` on storage failure.
async fn used_hours(
    conn: &mut sqlx::PgConnection,
    handle: &str,
    refusals: &mut Vec<store::Refusal>,
    later: &mut Vec<store::GuardedLater>,
) -> Result<(), (StatusCode, String)> {
    let waiting = ever_now_checkout::transfers::waiting_slices(conn, handle)
        .await
        .map_err(service_unavailable)?;
    for slice in waiting {
        if slice.disputed {
            refusals.push(store::Refusal {
                slot_id: slice.slot_id,
                net_minor: slice.net_minor,
                settled_at: slice.settled_at,
            });
        } else {
            later.push(store::GuardedLater {
                amount_minor: slice.net_minor,
                settled_at: slice.settled_at,
                guard_from: slice.guard_from,
            });
        }
    }
    Ok(())
}

/// The seller's frozen sales, as amounts the wallet can reconcile against its own figures.
///
/// # Why the net is READ from the ledger
///
/// `p_auction.slot` stores the winning bid and the buyer's charge; the seller was credited
/// neither. `map_settle` prices the seller fee from the seller's month at the moment of
/// settlement (D115), so no rate applied to the bid afterwards reproduces it: the freeze is the
/// credit that sale's settlement actually posted to `seller:{handle}`. Reading `charged_minor`, or
/// re-deriving with any one rate, would put a number on the panel the ledger never moved.
///
/// A sale whose settlement cannot be found by its capture (a row from before `capture_ref`, or
/// one written outside the applier) is frozen at the bid less the Pro fee: the largest net any
/// month could have produced, so the panel errs toward showing less as available, never more.
///
/// # Errors
/// `503` on storage failure or on arithmetic that cannot be performed.
async fn frozen_refusals(
    conn: &mut sqlx::PgConnection,
    state: &AppState,
    handle: &str,
) -> Result<Vec<store::Refusal>, (StatusCode, String)> {
    let frozen = ever_now_plugin_auction::store::frozen_by_refusal(conn, handle)
        .await
        .map_err(service_unavailable)?;
    let frozen = frozen
        .iter()
        .map(|sale| {
            (
                sale.slot_id.clone(),
                sale.capture_ref.clone(),
                sale.bid,
                sale.settled_at,
            )
        })
        .collect::<Vec<_>>();
    let mut out = Vec::with_capacity(frozen.len());
    for (slot_id, capture, bid, settled_at) in frozen {
        let posted = match capture {
            Some(capture) => ever_now_ledger::settled_credit_by_reference(
                &mut *conn,
                &format!("seller:{handle}"),
                &format!(
                    "{}:{capture}:",
                    ever_now_plugin_auction::MANIFEST.id.as_str()
                ),
            )
            .await
            .map_err(service_unavailable)?,
            None => None,
        };
        let net_minor = match posted {
            Some(net) => net,
            None => bid
                .checked_sub(
                    state
                        .money_scope
                        .fees
                        .seller
                        .pro_fee(bid)
                        .map_err(service_unavailable)?,
                )
                .map_err(service_unavailable)?
                .minor(),
        };
        out.push(store::Refusal {
            slot_id,
            net_minor,
            settled_at,
        });
    }
    Ok(out)
}

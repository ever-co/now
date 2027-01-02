// SPDX-License-Identifier: Apache-2.0
//! `POST` / `GET /v1/my/slots/{id}/relay` — D86 §2's channel between the two parties of a sale.
//!
//! # This module is the only place the two plugins meet
//!
//! The slot and its parties belong to `ever-now-plugin-auction`; the thread and its delivery
//! belong to `ever-now-plugin-notify`. D21.1 forbids either reaching into the other's schema, so
//! the resolution happens **here**, above both: this module reads the slot from the auction's own
//! store, resolves which side the caller is on, and hands the notify plugin a
//! [`relay::Party`] it can act on without knowing what a slot is.
//!
//! # The gate is `contact_exchanged_at`, the same column the address disclosure reads
//!
//! There is exactly one definition of "this sale has settled" in the product, and both the
//! seller's view of the buyer's email and the existence of a relay thread are derived from it.
//! Two definitions would eventually disagree, and the direction they would disagree in is a
//! channel to a stranger about a payment that never happened.
//!
//! # A caller who is not a party learns nothing
//!
//! An unknown slot and somebody else's slot get the identical `404`. A distinct "not yours" would
//! make slot ids probeable for existence, and a slot id is a join key to a buyer's account
//! (`crates/realtime/src/public.rs` records what that cost the first time).

use axum::{
    Json,
    extract::{Path, State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode},
};
use ever_now_plugin_notify::relay::{self, Party, Side};
use serde::Deserialize;
use sqlx::{PgConnection, Row as _};
use time::OffsetDateTime;

use crate::AppState;
use crate::auth::request_account;

/// A message, as posted.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MessageBody {
    /// The text.
    pub body: String,
}

fn service_unavailable<E: core::fmt::Display>(error: E) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

/// The slot's two parties, as this module needs them, straight from the auction's own store.
///
/// Reads the columns rather than `slots_for_*`: those are list queries keyed on one side, and the
/// question here is "who are BOTH sides of this one slot".
struct Sale {
    seller_handle: String,
    buyer_account: String,
    settled: bool,
    window: (OffsetDateTime, OffsetDateTime),
    pool_minutes: Option<i32>,
}

async fn sale(conn: &mut PgConnection, slot_id: &str) -> Result<Option<Sale>, sqlx::Error> {
    let row = sqlx::query(
        "SELECT s.seller, s.buyer, s.contact_exchanged_at, s.start_at, s.end_at, p.minutes_total
               FROM p_auction.slot s LEFT JOIN p_auction.pool p ON p.slot_id = s.id
              WHERE s.id = $1",
    )
    .bind(slot_id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(match row {
        Some(row) => Some(Sale {
            seller_handle: row.try_get("seller")?,
            buyer_account: row.try_get("buyer")?,
            settled: row
                .try_get::<Option<OffsetDateTime>, _>("contact_exchanged_at")?
                .is_some(),
            window: (row.try_get("start_at")?, row.try_get("end_at")?),
            pool_minutes: row.try_get("minutes_total")?,
        }),
        None => None,
    })
}

/// Resolves the caller's standing on a slot, or `None` when they are not one of its parties.
async fn party(
    conn: &mut PgConnection,
    slot_id: &str,
    account: &ever_now_auth::Account,
) -> Result<Option<Party>, (StatusCode, String)> {
    let Some(sale) = sale(conn, slot_id).await.map_err(service_unavailable)? else {
        return Ok(None);
    };
    // The seller side is a handle; the buyer side is an account id. Both are compared against the
    // SESSION's account, never against anything in the request.
    if account.handle.as_deref() == Some(sale.seller_handle.as_str()) {
        let buyer = ever_now_auth::account_by_id(conn, &sale.buyer_account)
            .await
            .map_err(service_unavailable)?;
        return Ok(Some(Party {
            slot_id: slot_id.to_owned(),
            account_id: account.id.clone(),
            side: Side::Seller,
            counterparty: buyer.map(|buyer| buyer.id),
            settled: sale.settled,
            window: sale.window,
            pool_minutes: sale.pool_minutes,
        }));
    }
    if account.id == sale.buyer_account {
        let seller = ever_now_auth::account_by_handle(conn, &sale.seller_handle)
            .await
            .map_err(service_unavailable)?;
        return Ok(Some(Party {
            slot_id: slot_id.to_owned(),
            account_id: account.id.clone(),
            side: Side::Buyer,
            counterparty: seller.map(|seller| seller.id),
            settled: sale.settled,
            window: sale.window,
            pool_minutes: sale.pool_minutes,
        }));
    }
    Ok(None)
}

/// GET `/v1/my/slots/{id}/relay` — the thread, for one of its parties.
///
/// # Errors
/// `503` without a database; `401` without a live session; `404` when the caller is not a party
/// to that slot (or it does not exist).
pub async fn read(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(slot_id): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let account = request_account(&state, &headers)
        .await?
        .ok_or((StatusCode::UNAUTHORIZED, "no live session".to_owned()))?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let Some(party) = party(&mut conn, &slot_id, &account).await? else {
        return Err((StatusCode::NOT_FOUND, "no such booking".to_owned()));
    };
    let messages = relay::read(&mut conn, &party)
        .await
        .map_err(service_unavailable)?;
    Ok(Json(serde_json::json!({
        "slot_id": slot_id,
        "you_are": party.side.token(),
        // Stated rather than implied: a page that showed an input box on an unsettled sale would
        // be promising a channel that refuses.
        "open": party.settled,
        "messages": messages,
    })))
}

/// POST `/v1/my/slots/{id}/relay` — one message into the thread.
///
/// # Errors
/// `503` without a database; `401` without a live session; `404` when the caller is not a party;
/// `422` for an empty or over-long body or an unsettled sale; `429` past the per-sender limit.
pub async fn post(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(slot_id): Path<String>,
    // Deferred, so the CALLER is judged before the body is — `auth::malformed_body` carries the
    // reason. The relay is a private channel between two parties to one sale; a stranger with no
    // session must not learn its wire shape from a validation error.
    body: Result<Json<MessageBody>, JsonRejection>,
) -> Result<(StatusCode, Json<serde_json::Value>), (StatusCode, String)> {
    let account = request_account(&state, &headers)
        .await?
        .ok_or((StatusCode::UNAUTHORIZED, "no live session".to_owned()))?;
    let Json(body) = body.map_err(|rejection| crate::auth::malformed_body(&rejection))?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let Some(party) = party(&mut conn, &slot_id, &account).await? else {
        return Err((StatusCode::NOT_FOUND, "no such booking".to_owned()));
    };
    let sent = relay::send(&mut conn, &party, &body.body, OffsetDateTime::now_utc())
        .await
        .map_err(service_unavailable)?;
    match sent {
        Ok(message) => Ok((
            StatusCode::CREATED,
            Json(serde_json::json!({ "message": message })),
        )),
        Err(refusal) => {
            let status = match refusal {
                relay::RelayRefusal::RateLimited => StatusCode::TOO_MANY_REQUESTS,
                _ => StatusCode::UNPROCESSABLE_ENTITY,
            };
            Err((status, refusal.message()))
        }
    }
}

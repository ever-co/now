// SPDX-License-Identifier: Apache-2.0
//! D115's fees, published: the schedule (`GET /v1/fees`), a signed-in account's month so far
//! (`GET /v1/my/fees`), and the Pro badge every board row and profile carries (FR-010, FR-011).
//!
//! The schedule is the one the money path prices with: the `fee_schedule` rows this process read
//! at boot into its [`ever_now_plugin_host::MoneyScope`]. A page renders its fee copy from here
//! rather than restating rates, so the pricing page and the charge cannot disagree.

use std::collections::{HashMap, HashSet};

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use ever_now_core::{EverNowError, FeeBand, month_start, previous_month_start};
use serde_json::json;
use time::OffsetDateTime;

use crate::AppState;
use crate::auth::request_account;

fn band(band: FeeBand) -> serde_json::Value {
    json!({
        "threshold_minor": band.threshold_minor,
        "starter_bps": band.starter_bps,
        "pro_bps": band.pro_bps,
    })
}

/// Which rate the NEXT dollar is charged at, for a month's volume so far.
const fn tier(band: FeeBand, volume_minor: i64) -> &'static str {
    if volume_minor >= band.threshold_minor {
        "pro"
    } else {
        "starter"
    }
}

/// GET `/v1/fees` — the fee schedule in force (D115).
///
/// Buyers pay `starter_bps` on top of the price on the first `threshold_minor` they buy in a
/// calendar month (UTC) and `pro_bps` above it; sellers the same shape, out of the price, on their
/// counted sales. The rate applies to the part of a price in each band and the fee rounds up once.
/// A rank claim carries no fee.
pub async fn fees(State(state): State<AppState>) -> Json<serde_json::Value> {
    let fees = state.money_scope.fees;
    Json(json!({
        "ruling": "D115",
        "currency": "USD",
        "period": "calendar_month_utc",
        "buyer": band(fees.buyer),
        "seller": band(fees.seller),
        "rank_claim_fee_bps": 0,
    }))
}

/// GET `/v1/my/fees` — this account's calendar month so far, and the tier each side is in.
///
/// `buyer.month_to_date_minor` is what the buy panel prices a signed-in buyer's next purchase
/// from, so "You'll be charged" is their actual figure. `seller` is present for an account with a
/// handle: its counted sales this month and `pro`, the badge (last month's counted sales over the
/// threshold).
///
/// # Errors
/// `401` without a session; `503` without a database or on storage failure.
pub async fn my_fees(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let account = request_account(&state, &headers)
        .await?
        .ok_or((StatusCode::UNAUTHORIZED, "no live session".to_owned()))?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(unavailable)?;
    let fees = state.money_scope.fees;
    let now = OffsetDateTime::now_utc();
    let since = month_start(now);
    let bought = ever_now_plugin_auction::store::buyer_volume_since(&mut conn, &account.id, since)
        .await
        .map_err(unavailable)?;
    let mut body = json!({
        "month_start": since.date().to_string(),
        "buyer": {
            "month_to_date_minor": bought,
            "tier": tier(fees.buyer, bought),
        },
        "seller": null,
    });
    if let Some(handle) = account.handle {
        let sold = ever_now_plugin_host::seller_month_volume(
            &mut conn,
            state.money_scope.linkage.as_deref(),
            &handle,
            since,
        )
        .await
        .map_err(unavailable)?;
        let pro = pro_sellers(&mut conn, &state, std::slice::from_ref(&handle), now)
            .await
            .map_err(unavailable)?
            .contains(&handle);
        body["seller"] = json!({
            "month_to_date_minor": sold,
            "tier": tier(fees.seller, sold),
            "pro": pro,
        });
    }
    Ok(Json(body))
}

/// The sellers among `sellers` (handles) who are Pro at `at`: counted sales in the calendar month
/// BEFORE `at`'s over the seller threshold (D115, FR-010; exactly the threshold is not Pro).
///
/// Counted means FR-041's partition, as on the boards: a sale to one of the seller's own linked
/// accounts does not count. `at` is the board's own day for a closed board, so a frozen board's
/// badges stay as they were that day (FR-040).
///
/// # Errors
/// Storage failure, from the ledger or the rail's linkage read.
pub(crate) async fn pro_sellers(
    conn: &mut sqlx::PgConnection,
    state: &AppState,
    sellers: &[String],
    at: OffsetDateTime,
) -> Result<HashSet<String>, EverNowError> {
    if sellers.is_empty() {
        return Ok(HashSet::new());
    }
    let keys: Vec<String> = sellers.iter().map(|s| format!("seller:{s}")).collect();
    let rows = ever_now_ledger::settled_gross_by_payer(
        conn,
        &keys,
        previous_month_start(at),
        Some(month_start(at)),
    )
    .await?;
    if rows.is_empty() {
        return Ok(HashSet::new());
    }
    let linked: HashSet<(String, String)> = match state.checkout.as_ref() {
        Some(deps) if deps.backend.linkage_ready() => {
            let buyers: Vec<String> = rows
                .iter()
                .filter_map(|(_, buyer, _)| buyer.clone())
                .collect::<HashSet<_>>()
                .into_iter()
                .collect();
            let earners: Vec<String> = rows
                .iter()
                .filter_map(|(key, _, _)| key.strip_prefix("seller:").map(str::to_owned))
                .collect::<HashSet<_>>()
                .into_iter()
                .collect();
            if buyers.is_empty() {
                HashSet::new()
            } else {
                deps.backend
                    .linked_parties(conn, &deps.scope.platform_entity, &earners, &buyers)
                    .await?
            }
        }
        _ => HashSet::new(),
    };
    let mut gross: HashMap<String, i64> = HashMap::new();
    for (key, buyer, minor) in rows {
        let Some(seller) = key.strip_prefix("seller:") else {
            continue;
        };
        if let Some(buyer) = &buyer
            && linked.contains(&(seller.to_owned(), buyer.clone()))
        {
            continue;
        }
        *gross.entry(seller.to_owned()).or_default() += minor;
    }
    let band = state.money_scope.fees.seller;
    Ok(gross
        .into_iter()
        .filter(|(_, minor)| band.is_pro(*minor))
        .map(|(seller, _)| seller)
        .collect())
}

fn unavailable(error: impl std::fmt::Display) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

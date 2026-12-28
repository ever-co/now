// SPDX-License-Identifier: Apache-2.0
//! `GET /v1/my/slots/{id}/meter` — the live meter's one input (Ever Pay spec 008 US3).
//!
//! On the Ever Pay rail a running slot is an Ever Pay flow, and Ever Pay hands out a **sync**: what
//! is settled through an instant, the exact rate, and the instant the engine will stop.
//! The page ticks from it locally — no stream of ticks exists, by design — and asks again when the
//! state can have changed. This route returns that sync to the slot's two parties and to nobody
//! else.
//!
//! It names no sum of its own: the number a page shows is computed from Ever Pay's own facts with
//! Ever Pay's own arithmetic (`apps/web/src/dashboard/meter.ts`), so the meter and the statement
//! never disagree about anything but the sub-cent residue the meter drops.

use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
};
use sqlx::Row;

use crate::AppState;
use crate::auth::request_account;

fn service_unavailable<E: core::fmt::Display>(error: E) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

/// GET `/v1/my/slots/{id}/meter` — `{slot_id, you_are, sync}` for one of the slot's parties.
///
/// `sync` is `null` while no flow pays for the slot (before the sale's capture reached Ever Pay).
///
/// # Errors
/// `401` without a live session; `404` when the caller is not a party to the slot, or this
/// deployment's rail is not Ever Pay (there is no meter to read); `502` when Ever Pay cannot be
/// reached; `503` without a database.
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
    let row = {
        let mut conn = pool.acquire().await.map_err(service_unavailable)?;
        sqlx::query("SELECT seller, buyer FROM p_auction.slot WHERE id = $1")
            .bind(&slot_id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(service_unavailable)?
    };
    let Some(row) = row else {
        return Err((StatusCode::NOT_FOUND, "no such booking".to_owned()));
    };
    let seller: String = row.try_get("seller").map_err(service_unavailable)?;
    let buyer: String = row.try_get("buyer").map_err(service_unavailable)?;
    // Both sides are compared against the SESSION's account, never against the request.
    let you_are = if account.handle.as_deref() == Some(seller.as_str()) {
        "seller"
    } else if account.id == buyer {
        "buyer"
    } else {
        return Err((StatusCode::NOT_FOUND, "no such booking".to_owned()));
    };
    let on_ever_pay = state
        .checkout
        .as_ref()
        .is_some_and(|deps| deps.scope.rail.as_str() == "ever-pay");
    if !on_ever_pay {
        return Err((
            StatusCode::NOT_FOUND,
            "this deployment's payment rail has no live meter".to_owned(),
        ));
    }
    let flow = sync_for(pool, &slot_id).await?;
    let sync = flow.as_ref().map(|f| f["sync"].clone());
    let scale = flow.as_ref().and_then(|f| side_scale(f, you_are));
    Ok(Json(serde_json::json!({
        "slot_id": slot_id,
        "you_are": you_are,
        "sync": sync,
        "scale": scale,
    })))
}

/// What turns "earned at the slot's rate" into the number this side is owed or owes, as an exact
/// fraction `{num, den}`: the seller's earnings net of the seller fee (`(rate − application) /
/// rate`), the buyer's spend with the buyer fee (`(rate + surcharge) / rate`). From the flow's own
/// exact rates, so the page multiplies and never divides money by a percentage.
fn side_scale(flow: &serde_json::Value, side: &str) -> Option<serde_json::Value> {
    let exact = |v: &serde_json::Value| -> Option<(i128, i128)> {
        let num = v.get("num")?.as_str()?.parse::<i128>().ok()?;
        let den = v.get("den")?.as_str()?.parse::<i128>().ok()?;
        (den > 0).then_some((num, den))
    };
    let (r_num, r_den) = exact(&flow["rate"])?;
    if r_num <= 0 {
        return None;
    }
    let leg = if side == "seller" {
        "application"
    } else {
        "surcharge"
    };
    let (f_num, f_den) = exact(&flow["fees"][leg]["rate_exact"]).unwrap_or((0, 1));
    // rate ± fee over rate, both as num/den: (r_num·f_den ± f_num·r_den) / (r_num·f_den)
    let cross = f_num.checked_mul(r_den)?;
    let base = r_num.checked_mul(f_den)?;
    let num = if side == "seller" {
        base.checked_sub(cross)?
    } else {
        base.checked_add(cross)?
    };
    Some(serde_json::json!({ "num": num.to_string(), "den": base.to_string() }))
}

#[cfg(feature = "ever-pay")]
async fn sync_for(
    pool: &sqlx::PgPool,
    slot_id: &str,
) -> Result<Option<serde_json::Value>, (StatusCode, String)> {
    ever_now_checkout::ever_pay::slot_sync(pool, slot_id)
        .await
        .map_err(|error| (StatusCode::BAD_GATEWAY, error.to_string()))
}

#[cfg(not(feature = "ever-pay"))]
#[expect(
    clippy::unused_async,
    reason = "the same signature as the feature's arm, so the handler reads one way"
)]
async fn sync_for(
    _pool: &sqlx::PgPool,
    _slot_id: &str,
) -> Result<Option<serde_json::Value>, (StatusCode, String)> {
    Err((
        StatusCode::NOT_FOUND,
        "this build has no Ever Pay rail".to_owned(),
    ))
}

#[cfg(test)]
mod tests {
    use super::side_scale;
    use serde_json::json;

    /// A $120/h slot with a $12/h seller fee and a $6/h buyer fee: the seller is shown 9/10 of
    /// what accrues, the buyer 21/20 — exact fractions, never a percentage.
    #[test]
    fn each_side_is_scaled_by_its_own_fee_leg() {
        let flow = json!({
            "rate": { "num": "10", "den": "300" },
            "fees": {
                "application": { "rate_exact": { "num": "1", "den": "300" } },
                "surcharge": { "rate_exact": { "num": "1", "den": "600" } },
            },
        });
        let seller = side_scale(&flow, "seller").unwrap();
        let buyer = side_scale(&flow, "buyer").unwrap();
        // Exact: num/den == p/q ⇔ num·q == p·den.
        let is = |v: &serde_json::Value, p: i128, q: i128| {
            let num: i128 = v["num"].as_str().unwrap().parse().unwrap();
            let den: i128 = v["den"].as_str().unwrap().parse().unwrap();
            num * q == p * den
        };
        assert!(is(&seller, 9, 10), "{seller}");
        assert!(is(&buyer, 21, 20), "{buyer}");
        // No fee leg: the scale is one.
        let bare = json!({ "rate": { "num": "10", "den": "300" }, "fees": {} });
        assert!(is(&side_scale(&bare, "seller").unwrap(), 1, 1));
    }
}

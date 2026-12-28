// SPDX-License-Identifier: Apache-2.0
//! The public activity feed: the last things that actually happened, newest first.
//!
//! # Why two sources, merged here
//!
//! Doc 06 §8.1 block 7 puts rank claims and time sales in ONE feed on purpose — "the feed is
//! where cold visitors first learn time actually sells". Those two facts have two owners (the
//! ranks plugin and the auction plugin) and plugins never read each other's tables (T4: no
//! sibling edges), so the merge happens here, in the composition root, exactly as the board's
//! three columns are composed in `boards.rs`.
//!
//! # What the feed may say
//!
//! Only what the database can prove, and only about people who are public anyway:
//!
//! - **No buyer is ever named.** Buying time is not a public act on Ever Now; selling it is. The
//!   auction plugin's [`SaleEvent`](ever_now_plugin_auction::store::SaleEvent) has no buyer field
//!   at all, so this cannot leak one by accident.
//! - **No rank number on a claim item.** A claim row records what was paid, never the position it
//!   bought; the rank it holds *now* is a different fact from the rank it bought *then*, and
//!   printing today's number under yesterday's timestamp is the kind of small lie the "every
//!   number is a receipt" rule exists to forbid.
//! - **Absolute timestamps only.** Items carry RFC3339; "4 min ago" is computed where there is a
//!   live clock — in the browser — because a relative label baked into cached HTML starts ageing
//!   the moment it is written.

use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
};
use ever_now_plugin_auction::store::recent_sales;
use ever_now_plugin_ranks::recent_claims;
use serde::Deserialize;

use crate::AppState;
use time::OffsetDateTime;

/// How many items a caller may ask for. The home page renders 10; the cap
/// exists because this is an unauthenticated endpoint and `limit` is the one number a stranger
/// controls.
const MAX_ITEMS: i64 = 50;

/// Activity-feed query parameters.
#[derive(Debug, Deserialize)]
pub struct ActivityQuery {
    /// How many items (default 10, capped at 50).
    #[serde(default = "default_limit")]
    pub limit: i64,
}

fn default_limit() -> i64 {
    10
}

fn service_unavailable<E: core::fmt::Display>(error: E) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

/// GET `/v1/activity` — the merged public feed, newest first.
///
/// Both sources are asked for the full `limit` and the merge keeps the newest `limit` overall:
/// asking each for half would silently drop real activity whenever one side was busier than the
/// other, which is precisely the day the feed matters most.
///
/// # Errors
/// `503` without a database.
pub async fn feed(
    State(state): State<AppState>,
    Query(query): Query<ActivityQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let limit = query.limit.clamp(1, MAX_ITEMS);
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;

    let claims = recent_claims(&mut conn, limit)
        .await
        .map_err(service_unavailable)?;
    let sales = recent_sales(&mut conn, limit)
        .await
        .map_err(service_unavailable)?;

    // Each item carries the INSTANT it happened beside the value that will be sent. The sort is
    // on the instant; only the value is serialized.
    let mut items: Vec<(OffsetDateTime, serde_json::Value)> =
        Vec::with_capacity(claims.len() + sales.len());
    items.extend(claims.into_iter().map(|claim| {
        (
            claim.at_utc,
            serde_json::json!({
                "kind": "rank.claimed",
                "seller": claim.seller,
                "tag": claim.tag,
                "locale": claim.locale,
                "market": claim.market,
                "amount_minor": claim.amount_minor,
                "currency": claim.currency,
                "at": claim.at,
            }),
        )
    }));
    items.extend(sales.into_iter().map(|sale| {
        (
            sale.at_utc,
            serde_json::json!({
                "kind": "time.sold",
                "seller": sale.seller,
                "amount_minor": sale.amount_minor,
                "currency": sale.currency,
                "at": sale.at,
            }),
        )
    }));

    // Sorted on the INSTANT, never on the formatted string.
    //
    // RFC3339 out of Postgres looks like a string that sorts chronologically, and is not one.
    // `time`'s RFC3339 trims trailing zeros, so it is NOT fixed width: "…:35.083892Z" and
    // "…:35.08389Z" are the same instant to five digits, the second is the earlier one, and
    // lexically it sorts HIGHER because 'Z' (0x5A) outranks any digit.
    //
    // The truncate below is what would make a string sort a defect rather than a blemish. Both sources are asked
    // for the full limit precisely so the merge can keep the newest overall — so an inverted pair
    // at the boundary does not merely swap two rows, it DROPS an item that belongs in the feed and
    // keeps an older one instead. Nothing on the page would look wrong.
    //
    // `sort_by` (stable) still keeps a claim and a sale sharing an instant in push order, so the
    // same request twice gives the same answer.
    items.sort_by_key(|(at, _)| core::cmp::Reverse(*at));
    items.truncate(usize::try_from(limit).unwrap_or(0));

    let events: Vec<serde_json::Value> = items.into_iter().map(|(_, item)| item).collect();
    Ok(Json(serde_json::json!({ "events": events })))
}

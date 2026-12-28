// SPDX-License-Identifier: Apache-2.0
//! `GET /v1/my/settings` — the seller's governed settings matrix (spec 017 US3).
//!
//! The projection itself lives in the auction plugin (`settings::settings`), which owns the
//! listing and the round it reads. What this module adds is the two things only the composition
//! root can say: **whose** matrix it is (the session's, never a path) and **which** floor is in
//! force (`MinimumSale`, the same value both floor writers in `market` enforce — one number, read
//! in one place, so the page cannot grey rungs against a different floor from the one that refuses
//! the save).
//!
//! It is `private, no-store` for the same reason the dashboard is: this payload names a handle,
//! a price and an auction state, and a shared cache that kept it would serve one seller's terms
//! to another (spec 017 FR-004).

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::IntoResponse,
};
use ever_now_core::{MinimumSale, SellerKind};
use ever_now_plugin_auction::{settings::settings as matrix, store};
use ever_now_plugin_profiles::store as store_profiles;
use sqlx::Acquire as _;

use crate::AppState;
use crate::auth::request_account;

fn service_unavailable<E: core::fmt::Display>(error: E) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

/// The floor every rung is measured against and every save is refused under.
///
/// One function, called by this module and by both floor writers in `market`, because a page that
/// greyed rungs against $5 while the writer enforced $10 would be a settings screen that lies
/// twice — once by offering a rung the save refuses, once by greying one the save allows.
///
/// It forwards to the auction plugin's lookup rather than naming the value itself: the worker's
/// close path, which spends a pending floor reset, cannot reach this crate, and a second lookup
/// there is how the boundary would come to hold a different minimum from the route that refused.
#[must_use]
pub fn minimum_sale() -> MinimumSale {
    ever_now_plugin_auction::floor::minimum_sale()
}

/// GET `/v1/my/settings` — the governed matrix for the signed-in seller.
///
/// # Errors
/// `503` without a database; `401` without a live session; `409` before a handle is claimed —
/// settings are settings *for a listing*, and a listing lives at a handle.
pub async fn my_settings(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<axum::response::Response, (StatusCode, String)> {
    let account = request_account(&state, &headers)
        .await?
        // One refusal for every credential-free shape. It names no handle: an unauthenticated
        // caller learns nothing about who exists from a refusal.
        .ok_or((StatusCode::UNAUTHORIZED, "no live session".to_owned()))?;
    let Some(handle) = account.handle else {
        return Err((
            StatusCode::CONFLICT,
            "claim a handle first: your settings govern the time you sell at now.ever.co/@<handle>"
                .to_owned(),
        ));
    };
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };

    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    // One transaction for the listing and its round, because the two are read as one fact: a
    // listing read before a round opened, paired with a round read after, would produce a matrix
    // that says "listed, not auctioned" while showing locked fields.
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let listing = store::lock_listing(&mut tx, &handle)
        .await
        .map_err(service_unavailable)?;
    let round = match listing.as_ref() {
        Some(listing) => store::open_round(&mut tx, listing)
            .await
            .map_err(service_unavailable)?,
        None => None,
    };
    tx.commit().await.map_err(service_unavailable)?;

    // Which ladder to render (D50 §1: kind drives PRESETS). The kind lives on the profile, so
    // this is the composition root's job — the auction plugin must not reach into the profiles
    // plugin to find out who it is describing. A seller with no profile row yet reads as `human`,
    // the narrower ladder, so an unsaved profile can never open the agent-only rung.
    //
    // Read AFTER the listing transaction commits, on the SAME connection: the kind is not part
    // of the listing/round fact this page must not split, and holding the row lock across a
    // second query for a display-only string would widen the lock for nothing. Reusing `conn`
    // rather than acquiring a second one keeps this endpoint at one connection, which is what
    // every other read here does.
    let kind = store_profiles::profile(&mut conn, &handle)
        .await
        .map_err(service_unavailable)?
        .map_or(SellerKind::Human, |(card, _)| {
            SellerKind::from_profile_kind(&card.kind)
        });

    let body = matrix(
        &handle,
        kind,
        listing.as_ref(),
        round.as_ref(),
        minimum_sale(),
    );
    Ok((
        StatusCode::OK,
        [
            (header::CACHE_CONTROL, "private, no-store"),
            (header::VARY, "Cookie"),
        ],
        Json(body),
    )
        .into_response())
}

// SPDX-License-Identifier: Apache-2.0
//! `POST /v1/webhooks/stripe` — the authority (D83 §3).
//!
//! The browser's return says nothing. What mints an account and books a purchase is a **verified**
//! notification from the rail, and even then only after the handler goes and READS the payment at
//! the rail: the delivery is a hint to go and look, never a fact to believe. A forged body cannot
//! pass the signature; a replayed real body cannot pass the delivery guard; a body that names a
//! payment whose status it lies about cannot pass the read-back.
//!
//! # Two endpoints, because there are two secrets
//!
//! Stripe signs platform events and connected-account events with **different** endpoint secrets.
//! One route that tried both secrets in turn would turn "wrong secret" into a silent success path
//! — the exact shape of bug a verifier exists to prevent. So the audience is part of the route,
//! and each route verifies with one secret only.
//!
//! # Reachability
//!
//! Stripe must be pointed at the **API** origin. The web proxy whitelists request headers and
//! would drop `Stripe-Signature`, so a mis-pointed endpoint fails loudly at verification rather
//! than silently at parsing — which is the failure mode we want, because it is the one somebody
//! notices.

use axum::{
    Json,
    body::Bytes,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
};
use ever_now_checkout::notifications::{self, Delivery};
use ever_now_core::PlatformEntity;
use ever_now_payments_api::NotificationAudience;
use time::OffsetDateTime;

use crate::AppState;

/// The largest delivery this route will read.
///
/// Stripe events are well under 64 KB. The cap exists so an unauthenticated route cannot be made
/// to buffer arbitrary memory — the body must be read in full before it can be verified, because
/// the signature is over the RAW bytes, so "verify first, then read" is not available here.
const MAX_BODY: usize = 256 * 1024;

/// Header names lower-cased, as the verifier wants them.
fn header_pairs(headers: &HeaderMap) -> Vec<(String, String)> {
    headers
        .iter()
        .filter_map(|(name, value)| {
            value
                .to_str()
                .ok()
                .map(|value| (name.as_str().to_ascii_lowercase(), value.to_owned()))
        })
        .collect()
}

/// Receives one delivery for `entity` on `audience`.
async fn receive(
    state: &AppState,
    entity: &PlatformEntity,
    audience: NotificationAudience,
    headers: &HeaderMap,
    body: &Bytes,
) -> Result<(StatusCode, Json<serde_json::Value>), (StatusCode, String)> {
    if body.len() > MAX_BODY {
        return Err((
            StatusCode::PAYLOAD_TOO_LARGE,
            "that is larger than any event this rail sends".to_owned(),
        ));
    }
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let Some(deps) = state.checkout.as_ref() else {
        // No checkout rail means nothing here could have prepared a payment, so there is nothing
        // this delivery could be about. `503` and not `404`: the endpoint exists, this deployment
        // just cannot serve it, and Stripe should retry rather than give up.
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "this deployment has no checkout rail".to_owned(),
        ));
    };
    let pairs = header_pairs(headers);
    let answer = notifications::receive(
        pool,
        deps,
        Delivery {
            entity,
            audience,
            headers: &pairs,
            body,
        },
        OffsetDateTime::now_utc(),
    )
    .await;
    // `receive` is infallible by design: a webhook endpoint must always answer something, and a
    // storage failure is answered `500` from inside it so the rail retries rather than being left
    // to guess from a dropped connection.
    let status = StatusCode::from_u16(answer.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    Ok((status, Json(answer.body)))
}

/// The entity a route without one in its path belongs to: the deployment's own.
fn default_entity(state: &AppState) -> PlatformEntity {
    state.money_scope.platform_entity.clone()
}

/// The Stripe routes answer only a rail that is not Ever Pay.
///
/// Every route verifies with the rail in force, so under `EVER_NOW_RAIL=ever-pay` a delivery Ever Pay
/// signed would verify on `/v1/webhooks/stripe` too — a second door for one secret, and a
/// delivery acted on as though Stripe had sent it. `404`, the same answer the Ever Pay route gives
/// under another rail.
fn refuse_ever_pay(state: &AppState) -> Result<(), (StatusCode, String)> {
    let ever_pay = state
        .checkout
        .as_ref()
        .is_some_and(|deps| deps.scope.rail.as_str() == "ever-pay");
    if ever_pay {
        return Err((
            StatusCode::NOT_FOUND,
            "this deployment's payment rail is ever-pay: Stripe deliveries are not accepted here"
                .to_owned(),
        ));
    }
    Ok(())
}

/// POST `/v1/webhooks/stripe` — platform events for the default entity.
///
/// # Errors
/// `400` when the signature does not verify; `409` when another handler holds the delivery;
/// `413` for an oversized body; `503` without a database or a checkout rail.
pub async fn platform(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<(StatusCode, Json<serde_json::Value>), (StatusCode, String)> {
    refuse_ever_pay(&state)?;
    let entity = default_entity(&state);
    receive(
        &state,
        &entity,
        NotificationAudience::Platform,
        &headers,
        &body,
    )
    .await
}

/// POST `/v1/webhooks/stripe/connect` — payee events for the default entity.
///
/// # Errors
/// As [`platform`].
pub async fn payees(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<(StatusCode, Json<serde_json::Value>), (StatusCode, String)> {
    refuse_ever_pay(&state)?;
    let entity = default_entity(&state);
    receive(
        &state,
        &entity,
        NotificationAudience::Payees,
        &headers,
        &body,
    )
    .await
}

/// POST `/v1/webhooks/stripe/entity/{entity}` — platform events for a named entity (D66).
///
/// The segment is `entity/{entity}` rather than a bare `{entity}` so it can never collide with
/// `connect`: with a bare capture, an endpoint mis-configured as `/v1/webhooks/stripe/connect`
/// would be read as "the entity named connect" and verified with the wrong secret.
///
/// # Errors
/// As [`platform`], plus `404` for an entity this deployment does not serve.
pub async fn platform_for(
    State(state): State<AppState>,
    Path(entity): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<(StatusCode, Json<serde_json::Value>), (StatusCode, String)> {
    refuse_ever_pay(&state)?;
    let entity =
        PlatformEntity::new(&entity).map_err(|error| (StatusCode::NOT_FOUND, error.to_string()))?;
    receive(
        &state,
        &entity,
        NotificationAudience::Platform,
        &headers,
        &body,
    )
    .await
}

/// POST `/v1/webhooks/stripe/entity/{entity}/connect` — payee events for a named entity (D66).
///
/// # Errors
/// As [`platform_for`].
pub async fn payees_for(
    State(state): State<AppState>,
    Path(entity): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<(StatusCode, Json<serde_json::Value>), (StatusCode, String)> {
    refuse_ever_pay(&state)?;
    let entity =
        PlatformEntity::new(&entity).map_err(|error| (StatusCode::NOT_FOUND, error.to_string()))?;
    receive(
        &state,
        &entity,
        NotificationAudience::Payees,
        &headers,
        &body,
    )
    .await
}

/// POST `/v1/webhooks/ever-pay` — Ever Pay's deliveries for the default entity (Ever Pay spec 008).
///
/// Ever Pay signs every delivery with ONE endpoint secret (`Ever-Pay-Signature`), about payers and
/// payees alike, so there is one route and no audience in the path. It answers only when the rail
/// in force IS Ever Pay: under another rail the composed verifier is that rail's, and an Ever Pay
/// body handed to it would be refused for the wrong reason — `404` says the true one.
///
/// Point Ever Pay's webhook endpoint at the **API** origin, as with Stripe: the web proxy keeps a
/// whitelist of request headers and would drop the signature.
///
/// # Errors
/// As [`platform`], plus `404` when this deployment's rail is not Ever Pay.
pub async fn ever_pay(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<(StatusCode, Json<serde_json::Value>), (StatusCode, String)> {
    let rail_is_ever_pay = state
        .checkout
        .as_ref()
        .is_some_and(|deps| deps.scope.rail.as_str() == "ever-pay");
    if !rail_is_ever_pay {
        return Err((
            StatusCode::NOT_FOUND,
            "this deployment's payment rail is not ever-pay".to_owned(),
        ));
    }
    let entity = default_entity(&state);
    receive(
        &state,
        &entity,
        NotificationAudience::Platform,
        &headers,
        &body,
    )
    .await
}

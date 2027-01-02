// SPDX-License-Identifier: Apache-2.0
//! `/v1/my/keys` — the operator's credential desk (D4, D96 §2).
//!
//! # The one rule this module exists to hold
//!
//! **Issuing, listing, revoking and re-capping a key requires a signed-in person.** Every write
//! here refuses an API key with `403 console_only`, and so do the four other routes that could
//! widen a credential's reach: the profile save (which declares the seller kind), the avatar, the
//! link verification and payout onboarding. Doc 07 §2.5 calls that the design's most important
//! safety asymmetry, and it is enforced in one place —
//! [`crate::auth::refuse_key`] — rather than by a permission vocabulary that could drift.
//!
//! There is exactly one read here a key may perform, and it is the reason the read exists:
//! `GET /v1/my/keys/spend` tells an agent what budget it has left. Withholding that would mean an
//! agent could only discover its cap by hitting it, which turns a spending limit into a source of
//! failed purchases rather than a thing that can be planned around. Seeing a cap is not widening
//! it, so the asymmetry is intact.
//!
//! # Why the caps are required on the request body
//!
//! D96 §2: *"Agent credentials are not issued until the Operator explicitly sets a per-Bid maximum
//! and a per-day maximum… The form may suggest values; it may not pre-fill them into a submittable
//! state."* [`IssueBody`] therefore takes both as **non-`Option`** fields under
//! `deny_unknown_fields`: a POST that omits either is a `422` from serde, which is the ruling
//! expressed in a type rather than in a validation somebody can forget to call.
//!
//! That `422` is reached only by a caller who is ALLOWED to be here. If serde's refusal ran first,
//! in Axum's extractor phase, a key attempting to issue itself a wider key would be told its field
//! names were wrong rather than that it had no business on the route at all — the asymmetry above,
//! decided by a body. See [`issue`] and [`crate::auth::DeferredJson`].

use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
};
use ever_now_auth::keys::{
    self, ApiKeySummary, KeyCaps, KeySpend, SPEND_WINDOW, issue_api_key, list_api_keys,
    revoke_api_key,
};
use serde::Deserialize;
use sqlx::Acquire as _;
use time::OffsetDateTime;

use crate::AppState;
use crate::auth::{Actor, refuse_key, request_actor};

fn service_unavailable<E: core::fmt::Display>(error: E) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

/// A new key, as the console posts it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IssueBody {
    /// The operator's own label — `atlas-prod`, `booking-agent`. 1–60 characters.
    pub name: String,
    /// The most one purchase made with this key may be, in minor units. **Required** (D96 §2).
    pub per_bid_max_minor: i64,
    /// The most this key may spend in a rolling 24 hours. **Required** (D96 §2).
    pub per_day_max_minor: i64,
    /// D4's optional third control: above this, the key is refused and a person has to act.
    #[serde(default)]
    pub approval_threshold_minor: Option<i64>,
    /// The currency the caps are set in. Defaults to USD, like every other money field here.
    #[serde(default)]
    pub currency: Option<String>,
}

/// The actor behind a console request, refused if it is a key.
async fn console_actor(
    state: &AppState,
    headers: &HeaderMap,
    action: &str,
) -> Result<Actor, (StatusCode, String)> {
    let actor = request_actor(state, headers).await?.ok_or((
        StatusCode::UNAUTHORIZED,
        "sign in to manage API keys".to_owned(),
    ))?;
    if let Some(refusal) = refuse_key(&actor, action) {
        return Err(refusal);
    }
    Ok(actor)
}

/// One key, as the console renders it. The raw value is never in here.
fn summary_json(summary: &ApiKeySummary) -> serde_json::Value {
    serde_json::json!({
        "id": summary.id,
        "name": summary.name,
        "prefix": summary.prefix,
        "per_bid_max_minor": summary.caps.per_bid_max_minor,
        "per_day_max_minor": summary.caps.per_day_max_minor,
        "approval_threshold_minor": summary.caps.approval_threshold_minor,
        "currency": summary.caps.currency,
        "created_at": summary.created_at.format(&time::format_description::well_known::Rfc3339).ok(),
        "last_used_at": summary
            .last_used_at
            .and_then(|at| at.format(&time::format_description::well_known::Rfc3339).ok()),
        "revoked_at": summary
            .revoked_at
            .and_then(|at| at.format(&time::format_description::well_known::Rfc3339).ok()),
    })
}

/// One key of the list, with what it has spent.
fn listed_json(summary: &ApiKeySummary, spend: KeySpend) -> serde_json::Value {
    let mut payload = summary_json(summary);
    if let Some(object) = payload.as_object_mut() {
        object.insert("spent_minor".to_owned(), spend.window_minor.into());
        object.insert("spent_total_minor".to_owned(), spend.total_minor.into());
    }
    payload
}

/// GET `/v1/my/keys` — every key this account holds, newest first, revoked ones included.
///
/// Revoked keys are listed rather than hidden: a key an operator turned off is history they read,
/// and its spend rows are still the record of what their agent did before they turned it off.
///
/// # Errors
/// `401` without a credential; `403` to a key; `503` without a database.
pub async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let actor = console_actor(&state, &headers, "list API keys").await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let keys = list_api_keys(&mut conn, &actor.account.id)
        .await
        .map_err(service_unavailable)?;
    let spends = keys::spend_by_key(&mut conn, &actor.account.id, OffsetDateTime::now_utc())
        .await
        .map_err(service_unavailable)?;
    let spend_of = |key: &ApiKeySummary| spends.get(&key.id).copied().unwrap_or_default();
    let listed: Vec<_> = keys
        .iter()
        .map(|key| listed_json(key, spend_of(key)))
        .collect();
    Ok(Json(serde_json::json!({
        "keys": listed,
        // The console needs the prefix to explain what a key looks like before the operator has
        // one, and an agent author needs it to know what to look for in their own configuration.
        "prefix": keys::KEY_PREFIX,
        "window_hours": SPEND_WINDOW.whole_hours(),
    })))
}

/// POST `/v1/my/keys` — issue one. The raw credential is in this response and nowhere else, ever.
///
/// 🛑 **The body is parsed AFTER the console check, and the order is the whole point.** Written the
/// obvious way — `Json<IssueBody>` as the third extractor — Axum deserializes before the handler's
/// first line, so a key trying to issue itself a wider key was answered `422 unknown field`
/// instead of `403 console_only`: the safety asymmetry this module exists to hold was decided by
/// whether the agent guessed the field names. [`crate::auth::DeferredJson`] carries the rejection
/// instead of returning it, so authority is settled first and a caller with none learns only that.
///
/// # Errors
/// `401` without a credential; `403` to a key; `422` for caps that cannot mean what they say, a
/// missing name, or an account that has not activated; `503` without a database.
pub async fn issue(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: crate::auth::DeferredJson<IssueBody>,
) -> Result<(StatusCode, Json<serde_json::Value>), (StatusCode, String)> {
    let actor = console_actor(&state, &headers, "issue an API key").await?;
    let body = crate::auth::body_after_authority(body)?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let caps = KeyCaps {
        per_bid_max_minor: body.per_bid_max_minor,
        per_day_max_minor: body.per_day_max_minor,
        approval_threshold_minor: body.approval_threshold_minor,
        currency: body.currency.unwrap_or_else(|| "USD".to_owned()),
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let issued = issue_api_key(
        &mut tx,
        &actor.account.id,
        &body.name,
        &caps,
        OffsetDateTime::now_utc(),
    )
    .await
    .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;
    tx.commit().await.map_err(service_unavailable)?;

    let mut payload = summary_json(&issued.summary);
    if let Some(object) = payload.as_object_mut() {
        // The one moment the raw value exists outside the caller's own process. The console shows
        // it once and never asks for it again; there is no route that can return it a second time,
        // because only its SHA-256 was stored.
        object.insert("key".to_owned(), serde_json::json!(issued.raw));
        object.insert("shown_once".to_owned(), serde_json::json!(true));
    }
    Ok((StatusCode::CREATED, Json(payload)))
}

/// POST `/v1/my/keys/{id}/revoke` — turn one off. Idempotent, and never a delete.
///
/// # Errors
/// `401` without a credential; `403` to a key; `404` when this account holds no such key; `503`
/// without a database.
pub async fn revoke(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let actor = console_actor(&state, &headers, "revoke an API key").await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    revoke_api_key(&mut conn, &actor.account.id, &id, OffsetDateTime::now_utc())
        .await
        // A key belonging to someone else and a key that never existed answer alike: an id space a
        // caller could probe for other people's keys is an id space worth nothing to protect.
        .map_err(|_| (StatusCode::NOT_FOUND, "no such key on this account".to_owned()))?;
    Ok(Json(serde_json::json!({ "ok": true, "id": id })))
}

/// GET `/v1/my/keys/spend` — what the PRESENTED key has left to spend.
///
/// The one route in this module a key may call, and the reason it exists: an agent that cannot read
/// its own remaining budget can only discover its cap by hitting it. This is
/// `get_spend_status` from the agent tool vocabulary in `docs/product/agents-on-ever-now.md`.
///
/// A session-authenticated caller gets `capped: false` and no figures, which is the true answer —
/// a person is not capped, and inventing a number for them would be a lie shaped like data.
///
/// # Errors
/// `401` without a credential; `503` without a database.
pub async fn spend(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let actor = request_actor(&state, &headers).await?.ok_or((
        StatusCode::UNAUTHORIZED,
        "present a credential to read its spend status".to_owned(),
    ))?;
    let Some(key) = actor.key.as_ref() else {
        return Ok(Json(serde_json::json!({
            "capped": false,
            "why": "a session is not capped: caps are a property of a credential an operator issued to something else",
        })));
    };
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let now = OffsetDateTime::now_utc();
    let spent = keys::spend_in_window(&mut conn, &key.key_id, &key.caps.currency, now)
        .await
        .map_err(service_unavailable)?;
    Ok(Json(serde_json::json!({
        "capped": true,
        "key_id": key.key_id,
        "name": key.name,
        "currency": key.caps.currency,
        "per_bid_max_minor": key.caps.per_bid_max_minor,
        "per_day_max_minor": key.caps.per_day_max_minor,
        "approval_threshold_minor": key.caps.approval_threshold_minor,
        "spent_minor": spent,
        // Saturating at zero: a negative "remaining" would read as a debt, and a key never owes.
        "remaining_minor": (key.caps.per_day_max_minor - spent).max(0),
        "window_hours": SPEND_WINDOW.whole_hours(),
    })))
}

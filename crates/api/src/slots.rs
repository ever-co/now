// SPDX-License-Identifier: Apache-2.0
//! The release gate over HTTP (spec 005): a sold slot's state, the buyer's confirm and refuse,
//! and the admin resolution.
//!
//! The wording of the gate is server-authored and lives in `engine::release_question` alone,
//! because the question drifting to "are you satisfied?" is the failure D40 names. It rides the
//! slot STATE payload (`GET /v1/slots/{id}`) — the one a surface renders the gate from. The three
//! actions answer with the outcome and the slot id; a surface that needs the wording reads the
//! state, and no surface may compose the question itself.
//!
//! # Who may answer the gate
//!
//! The two BUYER actions require a live session, **always**, whatever `EVER_NOW_REQUIRE_AUTH` says.
//! The session pins the answering buyer to that account no matter what the body claims; a dead
//! session and a credential-free caller both get `401`. The pin is what makes the engine's "only
//! the slot's buyer holds this gate" check mean anything.
//!
//! There is no fallback to the body's `buyer` when no credential is presented, because that
//! would be a hole rather than a lane: `GET /v1/slots/{id}` names the buyer without a credential,
//! so anyone could read the name off a slot and post it back to freeze it. D77 closes the guest
//! bid lane too. Answering a gate is even stricter: it asserts you ARE an existing party
//! on a call that moves that party's money, and an assertion is not a credential. See
//! `answering_buyer`.
//!
//! **`resolve` is not a buyer action and no session can make it safe.** It is a STAFF decision
//! (D14) that moves money either way, and this codebase has no staff role — `Principal::Staff`
//! exists as a type, but no account carries it and nothing can check it. So under the flag this
//! route is CLOSED, `403`, rather than accepting any signed-in stranger to resolve a dispute in
//! their own favour: authenticating would not help, which is what `403` says and `401` denies.
//! D77 makes the closed posture the only launch posture; the open state remains only in tests as a
//! known-bad control until the staff-authority implementation replaces this blanket refusal.

use axum::{
    Json,
    extract::{Path, State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode},
};
use ever_now_plugin_auction::{MANIFEST, service};
use serde::Deserialize;
use sqlx::Acquire as _;
use time::OffsetDateTime;

use crate::AppState;

/// The buyer's answer to the release question.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GateBody {
    /// Who answers. Ignored when a session is presented, and refused outright under the gate.
    pub buyer: String,
    /// Optional context on a refusal. Free text; links allowed, uploads are not (D25.4).
    #[serde(default)]
    pub note: Option<String>,
}

/// The admin's resolution of a dispute.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResolveBody {
    /// `true` = the time was not given: refund the full charge. `false` = dismissed: settle.
    pub upheld: bool,
}

fn service_unavailable<E: core::fmt::Display>(error: E) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

/// Who is answering this gate: **the session's account, and nothing else**.
///
/// # Why the body's `buyer` is never the identity
///
/// Ending in `None => Ok(claimed)` — with no credential and `require_auth` false — would make the
/// `buyer` field in the request body the identity. The engine's check
/// (`only the slot's buyer holds this gate`) does not save it: `GET /v1/slots/{id}` takes no
/// credential and names the buyer, so an attacker reads the buyer off the slot and posts it back.
///
/// That would freeze a stranger's slot — a denial of service against a seller's money. Under the
/// ruled escrow policy the same call REFUNDS, irreversibly and with no human in the loop.
///
/// D77 requires login on the bid lane too, and answering a gate is even less compatible with a
/// guest: it asserts you ARE a specific existing party on a call that moves that party's money,
/// and an assertion is not a credential.
///
/// It is ruled that payment creates the account, which removes this lane by design, and Feature
/// 007's target contract makes this endpoint authenticated-only — *"only a live
/// session whose account equals the persisted slot buyer may proceed"*, with signed-out access, a
/// body-supplied identity, a raw login token and a continuation authority all answering the same
/// 401 and mutating nothing.
async fn answering_buyer(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<String, (StatusCode, String)> {
    match crate::auth::request_account(state, headers).await? {
        Some(account) => Ok(account.id),
        // One refusal for every credential-free shape, deliberately. A 401 that distinguished "you
        // sent nothing" from "your session died" would tell an unauthenticated prober which slots
        // have live sessions behind them.
        None if crate::auth::presents_credential(headers) => Err((
            StatusCode::UNAUTHORIZED,
            "your session has ended: sign in again".to_owned(),
        )),
        None => Err(crate::auth::gate_closed("answer this gate")),
    }
}

fn domain_error(error: ever_now_core::EverNowError) -> (StatusCode, String) {
    match error {
        ever_now_core::EverNowError::NotFound { .. } => (StatusCode::NOT_FOUND, error.to_string()),
        ever_now_core::EverNowError::Invalid { .. } => (StatusCode::CONFLICT, error.to_string()),
        other => (StatusCode::SERVICE_UNAVAILABLE, other.to_string()),
    }
}

/// GET `/v1/slots/{id}` — the gate's public state, question included.
///
/// # Errors
/// `503` without a database; `404` for an unknown slot.
pub async fn slot(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let view = service::slot_state(&mut tx, &id)
        .await
        .map_err(service_unavailable)?;
    tx.commit().await.map_err(service_unavailable)?;
    view.map(Json)
        .ok_or_else(|| (StatusCode::NOT_FOUND, format!("slot `{id}`")))
}

/// Runs one gate transition and applies its effects, one transaction.
async fn transition<F>(
    state: &AppState,
    act: F,
) -> Result<Json<serde_json::Value>, (StatusCode, String)>
where
    F: for<'c> AsyncFnOnce(&'c mut sqlx::PgConnection) -> ever_now_core::Result<service::Placed>,
{
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let placed = act(&mut tx).await.map_err(domain_error)?;
    ever_now_plugin_host::apply(
        &mut tx,
        MANIFEST.id,
        MANIFEST.capabilities,
        &state.money_scope,
        &placed.effects,
    )
    .await
    .map_err(|error| (StatusCode::CONFLICT, error.to_string()))?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok(Json(placed.response))
}

/// POST `/v1/slots/{id}/confirm` — "yes, I got the time": release now.
///
/// # Errors
/// `401` for ANY caller without a live session -- the body's `buyer` is not an identity;
/// `404`/`409` per the gate's rules; `503` without a database.
pub async fn confirm(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    // Still parsed, still `deny_unknown_fields`, and deliberately unused. Dropping the extractor
    // would silently widen the wire contract — a request body that is malformed, or that carries a
    // field this endpoint does not have, would start being accepted. The `buyer` inside it is
    // decoration: the session decides who is answering.
    //
    // Deferred (`Result<Json<_>, _>`) so the CALLER is judged before the body is — see
    // `auth::malformed_body`. As a bare `Json<GateBody>` this route would answer a credential-free
    // request `422`, which both says the wrong thing and tells a prober the wire shape of a gate
    // they may not touch.
    body: Result<Json<GateBody>, JsonRejection>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let buyer = answering_buyer(&state, &headers).await?;
    let Json(_body) = body.map_err(|rejection| crate::auth::malformed_body(&rejection))?;
    transition(&state, async move |tx| {
        service::confirm_release(tx, &id, &buyer, OffsetDateTime::now_utc()).await
    })
    .await
}

/// POST `/v1/slots/{id}/dispute` — "the time was not given": freeze for resolution. No money
/// moves here, ever.
///
/// # Errors
/// `401` for ANY caller without a live session -- the body's `buyer` is not an identity;
/// `404`/`409` per the gate's rules; `503` without a database.
pub async fn dispute(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    // Deferred for the same reason as `confirm` above: the caller first, the body second.
    body: Result<Json<GateBody>, JsonRejection>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let buyer = answering_buyer(&state, &headers).await?;
    let Json(body) = body.map_err(|rejection| crate::auth::malformed_body(&rejection))?;
    transition(&state, async move |tx| {
        service::dispute_release(
            tx,
            &id,
            &buyer,
            body.note.as_deref(),
            OffsetDateTime::now_utc(),
        )
        .await
    })
    .await
}

/// POST `/v1/slots/{id}/cancel` — the buyer calls off a block before it starts (D74 §2.10).
///
/// # No body, deliberately
///
/// The two facts this needs are the slot (the path) and who is asking (the session). A body would
/// be a third place to say who the buyer is, and the gate routes above have already been through
/// that — their `GateBody.buyer` survives only as decoration, kept so the wire contract does not
/// silently widen, with a comment saying the session decides. A new route does not need to inherit
/// a field that is already vestigial.
///
/// # The time is decided in the service, under the row lock
///
/// Unlike its neighbours this handler passes no `now`. Spec 015 FR-007 requires the pre-start
/// boundary to be read AFTER the slot is locked, so the clock is sampled inside
/// `service::cancel_before_start` from the database itself. Handing it a wall clock read here —
/// before the transaction, before the lock, before any wait on a competing transaction — is the
/// bug that rule exists to prevent.
///
/// # Errors
/// `401` for any caller without a live session; `404` for an unknown slot; `409` when the caller
/// is not the buyer, the block has started, the sale has already been answered, or the sale is on
/// the settle-at-sale lane; `503` without a database.
pub async fn cancel(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let buyer = answering_buyer(&state, &headers).await?;
    transition(&state, async move |tx| {
        service::cancel_before_start(tx, &id, &buyer).await
    })
    .await
}

/// POST `/v1/slots/{id}/resolve` — the admin surface (D14) decides a dispute.
///
/// Under `EVER_NOW_REQUIRE_AUTH` this route is closed rather than session-guarded; the module note
/// records why a session would be theatre here.
///
/// # Errors
/// `403` under `EVER_NOW_REQUIRE_AUTH`, for everyone; `404`/`409` per the gate's rules; `503`
/// without a database.
pub async fn resolve(
    State(state): State<AppState>,
    Path(id): Path<String>,
    // Deferred like `confirm` and `dispute` above, and here the reason is sharper: under
    // `EVER_NOW_REQUIRE_AUTH` this route is closed to EVERYONE. A bare `Json<ResolveBody>` meant the
    // extractor answered first, so a route that refuses every caller was still handing out its
    // field names — a wire contract for an action nobody may perform.
    body: Result<Json<ResolveBody>, JsonRejection>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    if state.require_auth {
        return Err((
            StatusCode::FORBIDDEN,
            "resolving a dispute is a staff action, and Ever Now has no staff role yet".to_owned(),
        ));
    }
    let body = crate::auth::body_after_authority(body)?;
    transition(&state, async move |tx| {
        service::resolve_dispute(tx, &id, body.upheld, OffsetDateTime::now_utc()).await
    })
    .await
}

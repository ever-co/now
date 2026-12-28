// SPDX-License-Identifier: Apache-2.0
//! The operator's OUTBOUND webhook desk, and the event replay beside it (spec 020 US3).
//!
//! # Not to be confused with `webhooks.rs`, one file over
//!
//! That one receives Stripe's deliveries — inbound, the authority that books a purchase. This one
//! registers where THIS product sends ITS events. The names are close enough that this note is
//! worth its three lines: a module called `webhooks` in an API that both sends and receives them
//! is ambiguous, and the direction is the whole difference.
//!
//! # Why every write here refuses an API key
//!
//! Same rule as the credential desk one file over, for the same reason: a key that could register a
//! webhook could point this product's events at an address its holder chose, and an agent with a
//! spend cap has no cap on where it sends data. Registration is a person's decision, made in the
//! console. The READ of an endpoint list is allowed to a key, because knowing where your own events
//! go is exactly what an integration needs to check.
//!
//! # What an endpoint registered here receives
//!
//! This account's events, and nothing else. The fan-out addresses an endpoint only events on topics
//! its account owns — `account/{id}`, `money/{id}`, and `seller/{handle}` when it holds one — and
//! refuses everything it cannot attribute, public aggregates included. The rule and the reasoning
//! live on `store::owned_topics`; it is repeated here because this is the route an operator's
//! expectation is set by, and "we send you your events" is the promise this desk is making.
//!
//! # The secret is shown once, and that is not a UX preference
//!
//! `store::register` mints it and nothing reads it back — `store::Endpoint` has no field for one. So
//! either this route returns it in the creation response or nobody ever sees it. Showing it again
//! would mean storing it somewhere readable, and a signing key that can be re-read is a signing key
//! in a support ticket.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use serde::Deserialize;
use sqlx::Row as _;

use crate::AppState;
use crate::auth::{Actor, DeferredJson, body_after_authority, refuse_key, request_actor};

/// A storage failure the caller can only wait out — the same shape every module here uses.
fn service_unavailable<E: core::fmt::Display>(error: E) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

/// What a caller registers.
#[derive(Debug, Deserialize)]
pub struct RegisterBody {
    /// An absolute `https` URL — `http` is refused, because a signature proves who sent a payload
    /// and does not hide it. Loopback is the one exception, so an integrator can run a receiver on
    /// their own machine and see a real signed delivery; `store::is_deliverable_url` is the rule.
    pub url: String,
    /// The event types wanted. **Absent or empty means every type** — see `store::register`.
    #[serde(default)]
    pub event_types: Vec<String>,
    /// Version pins (spec 033 FR-002): `{"time.slot_won": 2}` posts that type at version 2 for 90
    /// days after a version 3 is published. Absent or empty means every type at its current
    /// version. Each pin must name a catalogued type and one of its published versions.
    #[serde(default)]
    pub event_versions: ever_now_plugin_webhooks::pins::Pins,
}

/// What `PATCH …/webhooks/{id}` takes: the endpoint's version pins, replacing the ones it had.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PinsBody {
    /// The pins, as at registration; `{}` clears them.
    pub event_versions: ever_now_plugin_webhooks::pins::Pins,
}

/// The actor behind a console request, refused if it is a key.
async fn console_actor(
    state: &AppState,
    headers: &HeaderMap,
    action: &str,
) -> Result<Actor, (StatusCode, String)> {
    let actor = request_actor(state, headers).await?.ok_or((
        StatusCode::UNAUTHORIZED,
        "sign in to manage webhook endpoints".to_owned(),
    ))?;
    if let Some(refusal) = refuse_key(&actor, action) {
        return Err(refusal);
    }
    Ok(actor)
}

/// One endpoint, as the console renders it. Never the secret.
pub(crate) fn endpoint_json(
    endpoint: &ever_now_plugin_webhooks::store::Endpoint,
) -> serde_json::Value {
    serde_json::json!({
        "id": endpoint.id,
        "url": endpoint.url,
        "event_types": endpoint.event_types,
        "event_versions": endpoint.event_versions,
        "disabled_at": endpoint
            .disabled_at
            .and_then(|at| at.format(&time::format_description::well_known::Rfc3339).ok()),
    })
}

/// GET `/v1/my/webhooks` — every endpoint this account has registered, newest first.
///
/// Disabled ones are listed rather than hidden: an endpoint the ladder gave up on is the answer to
/// "why did my integration stop", and hiding it turns that into a support conversation.
///
/// # Errors
/// `401` without a credential; `503` without a database.
pub async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    // A read a key may make: knowing where your own events go is what an integration checks.
    let actor = request_actor(&state, &headers)
        .await?
        .ok_or((StatusCode::UNAUTHORIZED, "sign in".to_owned()))?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let endpoints = ever_now_plugin_webhooks::store::list(&mut conn, &actor.account.id)
        .await
        .map_err(service_unavailable)?;
    Ok(Json(serde_json::json!({
        "endpoints": endpoints.iter().map(endpoint_json).collect::<Vec<_>>(),
    })))
}

/// POST `/v1/my/webhooks` — register an endpoint and mint its signing secret.
///
/// The response carries `secret` **once**. Nothing reads it back afterwards.
///
/// # Errors
/// `401` without a credential; `403` to a key; `422` for a URL that is not absolute `https` (or
/// loopback `http`); `503` without a database.
pub async fn register(
    State(state): State<AppState>,
    headers: HeaderMap,
    // `DeferredJson`, so authority is decided before the body is: a key handed a malformed body
    // must be told it is a key, not told its JSON was wrong. Same shape as the key desk.
    body: DeferredJson<RegisterBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let actor = console_actor(&state, &headers, "register a webhook endpoint").await?;
    let body = body_after_authority(body)?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let made = ever_now_plugin_webhooks::store::register_pinned(
        &mut conn,
        ever_now_plugin_webhooks::store::Owner::Account(&actor.account.id),
        &body.url,
        &body.event_types,
        &body.event_versions,
    )
    .await
    .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;

    let mut value = endpoint_json(&made.endpoint);
    // The one and only sight of it. Named `secret` rather than buried, because an integrator who
    // misses it in a response body has to delete the endpoint and make another.
    value["secret"] = serde_json::Value::String(made.secret);
    value["secret_note"] = serde_json::Value::String(
        "This is the only time this secret is shown. Store it now. It cannot be read back."
            .to_owned(),
    );
    Ok(Json(value))
}

/// How far back a replay may reach.
#[derive(Debug, Deserialize)]
pub struct ReplayQuery {
    /// Return events after this outbox id. Absent starts at the beginning of what is kept.
    #[serde(default)]
    pub after: Option<String>,
    /// How many, capped.
    #[serde(default)]
    pub limit: Option<i64>,
}

/// The most a single replay page may return.
///
/// A replay is a recovery tool, not a bulk export: a receiver that was down for an hour walks
/// forward a page at a time with `after`, which is also what keeps one caller from asking this
/// process for the whole outbox in a single statement.
pub(crate) const REPLAY_MAX: i64 = 200;

/// PATCH `/v1/my/webhooks/{id}` — replace an endpoint's version pins (spec 033 FR-002).
///
/// A person's decision, like registering: a key is refused.
///
/// # Errors
/// `401` without a credential; `403` to a key; `404` for an endpoint this account does not own or
/// one disabled; `422` for a pin the catalogue cannot honour; `503` without a database.
pub async fn set_versions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: DeferredJson<PinsBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let actor = console_actor(&state, &headers, "pin a webhook endpoint's versions").await?;
    let body = body_after_authority(body)?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let updated = ever_now_plugin_webhooks::store::set_pins(
        &mut conn,
        ever_now_plugin_webhooks::store::Owner::Account(&actor.account.id),
        &id,
        &body.event_versions,
    )
    .await
    .map_err(|error| match error {
        ever_now_core::EverNowError::Invalid(message) => {
            (StatusCode::UNPROCESSABLE_ENTITY, message)
        }
        other => service_unavailable(other),
    })?;
    // One answer for "not yours", "not there" and "disabled", as `disable` gives.
    let endpoint = updated.ok_or((StatusCode::NOT_FOUND, "no such live endpoint".to_owned()))?;
    Ok(Json(endpoint_json(&endpoint)))
}

/// GET `/v1/events` — the replay an integrator uses after an outage.
///
/// # Why this exists at all
///
/// A webhook ladder gives up after a day. A receiver that was down for longer has no way to learn
/// what it missed unless the events are readable, and the alternative — asking support to re-send —
/// is the thing every integration guide apologises for. `after` is an outbox id, and the ids are
/// ULIDs, so walking forward is the same order the deliveries were in.
///
/// # Whose events
///
/// **The caller's own, and the boundary is the same one the fan-out uses** —
/// `store::owned_topics`, not a second rule that could drift from it. This route is a webhook
/// delivery the receiver pulls instead of being pushed, so the two must answer identically: a
/// replay that returned more than the deliveries did would be a way to read past the boundary by
/// asking politely, and one that returned less would silently lose the events it exists to recover.
///
/// # A workspace credential pages its workspace (spec 033 FR-020)
///
/// The one route outside `/v1/seller-workspace/*` that takes a workspace credential, because the
/// replay is the same promise for both owners: the events their endpoints are addressed. With one
/// it answers exactly as `GET /v1/seller-workspace/events` does — the workspace's topics
/// (`store::workspace_topics`, resolved now, so an account moved out is not replayed), the same
/// scope (`events.read` or `webhooks.write`), the same cursor — by calling that handler, so the
/// two cannot drift.
///
/// # Errors
/// `401` without a credential; `503` without a database; with a workspace credential, as
/// `seller_workspace::events`.
pub async fn events(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ReplayQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    if matches!(
        crate::auth::classified_credential(&headers)?,
        Some(crate::auth::Credential::Workspace(_))
    ) {
        return crate::seller_workspace::events(State(state), headers, Query(query)).await;
    }
    // A key may read this: replaying what you already subscribe to is what an integration does to
    // recover, and refusing it would make the recovery path the one an agent cannot take. The
    // ACTOR is kept, because what a key may read is its own account's events and nothing wider.
    let actor = request_actor(&state, &headers)
        .await?
        .ok_or((StatusCode::UNAUTHORIZED, "sign in".to_owned()))?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;

    let limit = query.limit.unwrap_or(50).clamp(1, REPLAY_MAX);
    let after = query.after.unwrap_or_default();
    // The tenancy boundary, in the statement rather than over the result. Reading the page and
    // then dropping other people's rows would still leak through the cursor: `next_after` would
    // advance past events the caller never saw, so a recovering receiver would skip its own.
    let topics = ever_now_plugin_webhooks::store::owned_topics(
        &actor.account.id,
        actor.account.handle.as_deref(),
    );
    let rows = sqlx::query(
        "SELECT id, event_type, data, created_at FROM ever_now_outbox
          WHERE id > $1 AND topic = ANY($3) ORDER BY id LIMIT $2",
    )
    .bind(&after)
    .bind(limit)
    .bind(&topics)
    .fetch_all(&mut *conn)
    .await
    .map_err(service_unavailable)?;

    let events: Vec<serde_json::Value> = rows
        .iter()
        .map(|row| {
            // The delivered body, item for item (spec 033 FR-001): the same `id` a pushed
            // delivery carries, so a receiver that dedupes on it acts once across both paths.
            Ok(ever_now_plugin_webhooks::store::event_body(
                &row.try_get::<String, _>("id")
                    .map_err(service_unavailable)?,
                &row.try_get::<String, _>("event_type")
                    .map_err(service_unavailable)?,
                row.try_get("created_at").map_err(service_unavailable)?,
                &row.try_get::<serde_json::Value, _>("data")
                    .map_err(service_unavailable)?,
            ))
        })
        .collect::<Result<_, (StatusCode, String)>>()?;

    // The cursor for the next page, so a caller never has to construct one from the last element —
    // an off-by-one there replays an event twice or skips one, and both are worse than a field.
    let next = events
        .last()
        .and_then(|event| event.get("id"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);

    Ok(Json(serde_json::json!({
        "events": events,
        "next_after": next,
        "limit": limit,
    })))
}

/// POST `/v1/my/webhooks/{id}/disable` — stop delivering to an endpoint.
///
/// Disabled, not deleted: the ledger of what was attempted stays readable, which is the whole
/// reason a delivery is a row.
///
/// # Errors
/// `401` without a credential; `403` to a key; `404` for an endpoint this account does not own;
/// `503` without a database.
pub async fn disable(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let actor = console_actor(&state, &headers, "disable a webhook endpoint").await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;

    // Scoped to the caller's own account in the statement, not checked beforehand: a separate
    // ownership read is a race, and it is the shape that lets one operator disable another's
    // endpoint by guessing an id.
    let updated = sqlx::query(
        "UPDATE p_webhooks.endpoint SET disabled_at = now()
          WHERE id = $1 AND account_id = $2 AND disabled_at IS NULL",
    )
    .bind(&id)
    .bind(&actor.account.id)
    .execute(&mut *conn)
    .await
    .map_err(service_unavailable)?;

    if updated.rows_affected() == 0 {
        // One answer for "not yours", "not there" and "already off". The first two must not be
        // distinguishable or this route enumerates other people's endpoint ids.
        return Err((StatusCode::NOT_FOUND, "no such live endpoint".to_owned()));
    }
    Ok(Json(serde_json::json!({ "id": id, "disabled": true })))
}

// SPDX-License-Identifier: Apache-2.0
//! The trial applications sent to a workspace's accounts (spec 040 FR-008).
//!
//! A credential needs `trial.decide` to read them as well as to decide: an application carries the
//! applicant's address and answers, which "the workspace's accounts and listings" do not. Signed in,
//! they are for owners and admins, the people who see a buyer's contact.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
};
use ever_now_auth::workspace::{self, Scope, WRITES_PER_MINUTE};
use ever_now_plugin_trials::DecidedBy;
use sqlx::Acquire as _;
use time::OffsetDateTime;

use super::{
    Caller, Refusal, Refused, Who, refuse, refuse_over_rate, resolve, service_unavailable,
};
use crate::AppState;
use crate::trials::{Decided, DecisionBody, ListQuery, application_json, cancel, decide, page};

/// Admits a read of the applications.
fn require_read(caller: &Caller) -> Result<(), Refusal> {
    match &caller.who {
        Who::Credential { name, scopes, .. } if !scopes.contains(&Scope::TrialDecide) => {
            Err(refuse(
                StatusCode::FORBIDDEN,
                "missing_scope",
                &format!(
                    "the credential `{name}` does not hold the `{}` scope. The workspace owner \
                     mints a credential with it in the console.",
                    Scope::TrialDecide.token()
                ),
            ))
        }
        Who::Person { role, .. } if !role.can_write() => Err(refuse(
            StatusCode::FORBIDDEN,
            "role_read_only",
            "trial applications carry the applicant's address, so only owners and admins read them",
        )),
        _ => Ok(()),
    }
}

/// GET `/v1/seller-workspace/trial-applications?status=` — the applications sent to any of the
/// workspace's accounts, newest first.
///
/// # Errors
/// As [`resolve`]; `403 missing_scope` without `trial.decide`; `403 role_read_only` to a member;
/// `422` for an unknown state.
pub async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ListQuery>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let caller = resolve(&state, &headers).await?;
    require_read(&caller)?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let sellers = workspace::account_handles(&mut conn, &caller.workspace.id)
        .await
        .map_err(service_unavailable)?;
    Ok(Json(page(&mut conn, &sellers, &query).await?))
}

/// POST `/v1/seller-workspace/trial-applications/{id}/decision` — approve or decline one. The same
/// decision sent twice answers with what stands and is audited once.
///
/// # Errors
/// As [`resolve`]; `403 missing_scope` without `trial.decide`; `429` over the write rate; then as
/// [`decide`].
pub async fn decision(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: crate::auth::DeferredJson<DecisionBody>,
) -> Result<Json<serde_json::Value>, Refused> {
    let caller = resolve(&state, &headers).await?;
    caller.require_write(Scope::TrialDecide)?;
    let body = crate::auth::body_after_authority(body)?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()).into());
    };
    let now = OffsetDateTime::now_utc();
    let by = match caller.who {
        Who::Credential { .. } => DecidedBy::WorkspaceApi,
        Who::Person { .. } => DecidedBy::Console,
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    refuse_over_rate(
        &mut conn,
        &caller.workspace.id,
        None,
        WRITES_PER_MINUTE,
        now,
    )
    .await?;
    let sellers = workspace::account_handles(&mut conn, &caller.workspace.id)
        .await
        .map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let decided = decide(&mut tx, &state, &id, &sellers, &body, by, now).await?;
    audit(&mut tx, &caller, "trial.decide", &decided, now).await?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok(Json(application_json(&decided.application)))
}

/// Writes down what the workspace did to one application, when the request changed it.
async fn audit(
    tx: &mut sqlx::PgConnection,
    caller: &Caller,
    action: &str,
    decided: &Decided,
    now: OffsetDateTime,
) -> Result<(), Refused> {
    if !decided.changed {
        return Ok(());
    }
    workspace::audit(
        tx,
        &caller.workspace.id,
        caller.actor_kind(),
        caller.actor_id(),
        action,
        Some(&decided.application.id),
        &serde_json::json!({
            "seller": decided.application.seller_handle,
            "status": decided.application.status.token(),
            "source": caller.source(),
        }),
        now,
    )
    .await
    .map(drop)
    .map_err(|error| service_unavailable(error).into())
}

/// POST `/v1/seller-workspace/trial-applications/{id}/cancel` — call a paid trial off before it
/// starts, for one of the workspace's accounts. Sent twice it cancels once.
///
/// # Errors
/// As [`resolve`]; `403 missing_scope` without `trial.decide`; `429` over the write rate; then as
/// [`cancel`].
pub async fn cancellation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, Refused> {
    let caller = resolve(&state, &headers).await?;
    caller.require_write(Scope::TrialDecide)?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()).into());
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    refuse_over_rate(
        &mut conn,
        &caller.workspace.id,
        None,
        WRITES_PER_MINUTE,
        now,
    )
    .await?;
    let sellers = workspace::account_handles(&mut conn, &caller.workspace.id)
        .await
        .map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let cancelled = cancel(&mut tx, &state, &id, &sellers).await?;
    audit(&mut tx, &caller, "trial.cancel", &cancelled, now).await?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok(Json(application_json(&cancelled.application)))
}

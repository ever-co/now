// SPDX-License-Identifier: Apache-2.0
//! `/v1/seller-workspace/gauzy` and `/v1/my/gauzy` — connecting a seller's Gauzy (spec 041 FR-003).
//!
//! # Two owners, one surface
//!
//! A workspace's feed is managed in the workspace console by its owners and admins; its members may
//! read it. A seller with no workspace manages its own feed under `/v1/my/gauzy`. Every action
//! exists once ([`connect`], [`map`], …) and the two route families only decide whose feed it is.
//!
//! # A person, never a credential
//!
//! A workspace credential (`ever_now_ws_…`) is refused on every one of these routes (`403
//! console_only`) — whatever its scopes — and so is an operator API key: pointing a seller's time
//! at a Gauzy is handing a third party the seller's books, and a credential must never be able to
//! touch a secret of the seller's other systems (FR-003).
//!
//! # The token goes in and never comes out
//!
//! `refresh_token` is accepted on connect, exchanged in the test call, and stored only sealed (the
//! rotated one Gauzy answers with). No response, audit row or log line carries it.
//!
//! # Mounted only when the plugin is on
//!
//! `crate::router` nests these routes only when `state.gauzy` is `Some` (`EVER_NOW_GAUZY=1`); otherwise
//! every path here answers the router's `404`, exactly as a route that does not exist.

use axum::Json;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use ever_now_auth::Account;
use ever_now_auth::workspace::{self, ActorKind};
use ever_now_plugin_gauzy::connect::{ConnectError, ConnectRequest};
use ever_now_plugin_gauzy::employees::ListError;
use ever_now_plugin_gauzy::record::WorkerKind;
use ever_now_plugin_gauzy::store::{
    self, Connection, Mapping, Owner, Summary, WAITING_PAGE, WaitingCursor,
};
use serde::Deserialize;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::AppState;
use crate::auth::{DeferredJson, body_after_authority, refuse_key, request_actor};

type Refusal = (StatusCode, String);

fn service_unavailable<E: core::fmt::Display>(error: E) -> Refusal {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

fn refuse(status: StatusCode, code: &str, sentence: &str) -> Refusal {
    (status, format!("{code}: {sentence}"))
}

fn stamp(at: OffsetDateTime) -> String {
    at.format(&Rfc3339).unwrap_or_default()
}

/// What a seller sends to connect. Unknown fields are refused, so a typo is not silently dropped.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectBody {
    /// `https://…` (loopback `http` only for a Gauzy on the same machine).
    pub api_url: String,
    /// The Gauzy tenant id.
    pub tenant_id: String,
    /// The Gauzy organisation id.
    pub organization_id: String,
    /// The project records go to when a mapping names none.
    #[serde(default)]
    pub default_project_id: Option<String>,
    /// The connector user's refresh token. Write-only, and a [`ever_now_gauzy_client::Secret`] from
    /// the moment it is parsed, so not even this body's `Debug` can print it.
    pub refresh_token: ever_now_gauzy_client::Secret,
}

/// One mapping: a worker's time goes to a Gauzy employee.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MappingBody {
    /// `account`, `member` or `instance`.
    pub worker_kind: String,
    /// The account's handle, the member's handle (or position), or the instance ref.
    pub worker_ref: String,
    /// The Gauzy employee id.
    pub employee_id: String,
    /// The Gauzy project id, else the connection's default.
    #[serde(default)]
    pub project_id: Option<String>,
}

/// Which worker's mapping to remove. Unknown fields are refused, like the mapping itself.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoveMappingBody {
    /// `account`, `member` or `instance`.
    pub worker_kind: String,
    /// The worker, as the mapping names it.
    pub worker_ref: String,
}

/// Which page of the waiting list the read answers: after the row one cursor names, or before
/// the row the other names (at most one of them). Both are the `{billing_day}|{record_key}` the
/// previous read handed back in `attention_page`.
#[derive(Debug, Default, Deserialize)]
pub struct WaitingQuery {
    /// `attention_page.next` of the page before.
    #[serde(default)]
    pub attention_after: Option<String>,
    /// `attention_page.previous` of the page after.
    #[serde(default)]
    pub attention_before: Option<String>,
}

/// The cursor a read asks for, decided after the caller's authority.
///
/// An unreadable query, or a cursor that is not one, is the first page (a stale link is not an
/// error over somebody's own feed — `GET /v1/my/overview`'s rule); naming both directions at once
/// is a request no link of the console makes, and is refused.
fn waiting_cursor(
    query: Result<Query<WaitingQuery>, QueryRejection>,
) -> Result<Option<WaitingCursor>, Refusal> {
    let Ok(Query(query)) = query else {
        return Ok(None);
    };
    match (
        query.attention_after.as_deref(),
        query.attention_before.as_deref(),
    ) {
        (Some(_), Some(_)) => Err(refuse(
            StatusCode::UNPROCESSABLE_ENTITY,
            "gauzy_invalid",
            "name `attention_after` or `attention_before`, not both",
        )),
        (Some(after), None) => Ok(WaitingCursor::parse(after, true)),
        (None, Some(before)) => Ok(WaitingCursor::parse(before, false)),
        (None, None) => Ok(None),
    }
}

/// Who is acting, and whose feed.
struct Acting {
    owner: Owner,
    account: Account,
    /// Set for a workspace's feed: where the audit row goes.
    workspace_id: Option<String>,
    /// Whether this person may change the feed (an owner or admin of a workspace that is not
    /// suspended, or the seller on its own feed). The read says so, so the console asks for the
    /// employee list only for a person who draws the forms that use it.
    can_write: bool,
}

/// A workspace's person: owners and admins write, members read. A credential is refused.
async fn workspace_acting(
    state: &AppState,
    headers: &HeaderMap,
    write: bool,
    action: &str,
) -> Result<Acting, Refusal> {
    let caller = crate::seller_workspace::resolve(state, headers).await?;
    let can_write = caller.workspace.suspended_at.is_none()
        && matches!(
            &caller.who,
            crate::seller_workspace::Who::Person { account, role }
                if role.can_write() && account.suspended_at.is_none()
        );
    let account = if write {
        if caller.workspace.suspended_at.is_some() {
            return Err(refuse(
                StatusCode::FORBIDDEN,
                "workspace_suspended",
                "this workspace is suspended: its Gauzy connection can be read, not changed",
            ));
        }
        caller.console_person(action, false)?.clone()
    } else {
        caller.signed_in_person(action)?.clone()
    };
    Ok(Acting {
        owner: Owner::Workspace(caller.workspace.id.clone()),
        account,
        workspace_id: Some(caller.workspace.id),
        can_write,
    })
}

/// A seller's own session. An API key is refused.
async fn my_acting(state: &AppState, headers: &HeaderMap, action: &str) -> Result<Acting, Refusal> {
    let actor = request_actor(state, headers).await?.ok_or((
        StatusCode::UNAUTHORIZED,
        "sign in to manage your Gauzy connection".to_owned(),
    ))?;
    if let Some(refusal) = refuse_key(&actor, action) {
        return Err(refusal);
    }
    if actor.key.is_none()
        && let Some(refusal) = crate::auth::refuse_suspended(&actor.account, action)
    {
        return Err(refusal);
    }
    Ok(Acting {
        owner: Owner::Account(actor.account.id.clone()),
        account: actor.account,
        workspace_id: None,
        can_write: true,
    })
}

fn connection_json(connection: &Connection) -> serde_json::Value {
    serde_json::json!({
        "id": connection.id,
        "api_url": connection.api_url,
        "tenant_id": connection.tenant_id,
        "organization_id": connection.organization_id,
        "default_project_id": connection.default_project_id,
        "status": connection.status,
        "status_reason": connection.status_reason,
        "status_since": stamp(connection.status_since),
        "last_write_at": connection.last_write_at.map(stamp),
        // Stated rather than implied: there is no route that returns the token, and a reader of
        // this body should not have to go and check.
        "credential": "stored encrypted; never returned",
    })
}

fn mapping_json(mapping: &Mapping) -> serde_json::Value {
    serde_json::json!({
        "worker_kind": mapping.worker_kind.token(),
        "worker_ref": mapping.worker_ref,
        "employee_id": mapping.employee_id,
        "project_id": mapping.project_id,
    })
}

fn summary_json(summary: &Summary) -> serde_json::Value {
    serde_json::json!({
        "connection": connection_json(&summary.connection),
        "backlog": summary.backlog,
        "held_for_refusal_window": summary.held,
        "written": summary.written,
        "corrected_to_zero": summary.corrected_to_zero,
        "needs_mapping": summary.needs_mapping,
        "parked": summary.parked,
        "blocked_by_existing_time": summary.blocked_by_existing_time,
        "attention": summary.attention.iter().map(|record| serde_json::json!({
            "record_key": record.record_key,
            "state": record.state,
            "worker_kind": record.worker_kind,
            "worker_ref": record.worker_ref,
            "billing_day": record.billing_day,
            "minutes": record.minutes,
            "reason": record.reason,
        })).collect::<Vec<_>>(),
        // `attention` is one page of the waiting list, oldest first; the counts above are whole.
        // `next` goes back as `?attention_after=`, `previous` as `?attention_before=`.
        "attention_page": {
            "limit": WAITING_PAGE,
            "previous": summary.attention_previous,
            "next": summary.attention_next,
        },
        "mappings": summary.mappings.iter().map(mapping_json).collect::<Vec<_>>(),
    })
}

async fn audit(
    conn: &mut sqlx::PgConnection,
    acting: &Acting,
    action: &str,
    target: Option<&str>,
    detail: &serde_json::Value,
) -> Result<(), Refusal> {
    let Some(workspace_id) = acting.workspace_id.as_deref() else {
        return Ok(());
    };
    workspace::audit(
        conn,
        workspace_id,
        ActorKind::Session,
        &acting.account.id,
        action,
        target,
        detail,
        OffsetDateTime::now_utc(),
    )
    .await
    .map_err(service_unavailable)
}

async fn read(
    state: &AppState,
    acting: &Acting,
    cursor: Option<&WaitingCursor>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let pool = state
        .pool
        .as_ref()
        .ok_or_else(|| service_unavailable("no database"))?;
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let Some(connection) = store::connection_for(&mut conn, &acting.owner)
        .await
        .map_err(service_unavailable)?
    else {
        return Ok(Json(serde_json::json!({ "connection": null })));
    };
    let summary = store::summary_page(&mut conn, connection, cursor)
        .await
        .map_err(service_unavailable)?;
    let mut read = summary_json(&summary);
    read["can_write"] = serde_json::Value::Bool(acting.can_write);
    Ok(Json(read))
}

/// The organisation's employees, through the owner's stored connection.
async fn employees(state: &AppState, acting: &Acting) -> Result<Json<serde_json::Value>, Refusal> {
    let Some(settings) = state.gauzy.as_deref() else {
        return Err((StatusCode::NOT_FOUND, "not found".to_owned()));
    };
    let pool = state
        .pool
        .as_ref()
        .ok_or_else(|| service_unavailable("no database"))?;
    let connection = {
        let mut conn = pool.acquire().await.map_err(service_unavailable)?;
        store::connection_for(&mut conn, &acting.owner)
            .await
            .map_err(service_unavailable)?
            .ok_or_else(|| {
                refuse(
                    StatusCode::NOT_FOUND,
                    "gauzy_not_connected",
                    "connect Gauzy before listing its employees",
                )
            })?
    };
    let listed = ever_now_plugin_gauzy::employees::list(
        pool,
        settings,
        &connection,
        OffsetDateTime::now_utc(),
    )
    .await
    .map_err(|error| match error {
        ListError::NoKey(sentence) => refuse(
            StatusCode::SERVICE_UNAVAILABLE,
            "gauzy_key_missing",
            &sentence,
        ),
        ListError::NotActive(sentence) => {
            refuse(StatusCode::CONFLICT, "gauzy_not_active", &sentence)
        }
        ListError::Busy(sentence) => refuse(StatusCode::CONFLICT, "gauzy_busy", &sentence),
        ListError::Credentials(sentence) => {
            refuse(StatusCode::CONFLICT, "gauzy_needs_credentials", &sentence)
        }
        ListError::Refused(sentence) => refuse(StatusCode::BAD_GATEWAY, "gauzy_refused", &sentence),
        ListError::Unavailable(sentence) => {
            refuse(StatusCode::BAD_GATEWAY, "gauzy_unavailable", &sentence)
        }
        ListError::Storage(sentence) => service_unavailable(sentence),
    })?;
    Ok(Json(serde_json::json!({
        "employees": listed.employees.iter().map(|employee| serde_json::json!({
            "id": employee.id, "name": employee.name,
        })).collect::<Vec<_>>(),
        "count": listed.employees.len(),
        // Gauzy's own count, and whether every one it counts is listed: a list cut at the
        // client's page bound (or by a Gauzy that pages differently) says so, and the console
        // offers a typed id for anyone not in it.
        "total": listed.total,
        "complete": listed.complete,
    })))
}

async fn connect(
    state: &AppState,
    acting: &Acting,
    body: ConnectBody,
) -> Result<Json<serde_json::Value>, Refusal> {
    let Some(settings) = state.gauzy.as_deref() else {
        return Err((StatusCode::NOT_FOUND, "not found".to_owned()));
    };
    let pool = state
        .pool
        .as_ref()
        .ok_or_else(|| service_unavailable("no database"))?;
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let request = ConnectRequest {
        api_url: body.api_url,
        tenant_id: body.tenant_id,
        organization_id: body.organization_id,
        default_project_id: body.default_project_id,
        refresh_token: body.refresh_token,
    };
    let connected = ever_now_plugin_gauzy::connect::connect(
        &mut conn,
        settings.sealing_key(),
        &settings.transport,
        &acting.owner,
        &request,
        &acting.account.id,
    )
    .await
    .map_err(|error| match error {
        ConnectError::NoKey(sentence) => refuse(
            StatusCode::SERVICE_UNAVAILABLE,
            "gauzy_key_missing",
            &sentence,
        ),
        ConnectError::Invalid(sentence) => {
            refuse(StatusCode::UNPROCESSABLE_ENTITY, "gauzy_invalid", &sentence)
        }
        ConnectError::Refused(sentence) => {
            refuse(StatusCode::UNPROCESSABLE_ENTITY, "gauzy_refused", &sentence)
        }
        ConnectError::Unavailable(sentence) => {
            refuse(StatusCode::BAD_GATEWAY, "gauzy_unavailable", &sentence)
        }
        ConnectError::Conflict(sentence) => {
            refuse(StatusCode::CONFLICT, "gauzy_conflict", &sentence)
        }
        ConnectError::Storage(sentence) => service_unavailable(sentence),
    })?;
    // A connect stores another credential (perhaps for another Gauzy) under the same id: whatever
    // access token this process kept for the old one is dropped, besides being bound to it.
    settings.tokens.forget(&connected.connection.id);
    audit(
        &mut conn,
        acting,
        "gauzy.connect",
        Some(&connected.connection.id),
        &serde_json::json!({
            "api_url": connected.connection.api_url,
            "organization_id": connected.connection.organization_id,
        }),
    )
    .await?;
    Ok(Json(serde_json::json!({
        "connection": connection_json(&connected.connection),
        "employees": connected.employees.iter().map(|employee| serde_json::json!({
            "id": employee.id, "name": employee.name,
        })).collect::<Vec<_>>(),
    })))
}

async fn disconnect(state: &AppState, acting: &Acting) -> Result<Json<serde_json::Value>, Refusal> {
    let pool = state
        .pool
        .as_ref()
        .ok_or_else(|| service_unavailable("no database"))?;
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let connection = store::disconnect(&mut conn, &acting.owner)
        .await
        .map_err(service_unavailable)?
        .ok_or_else(|| {
            refuse(
                StatusCode::NOT_FOUND,
                "gauzy_not_connected",
                "there is no Gauzy connection to disconnect",
            )
        })?;
    if let Some(settings) = state.gauzy.as_deref() {
        settings.tokens.forget(&connection.id);
    }
    audit(
        &mut conn,
        acting,
        "gauzy.disconnect",
        Some(&connection.id),
        &serde_json::json!({}),
    )
    .await?;
    Ok(Json(serde_json::json!({
        "connection": connection_json(&connection),
        "note": "New writes stop. The employee map and every record are kept, so reconnecting \
                 continues without duplicates.",
    })))
}

/// Whether `worker_ref` may be mapped by this owner. An `account` is one of the workspace's own
/// accounts (or the seller itself); members and instances are the names reports use.
async fn mappable(
    conn: &mut sqlx::PgConnection,
    acting: &Acting,
    kind: WorkerKind,
    worker_ref: &str,
) -> Result<(), Refusal> {
    if worker_ref.trim().is_empty() || worker_ref.len() > 200 {
        return Err(refuse(
            StatusCode::UNPROCESSABLE_ENTITY,
            "gauzy_invalid",
            "`worker_ref` must be given, at most 200 characters",
        ));
    }
    if kind != WorkerKind::Account {
        return Ok(());
    }
    let account = ever_now_auth::account_by_handle(conn, worker_ref)
        .await
        .map_err(service_unavailable)?;
    let ours = match (&acting.owner, account) {
        (Owner::Workspace(id), Some(account)) => account.workspace_id.as_deref() == Some(id),
        (Owner::Account(id), Some(account)) => &account.id == id,
        (_, None) => false,
    };
    if ours {
        Ok(())
    } else {
        Err(refuse(
            StatusCode::NOT_FOUND,
            "gauzy_unknown_worker",
            &format!("no account `{worker_ref}` sells under this connection"),
        ))
    }
}

async fn map(
    state: &AppState,
    acting: &Acting,
    body: MappingBody,
) -> Result<Json<serde_json::Value>, Refusal> {
    let Some(kind) = WorkerKind::parse(body.worker_kind.trim()) else {
        return Err(refuse(
            StatusCode::UNPROCESSABLE_ENTITY,
            "gauzy_invalid",
            "`worker_kind` is one of account, member, instance",
        ));
    };
    let employee_id = body.employee_id.trim();
    if employee_id.is_empty() || employee_id.len() > 100 {
        return Err(refuse(
            StatusCode::UNPROCESSABLE_ENTITY,
            "gauzy_invalid",
            "`employee_id` must be a Gauzy employee id",
        ));
    }
    let pool = state
        .pool
        .as_ref()
        .ok_or_else(|| service_unavailable("no database"))?;
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let connection = store::connection_for(&mut conn, &acting.owner)
        .await
        .map_err(service_unavailable)?
        .ok_or_else(|| {
            refuse(
                StatusCode::NOT_FOUND,
                "gauzy_not_connected",
                "connect Gauzy before mapping workers to its employees",
            )
        })?;
    mappable(&mut conn, acting, kind, body.worker_ref.trim()).await?;
    let mapping = Mapping {
        worker_kind: kind,
        worker_ref: body.worker_ref.trim().to_owned(),
        employee_id: employee_id.to_owned(),
        project_id: body
            .project_id
            .map(|project| project.trim().to_owned())
            .filter(|project| !project.is_empty()),
    };
    // The mapping and its audit row commit together, or neither does.
    let mut tx = sqlx::Acquire::begin(&mut *conn)
        .await
        .map_err(service_unavailable)?;
    let released = store::put_mapping(&mut tx, &connection.id, &mapping)
        .await
        .map_err(service_unavailable)?;
    audit(
        &mut tx,
        acting,
        "gauzy.map",
        Some(&connection.id),
        &mapping_json(&mapping),
    )
    .await?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok(Json(serde_json::json!({
        "mapping": mapping_json(&mapping),
        "released": released,
    })))
}

/// Removes one worker's mapping from the owner's feed. A feed only ever reaches its own map, so
/// another seller's or another workspace's mapping is not found, never removed.
async fn unmap(
    state: &AppState,
    acting: &Acting,
    body: RemoveMappingBody,
) -> Result<Json<serde_json::Value>, Refusal> {
    let Some(kind) = WorkerKind::parse(body.worker_kind.trim()) else {
        return Err(refuse(
            StatusCode::UNPROCESSABLE_ENTITY,
            "gauzy_invalid",
            "`worker_kind` is one of account, member, instance",
        ));
    };
    let worker_ref = body.worker_ref.trim();
    if worker_ref.is_empty() || worker_ref.len() > 200 {
        return Err(refuse(
            StatusCode::UNPROCESSABLE_ENTITY,
            "gauzy_invalid",
            "`worker_ref` must be given, at most 200 characters",
        ));
    }
    let pool = state
        .pool
        .as_ref()
        .ok_or_else(|| service_unavailable("no database"))?;
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let connection = store::connection_for(&mut conn, &acting.owner)
        .await
        .map_err(service_unavailable)?
        .ok_or_else(|| {
            refuse(
                StatusCode::NOT_FOUND,
                "gauzy_not_connected",
                "there is no Gauzy connection, so there is no mapping to remove",
            )
        })?;
    // The removal and its audit row commit together, or neither does.
    let mut tx = sqlx::Acquire::begin(&mut *conn)
        .await
        .map_err(service_unavailable)?;
    let removed = store::remove_mapping(&mut tx, &connection.id, kind, worker_ref)
        .await
        .map_err(service_unavailable)?
        .ok_or_else(|| {
            refuse(
                StatusCode::NOT_FOUND,
                "gauzy_unknown_mapping",
                &format!(
                    "no mapping for the {} `{worker_ref}` in this Gauzy feed",
                    kind.token()
                ),
            )
        })?;
    audit(
        &mut tx,
        acting,
        "gauzy.unmap",
        Some(&connection.id),
        &mapping_json(&removed),
    )
    .await?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok(Json(serde_json::json!({
        "removed": mapping_json(&removed),
        "note": "Records already in Gauzy keep the employee they were written under. Records not \
                 yet written wait for a mapping.",
    })))
}

async fn retry(state: &AppState, acting: &Acting) -> Result<Json<serde_json::Value>, Refusal> {
    let pool = state
        .pool
        .as_ref()
        .ok_or_else(|| service_unavailable("no database"))?;
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let connection = store::connection_for(&mut conn, &acting.owner)
        .await
        .map_err(service_unavailable)?
        .ok_or_else(|| {
            refuse(
                StatusCode::NOT_FOUND,
                "gauzy_not_connected",
                "there is no Gauzy connection",
            )
        })?;
    let retried = store::retry_parked(&mut conn, &connection.id)
        .await
        .map_err(service_unavailable)?;
    audit(
        &mut conn,
        acting,
        "gauzy.retry",
        Some(&connection.id),
        &serde_json::json!({ "retried": retried }),
    )
    .await?;
    Ok(Json(serde_json::json!({ "retried": retried })))
}

/// GET `/v1/seller-workspace/gauzy` — the workspace's connection, backlog and what needs a person,
/// with one page of the waiting list (`?attention_after=` / `?attention_before=`).
///
/// # Errors
/// As `seller_workspace::resolve`; `403 console_only` to a credential; `422` for both cursors.
pub async fn workspace_read(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<WaitingQuery>, QueryRejection>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let acting = workspace_acting(&state, &headers, false, "read the Gauzy connection").await?;
    let cursor = waiting_cursor(query)?;
    read(&state, &acting, cursor.as_ref()).await
}

/// GET `/v1/seller-workspace/gauzy/employees` — the Gauzy organisation's employees, for mapping.
///
/// Owners and admins, who make the mappings: members are refused, because every read can spend the
/// connector user's refresh token (Gauzy rotates it) and the list exists to map from.
///
/// # Errors
/// `403` to a credential or a member; `404` with no connection; `409` for a connection that is not
/// active, or while the writer holds it; `502` when Gauzy refuses or does not answer.
pub async fn workspace_employees(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, Refusal> {
    let acting = workspace_acting(&state, &headers, true, "list Gauzy's employees").await?;
    employees(&state, &acting).await
}

/// POST `/v1/seller-workspace/gauzy/mappings/remove` — one worker's time stops going to the Gauzy
/// employee it was mapped to.
///
/// # Errors
/// `403` to a credential or a member; `404` with no connection or no such mapping; `422` for a
/// malformed body.
pub async fn workspace_unmap(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: DeferredJson<RemoveMappingBody>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let acting = workspace_acting(&state, &headers, true, "remove a Gauzy mapping").await?;
    let body = body_after_authority(body)?;
    unmap(&state, &acting, body).await
}

/// PUT `/v1/seller-workspace/gauzy` — connect (or reconnect) the workspace's Gauzy.
///
/// # Errors
/// `403` to a credential or a member; `503 gauzy_key_missing` without `EVER_NOW_GAUZY_SECRET_KEY`;
/// `422` for input Gauzy or this API refuses; `502` when Gauzy does not answer.
pub async fn workspace_connect(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: DeferredJson<ConnectBody>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let acting = workspace_acting(&state, &headers, true, "connect Gauzy").await?;
    let body = body_after_authority(body)?;
    connect(&state, &acting, body).await
}

/// POST `/v1/seller-workspace/gauzy/disconnect` — stop new writes; the map and records stay.
///
/// # Errors
/// `403` to a credential or a member; `404` with no connection.
pub async fn workspace_disconnect(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, Refusal> {
    let acting = workspace_acting(&state, &headers, true, "disconnect Gauzy").await?;
    disconnect(&state, &acting).await
}

/// PUT `/v1/seller-workspace/gauzy/mappings` — map one worker to a Gauzy employee.
///
/// # Errors
/// `403` to a credential or a member; `404` with no connection or for an account of another
/// workspace; `422` for a malformed mapping.
pub async fn workspace_map(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: DeferredJson<MappingBody>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let acting = workspace_acting(&state, &headers, true, "map workers to Gauzy").await?;
    let body = body_after_authority(body)?;
    map(&state, &acting, body).await
}

/// POST `/v1/seller-workspace/gauzy/retry` — send the parked records back to the writer.
///
/// # Errors
/// `403` to a credential or a member; `404` with no connection.
pub async fn workspace_retry(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, Refusal> {
    let acting = workspace_acting(&state, &headers, true, "retry Gauzy records").await?;
    retry(&state, &acting).await
}

/// GET `/v1/my/gauzy` — a seller's own connection (a seller with no workspace), with one page of
/// the waiting list as [`workspace_read`].
///
/// # Errors
/// `401` signed out; `403` to an API key; `422` for both cursors.
pub async fn my_read(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<WaitingQuery>, QueryRejection>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let acting = my_acting(&state, &headers, "read the Gauzy connection").await?;
    let cursor = waiting_cursor(query)?;
    read(&state, &acting, cursor.as_ref()).await
}

/// GET `/v1/my/gauzy/employees` — the seller's Gauzy organisation's employees.
///
/// # Errors
/// As [`workspace_employees`], with `401`/`403` as [`my_read`].
pub async fn my_employees(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, Refusal> {
    let acting = my_acting(&state, &headers, "list Gauzy's employees").await?;
    employees(&state, &acting).await
}

/// POST `/v1/my/gauzy/mappings/remove`.
///
/// # Errors
/// As [`workspace_unmap`], with `401`/`403` as [`my_read`].
pub async fn my_unmap(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: DeferredJson<RemoveMappingBody>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let acting = my_acting(&state, &headers, "remove a Gauzy mapping").await?;
    let body = body_after_authority(body)?;
    unmap(&state, &acting, body).await
}

/// PUT `/v1/my/gauzy` — connect (or reconnect) the seller's own Gauzy.
///
/// # Errors
/// As [`workspace_connect`], with `401`/`403` as [`my_read`].
pub async fn my_connect(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: DeferredJson<ConnectBody>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let acting = my_acting(&state, &headers, "connect Gauzy").await?;
    let body = body_after_authority(body)?;
    connect(&state, &acting, body).await
}

/// POST `/v1/my/gauzy/disconnect`.
///
/// # Errors
/// As [`workspace_disconnect`], with `401`/`403` as [`my_read`].
pub async fn my_disconnect(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, Refusal> {
    let acting = my_acting(&state, &headers, "disconnect Gauzy").await?;
    disconnect(&state, &acting).await
}

/// PUT `/v1/my/gauzy/mappings`.
///
/// # Errors
/// As [`workspace_map`], with `401`/`403` as [`my_read`].
pub async fn my_map(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: DeferredJson<MappingBody>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let acting = my_acting(&state, &headers, "map workers to Gauzy").await?;
    let body = body_after_authority(body)?;
    map(&state, &acting, body).await
}

/// POST `/v1/my/gauzy/retry`.
///
/// # Errors
/// As [`workspace_retry`], with `401`/`403` as [`my_read`].
pub async fn my_retry(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, Refusal> {
    let acting = my_acting(&state, &headers, "retry Gauzy records").await?;
    retry(&state, &acting).await
}

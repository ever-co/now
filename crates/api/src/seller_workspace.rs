// SPDX-License-Identifier: Apache-2.0
//! `/v1/seller-workspace` — the seller workspace and its full listing API (spec 034, ruling D120).
//!
//! # Two callers, one surface
//!
//! A provider's **Ever Ops instance** calls these routes with a workspace credential
//! (`Authorization: Bearer ever_now_ws_…`), and the provider's **people** call the same routes from the
//! console with their own session. Every action exists once and is reachable both ways (FR-022): the
//! console overrides whatever the API wrote, and the next pull returns the console's value.
//!
//! # Who may do what
//!
//! - A **credential** acts within its scopes ([`Scope`]) and nowhere else. It never mints, widens or
//!   rotates credentials, attaches payees, changes membership or retires a handle: those answer
//!   `403 console_only` to it here, and every route OUTSIDE this module refuses it before any lookup
//!   (`crate::auth::request_actor`, FR-012).
//! - A **person** acts by role: owners and admins write what a credential writes; members read.
//!   Owner-only actions (credentials, members, ownership) require an enrolled owner's code in
//!   the `Ever-Now-Second-Factor` header (FR-049).
//!
//! # Tenancy is a WHERE clause, not a check after the fact
//!
//! Every lookup of an account, credential or member is scoped by the caller's workspace id inside
//! the query itself, and a miss answers `404` whether the id exists elsewhere or nowhere (FR-013).
//! The tenancy suite proves it with a deliberately dirty resolver that must fail.
//!
//! # Writes land where the console's land
//!
//! Profile and listing writes call `profiles::save_profile_for` and `market::upsert_listing_for` —
//! the bodies of `PUT /v1/my/profile` and `PUT /v1/sellers/{seller}/listing`, not copies of them —
//! so the same validation, screening, write-once kind, minimum sale and round freeze apply (FR-023).

use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use ever_now_auth::{
    Account,
    workspace::{
        self, ACCOUNT_CREATIONS_PER_MINUTE, ACTION_ACCOUNT_CREATE, ActorKind, MAX_ACCOUNTS, Role,
        Scope, WRITES_PER_MINUTE, Workspace,
    },
};
use ever_now_core::EverNowError;
use serde::Deserialize;
use sqlx::{Acquire as _, Row as _};
use time::OffsetDateTime;

use crate::{AppState, auth::Credential};

pub mod payees;
pub mod readback;
pub mod trials;
pub mod usage;

type Refusal = (StatusCode, String);

/// A refusal on its way out, carrying the one header a refusal here can need (`Retry-After` on a
/// rate limit). Small on purpose: handlers return it by value on every refused path.
#[derive(Debug)]
pub struct Refused {
    status: StatusCode,
    body: String,
    retry_after: bool,
}

impl From<Refusal> for Refused {
    fn from((status, body): Refusal) -> Self {
        Self {
            status,
            body,
            retry_after: false,
        }
    }
}

impl IntoResponse for Refused {
    fn into_response(self) -> Response {
        let mut response = (self.status, self.body).into_response();
        if self.retry_after {
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
        }
        response
    }
}

/// Whether the seller behind `handle` was deactivated by its workspace (spec 034 US9.2).
///
/// A deactivated seller leaves every public surface: its profile and market answer exactly as a
/// handle with no card or no listing does — the same `404`, so the switch is not an oracle — and no
/// one can pay rank onto it. Reversible: reactivating restores all of it.
///
/// # Errors
/// The storage error, for the caller's own `503`.
pub(crate) async fn is_deactivated(
    conn: &mut sqlx::PgConnection,
    handle: &str,
) -> Result<bool, sqlx::Error> {
    let deactivated: Option<bool> =
        sqlx::query_scalar("SELECT deactivated_at IS NOT NULL FROM account WHERE handle = $1")
            .bind(handle)
            .fetch_optional(&mut *conn)
            .await?;
    Ok(deactivated.unwrap_or(false))
}

/// [`is_deactivated`] for a set of handles at once: the ones whose account is deactivated. One
/// query, for a board filter that must not ask per row (spec 036 FR-016).
///
/// # Errors
/// The storage failure.
pub(crate) async fn deactivated_among(
    conn: &mut sqlx::PgConnection,
    handles: &[String],
) -> Result<std::collections::HashSet<String>, sqlx::Error> {
    if handles.is_empty() {
        return Ok(std::collections::HashSet::new());
    }
    let rows: Vec<String> = sqlx::query_scalar(
        "SELECT handle FROM account WHERE handle = ANY($1) AND deactivated_at IS NOT NULL",
    )
    .bind(handles)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows.into_iter().collect())
}

/// Refuses a NEW sale of `handle` when its workspace closed its selling (spec 034): a deactivated
/// account (US9.2) answers exactly as a seller with no listing, and an account of a staff-suspended
/// workspace (FR-051, the D78 §2 posture) takes no new sale while its owner can still read
/// everything. Sales already made are untouched. Every lane that opens a sale calls this.
///
/// # Errors
/// `404` for a deactivated seller; `409 seller_not_selling` for a suspended workspace's account;
/// `503` on storage failure.
pub(crate) async fn refuse_closed_seller(
    conn: &mut sqlx::PgConnection,
    handle: &str,
) -> Result<(), Refusal> {
    let row: Option<(bool, bool)> = sqlx::query_as(
        "SELECT a.deactivated_at IS NOT NULL, COALESCE(w.suspended_at IS NOT NULL, FALSE)
           FROM account a LEFT JOIN workspace w ON w.id = a.workspace_id
          WHERE a.handle = $1",
    )
    .bind(handle)
    .fetch_optional(&mut *conn)
    .await
    .map_err(service_unavailable)?;
    match row {
        Some((true, _)) => Err((
            StatusCode::NOT_FOUND,
            format!("seller `{handle}` lists no time"),
        )),
        Some((false, true)) => Err(refuse(
            StatusCode::CONFLICT,
            "seller_not_selling",
            &format!("`{handle}` is not taking new sales right now"),
        )),
        _ => Ok(()),
    }
}

/// [`refuse_closed_seller`] for a lane that may or may not name a seller, on its own connection.
///
/// # Errors
/// As [`refuse_closed_seller`].
pub(crate) async fn refuse_closed_seller_named(
    state: &AppState,
    handle: Option<&str>,
) -> Result<(), Refusal> {
    let (Some(handle), Some(pool)) = (handle, state.pool.as_ref()) else {
        return Ok(());
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    refuse_closed_seller(&mut conn, handle).await
}

/// The header a person names their workspace in when they belong to more than one (FR-016).
pub const WORKSPACE_HEADER: &str = "ever-now-workspace";

/// The header an owner's second-factor code travels in on owner-only actions (FR-049).
pub const SECOND_FACTOR_HEADER: &str = "ever-now-second-factor";

fn service_unavailable<E: core::fmt::Display>(error: E) -> Refusal {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

/// A refusal in this API's shape: a machine-readable code first, then a sentence for a person.
fn refuse(status: StatusCode, code: &str, sentence: &str) -> Refusal {
    (status, format!("{code}: {sentence}"))
}

fn rfc3339(at: OffsetDateTime) -> String {
    at.format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

/// Who is calling, resolved against one workspace.
#[derive(Debug, Clone)]
pub struct Caller {
    /// The workspace every lookup in this request is scoped by.
    pub workspace: Workspace,
    /// The credential or the person.
    pub who: Who,
}

/// The two kinds of caller.
#[derive(Debug, Clone)]
pub enum Who {
    /// A workspace credential, with its scopes.
    Credential {
        /// The credential row.
        id: String,
        /// Its name, for refusals.
        name: String,
        /// What it may do.
        scopes: Vec<Scope>,
    },
    /// A signed-in member of the workspace.
    Person {
        /// Their own account.
        account: Account,
        /// Their role in this workspace.
        role: Role,
    },
}

impl Caller {
    fn actor_kind(&self) -> ActorKind {
        match self.who {
            Who::Credential { .. } => ActorKind::Credential,
            Who::Person { .. } => ActorKind::Session,
        }
    }

    fn actor_id(&self) -> &str {
        match &self.who {
            Who::Credential { id, .. } => id,
            Who::Person { account, .. } => &account.id,
        }
    }

    /// The `source` a write by this caller is reported under (`listing.updated`, the pull).
    fn source(&self) -> &'static str {
        match self.who {
            Who::Credential { .. } => "workspace_api",
            Who::Person { .. } => "console",
        }
    }

    /// Admits a write under `scope`: a credential must hold it; a person must be an owner or admin;
    /// nobody writes into a suspended workspace (FR-051).
    fn require_write(&self, scope: Scope) -> Result<(), Refusal> {
        if self.workspace.suspended_at.is_some() {
            return Err(suspended());
        }
        match &self.who {
            Who::Credential { name, scopes, .. } => {
                if scopes.contains(&scope) {
                    Ok(())
                } else {
                    Err(refuse(
                        StatusCode::FORBIDDEN,
                        "missing_scope",
                        &format!(
                            "the credential `{name}` does not hold the `{}` scope. The workspace \
                             owner mints a credential with it in the console.",
                            scope.token()
                        ),
                    ))
                }
            }
            // D78 §2: a suspended person may read, never change what is offered — the same rule
            // the console's own listing route enforces through `require_own_handle`.
            Who::Person { account, role } if role.can_write() => {
                crate::auth::refuse_suspended(account, "change what this workspace offers")
                    .map_or(Ok(()), Err)
            }
            Who::Person { .. } => Err(refuse(
                StatusCode::FORBIDDEN,
                "role_read_only",
                "members of a workspace read; owners and admins make changes",
            )),
        }
    }

    /// The signed-in person behind a console read any member may make; a credential is refused.
    pub(crate) fn signed_in_person(&self, action: &str) -> Result<&Account, Refusal> {
        match &self.who {
            Who::Credential { name, .. } => Err(refuse(
                StatusCode::FORBIDDEN,
                "console_only",
                &format!("the credential `{name}` cannot {action}"),
            )),
            Who::Person { account, .. } => Ok(account),
        }
    }

    /// The signed-in person behind a console-only action: an owner or admin, or the owner alone.
    pub(crate) fn console_person(
        &self,
        action: &str,
        owner_only: bool,
    ) -> Result<&Account, Refusal> {
        match &self.who {
            Who::Credential { name, .. } => Err(refuse(
                StatusCode::FORBIDDEN,
                "console_only",
                &format!(
                    "the credential `{name}` cannot {action}. Credentials, payees, members and \
                     handle retirement are managed by the workspace owner, signed in, in the \
                     console — a credential must never be able to widen itself."
                ),
            )),
            Who::Person { account, role } => {
                let allowed = if owner_only {
                    *role == Role::Owner
                } else {
                    role.can_write()
                };
                if allowed {
                    crate::auth::refuse_suspended(account, action).map_or(Ok(account), Err)
                } else if owner_only {
                    Err(refuse(
                        StatusCode::FORBIDDEN,
                        "owner_only",
                        &format!("only the workspace owner can {action}"),
                    ))
                } else {
                    Err(refuse(
                        StatusCode::FORBIDDEN,
                        "role_read_only",
                        "members of a workspace read; owners and admins make changes",
                    ))
                }
            }
        }
    }
}

fn suspended() -> Refusal {
    refuse(
        StatusCode::FORBIDDEN,
        "workspace_suspended",
        "this workspace is suspended: its credentials are refused and its accounts take no new \
         sales. The owner can still read everything in the console.",
    )
}

/// Resolves the caller of a `/v1/seller-workspace` route.
///
/// # Errors
/// `400` for an ambiguous request or a person in several workspaces who named none; `401` without
/// a live credential or session; `403` for an operator key, or for any credential of a suspended
/// workspace; `404` for a workspace the person does not belong to.
pub async fn resolve(state: &AppState, headers: &HeaderMap) -> Result<Caller, Refusal> {
    let credential = crate::auth::classified_credential(headers)?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let now = OffsetDateTime::now_utc();
    match credential {
        None => Err((
            StatusCode::UNAUTHORIZED,
            "sign in, or present a workspace credential (Authorization: Bearer ever_now_ws_…)"
                .to_owned(),
        )),
        Some(Credential::Key(_)) => Err(refuse(
            StatusCode::FORBIDDEN,
            "key_not_accepted",
            "an API key acts as one account on the buy side. The seller workspace takes a \
             workspace credential or a signed-in member.",
        )),
        Some(Credential::Workspace(raw)) => {
            let identity = workspace::credential_identity(&mut conn, &raw, now)
                .await
                .map_err(service_unavailable)?
                .ok_or((
                    StatusCode::UNAUTHORIZED,
                    "this workspace credential is unknown or revoked".to_owned(),
                ))?;
            if identity.workspace.suspended_at.is_some() {
                return Err(suspended());
            }
            Ok(Caller {
                workspace: identity.workspace,
                who: Who::Credential {
                    id: identity.credential_id,
                    name: identity.name,
                    scopes: identity.scopes,
                },
            })
        }
        Some(Credential::Session(token)) => {
            let account = ever_now_auth::session_account(&mut conn, &token, now)
                .await
                .map_err(service_unavailable)?
                .ok_or((
                    StatusCode::UNAUTHORIZED,
                    "your session has ended: sign in again".to_owned(),
                ))?;
            let named = headers
                .get(WORKSPACE_HEADER)
                .and_then(|value| value.to_str().ok())
                .map(str::trim)
                .filter(|value| !value.is_empty());
            let memberships = workspace::workspaces_of(&mut conn, &account.id)
                .await
                .map_err(service_unavailable)?;
            let chosen = match named {
                Some(id) => memberships.into_iter().find(|(ws, _)| ws.id == id),
                None if memberships.len() > 1 => {
                    return Err(refuse(
                        StatusCode::BAD_REQUEST,
                        "workspace_required",
                        "you belong to more than one workspace; name one in the Ever-Now-Workspace \
                         header",
                    ));
                }
                None => memberships.into_iter().next(),
            };
            let (workspace, role) = chosen.ok_or_else(|| {
                refuse(
                    StatusCode::NOT_FOUND,
                    "workspace_not_found",
                    "no such workspace among the ones you belong to",
                )
            })?;
            Ok(Caller {
                workspace,
                who: Who::Person { account, role },
            })
        }
    }
}

/// The per-workspace write budget (FR-021), counted from the audit log so it holds across replicas.
async fn refuse_over_rate(
    conn: &mut sqlx::PgConnection,
    workspace_id: &str,
    action: Option<&str>,
    limit: i64,
    now: OffsetDateTime,
) -> Result<(), Refused> {
    let used = workspace::writes_in_last_minute(conn, workspace_id, action, now)
        .await
        .map_err(|error| Refused::from(service_unavailable(error)))?;
    if used >= limit {
        let (status, body) = refuse(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            &format!(
                "this workspace made {used} such writes in the last minute; the limit is {limit}. \
                 Retry after the minute."
            ),
        );
        return Err(Refused {
            status,
            body,
            retry_after: true,
        });
    }
    Ok(())
}

/// Authentication and ownership have already been checked by `console_person`. Only an
/// unenrolled, non-staff owner may omit the code. Never treat a missing key, a failed read
/// or a supplied stale code as opting out. Replacing a live factor always uses the strict path.
async fn check_owner_factor(
    state: &AppState,
    headers: &HeaderMap,
    owner: &Account,
) -> Result<(), Refusal> {
    if !headers.contains_key(SECOND_FACTOR_HEADER) {
        let Some(pool) = state.pool.as_ref() else {
            return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
        };
        let mut conn = pool.acquire().await.map_err(service_unavailable)?;
        let enrolled = ever_now_auth::staff::factor_state(&mut conn, &owner.id)
            .await
            .map_err(service_unavailable)?
            .is_some_and(|factor| factor.is_enrolled());
        if !enrolled
            && !ever_now_auth::scopes::holds_live_grant(&mut conn, &owner.id)
                .await
                .map_err(service_unavailable)?
        {
            return Ok(());
        }
    }
    require_second_factor(state, headers, owner).await
}

/// Checks the owner's second factor for an owner-only action, in its OWN transaction committed on
/// both paths — a wrong code must be counted (D97 §1.3's lockout), and a right one must advance the
/// replay step whether or not the action that follows succeeds.
async fn require_second_factor(
    state: &AppState,
    headers: &HeaderMap,
    owner: &Account,
) -> Result<(), Refusal> {
    let Some(key) = state.totp_key.as_deref() else {
        return Err(refuse(
            StatusCode::FORBIDDEN,
            "second_factor_unavailable",
            "This account requires a second factor. The server cannot verify it without EVER_NOW_TOTP_KEY.",
        ));
    };
    let code = headers
        .get(SECOND_FACTOR_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            refuse(
                StatusCode::FORBIDDEN,
                "second_factor_required",
                "this owner-only action needs your second factor: send the current code in the \
                 Ever-Now-Second-Factor header",
            )
        })?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let verdict =
        ever_now_auth::staff::verify_code(&mut tx, key, &owner.id, code, OffsetDateTime::now_utc())
            .await;
    // Commit on BOTH paths: a failure's counter and a success's step advance must both stick.
    tx.commit().await.map_err(service_unavailable)?;
    match verdict {
        Ok(_) => Ok(()),
        Err(EverNowError::NotFound(_)) => Err(refuse(
            StatusCode::FORBIDDEN,
            "second_factor_required",
            "enrol a second factor first (POST /v1/my/second-factor/enrol), then send its code in \
             the Ever-Now-Second-Factor header",
        )),
        Err(EverNowError::TooMany(message)) => Err((StatusCode::TOO_MANY_REQUESTS, message)),
        Err(EverNowError::Invalid(_) | EverNowError::Forbidden(_)) => Err(refuse(
            StatusCode::FORBIDDEN,
            "second_factor_invalid",
            "that second-factor code is wrong or already used",
        )),
        Err(other) => Err(service_unavailable(other)),
    }
}

// ── GET / ─────────────────────────────────────────────────────────────────────

/// GET `/v1/seller-workspace` — the workspace, its size, and what the caller may do.
///
/// # Errors
/// As [`resolve`]; `503` without a database.
pub async fn overview(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, Refusal> {
    let caller = resolve(&state, &headers).await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let accounts = workspace::owned_account_count(&mut conn, &caller.workspace.id)
        .await
        .map_err(service_unavailable)?;
    let ws = &caller.workspace;
    let caller_json = match &caller.who {
        Who::Credential { name, scopes, .. } => serde_json::json!({
            "kind": "credential",
            "name": name,
            "scopes": scopes.iter().map(|scope| scope.token()).collect::<Vec<_>>(),
        }),
        Who::Person { account, role } => {
            // Staff manage their factor on the admin site, including initial enrolment.
            let staff = ever_now_auth::scopes::holds_live_grant(&mut conn, &account.id)
                .await
                .map_err(service_unavailable)?;
            let factor = ever_now_auth::staff::factor_state(&mut conn, &account.id)
                .await
                .map_err(service_unavailable)?;
            let enrolled = factor
                .as_ref()
                .is_some_and(ever_now_auth::staff::FactorState::is_enrolled);
            // How many recovery codes this person can spend (spec 047 FR-010): a count, so the
            // console can say it beside the form that spends one. Never a code. A factor that is
            // off has none that can be spent, whatever its last set still holds.
            let recovery_codes_left = factor
                .filter(|_| enrolled)
                .map_or(0, |factor| factor.recovery_codes_remaining);
            serde_json::json!({
                "kind": "session",
                "role": role.token(),
                "second_factor": {
                    "available": state.totp_key.is_some(),
                    "staff": staff,
                    "enrolled": enrolled,
                    "recovery_codes_left": recovery_codes_left,
                },
            })
        }
    };
    Ok(Json(serde_json::json!({
        "workspace": workspace_json(ws),
        "accounts": accounts,
        "limits": { "accounts": MAX_ACCOUNTS, "account_creations_per_minute": ACCOUNT_CREATIONS_PER_MINUTE,
                    "writes_per_minute": WRITES_PER_MINUTE },
        "payees": payees::workspace_payees_json(&mut conn, &state, &caller).await?,
        "caller": caller_json,
    })))
}

fn workspace_json(ws: &Workspace) -> serde_json::Value {
    serde_json::json!({
        "id": ws.id,
        "name": ws.name,
        "platform_entity": ws.platform_entity,
        "created_at": rfc3339(ws.created_at),
        "suspended": ws.suspended_at.is_some(),
        // False only for a workspace staff provisioned whose owner has not accepted yet (spec 045).
        "seller_terms_accepted": ws.tos_accepted_at.is_some(),
    })
}

// ── accounts ──────────────────────────────────────────────────────────────────

/// Paging for `GET /accounts`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    /// The last account id of the previous page.
    #[serde(default)]
    pub cursor: Option<String>,
    /// Page size, 1–200 (default 100).
    #[serde(default)]
    pub limit: Option<i64>,
}

async fn account_json(
    conn: &mut sqlx::PgConnection,
    state: &AppState,
    workspace: &Workspace,
    owned: &workspace::OwnedAccount,
) -> Result<serde_json::Value, Refusal> {
    let payee =
        payees::account_payee_id(&mut *conn, state, &workspace.platform_entity, &owned.id).await?;
    let listing = match owned.handle.as_deref() {
        Some(handle) => ever_now_plugin_auction::store::read_listing(&mut *conn, handle)
            .await
            .map_err(service_unavailable)?,
        None => None,
    };
    let profile_version = match owned.handle.as_deref() {
        Some(handle) => ever_now_plugin_profiles::store::owner_profile(&mut *conn, handle)
            .await
            .map_err(service_unavailable)?
            .map(|(card, _)| card.version),
        None => None,
    };
    Ok(serde_json::json!({
        "id": owned.id,
        "handle": owned.handle,
        "kind": owned.kind,
        "paused": listing.as_ref().is_some_and(|listing| listing.paused),
        "deactivated": owned.deactivated_at.is_some(),
        "suspended": owned.suspended_at.is_some(),
        "created_at": rfc3339(owned.created_at),
        "profile_version": profile_version,
        "listing_version": listing.as_ref().map(listing_version),
        // Where its payouts go (FR-029): the attached payee it is routed to, or null.
        "payee": payee,
    }))
}

/// GET `/v1/seller-workspace/accounts` — the workspace's accounts, a page at a time.
///
/// # Errors
/// As [`resolve`].
pub async fn list_accounts(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(page): Query<Page>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let caller = resolve(&state, &headers).await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let limit = page.limit.unwrap_or(100).clamp(1, 200);
    let owned = workspace::owned_accounts(
        &mut conn,
        &caller.workspace.id,
        page.cursor.as_deref(),
        limit,
    )
    .await
    .map_err(service_unavailable)?;
    let mut accounts = Vec::with_capacity(owned.len());
    for account in &owned {
        accounts.push(account_json(&mut conn, &state, &caller.workspace, account).await?);
    }
    let next_cursor = (i64::try_from(owned.len()).unwrap_or(i64::MAX) == limit)
        .then(|| owned.last().map(|last| last.id.clone()))
        .flatten();
    Ok(Json(
        serde_json::json!({ "accounts": accounts, "next_cursor": next_cursor }),
    ))
}

async fn owned_or_404(
    conn: &mut sqlx::PgConnection,
    caller: &Caller,
    account_id: &str,
) -> Result<workspace::OwnedAccount, Refusal> {
    workspace::owned_account(conn, &caller.workspace.id, account_id)
        .await
        .map_err(service_unavailable)?
        .ok_or_else(|| {
            refuse(
                StatusCode::NOT_FOUND,
                "account_not_found",
                "no such account in this workspace",
            )
        })
}

/// D78 §2 for a workspace-owned account: staff suspended it, so what it offers cannot change.
fn refuse_owned_suspended(owned: &workspace::OwnedAccount) -> Result<(), Refusal> {
    if owned.suspended_at.is_some() {
        return Err(refuse(
            StatusCode::FORBIDDEN,
            "account_suspended",
            "this seller account is suspended; its profile and listing cannot be changed until \
             the suspension is lifted",
        ));
    }
    Ok(())
}

fn handle_of(owned: &workspace::OwnedAccount) -> Result<&str, Refusal> {
    owned.handle.as_deref().ok_or_else(|| {
        (
            StatusCode::CONFLICT,
            "this account holds no handle".to_owned(),
        )
    })
}

/// GET `/v1/seller-workspace/accounts/{id}`.
///
/// # Errors
/// As [`resolve`]; `404` for an account outside the workspace.
pub async fn get_account(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(account_id): Path<String>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let caller = resolve(&state, &headers).await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let owned = owned_or_404(&mut conn, &caller, &account_id).await?;
    Ok(Json(
        account_json(&mut conn, &state, &caller.workspace, &owned).await?,
    ))
}

/// The body of `POST /v1/seller-workspace/accounts`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateAccountBody {
    /// The one handle the account sells under.
    pub handle: String,
    /// `human`, `agent` or `team` (Feature 030); declared once, write-once.
    pub kind: String,
    /// The name above the market; absent renders `@handle`.
    #[serde(default)]
    pub display_name: Option<String>,
    /// The caller's key for this creation; reuse it on retry.
    pub idempotency_key: String,
}

/// POST `/v1/seller-workspace/accounts` — create a workspace-owned seller account, idempotently on
/// `(workspace, handle)` (FR-019).
///
/// # Errors
/// As [`resolve`]; `403 missing_scope` without `accounts.write`; `409 handle_taken`,
/// `handle_under_review`, `seller_kind_mismatch`, `idempotency_mismatch`; `422` for an inadmissible
/// handle or kind; `429` over the creation rate; `503` without a database.
pub async fn create_account(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: crate::auth::DeferredJson<CreateAccountBody>,
) -> Result<Response, Refused> {
    let caller = resolve(&state, &headers).await?;
    caller.require_write(Scope::AccountsWrite)?;
    let body = crate::auth::body_after_authority(body)?;
    // Refusals come back as full responses: a rate-limit refusal carries its Retry-After header.
    let (status, value) = create_account_for(&state, &caller, body).await?;
    Ok((status, Json(value)).into_response())
}

#[expect(
    clippy::too_many_lines,
    reason = "one creation, in the order its checks must run; split, the order is the first casualty"
)]
async fn create_account_for(
    state: &AppState,
    caller: &Caller,
    body: CreateAccountBody,
) -> Result<(StatusCode, serde_json::Value), Refused> {
    let refusal = Refused::from;
    let Some(pool) = state.pool.as_ref() else {
        return Err(refusal((
            StatusCode::SERVICE_UNAVAILABLE,
            "no database".to_owned(),
        )));
    };
    let handle = body.handle.trim().to_lowercase();
    let kind = body.kind.trim().to_owned();
    if !ever_now_plugin_profiles::store::PROFILE_KINDS.contains(&kind.as_str()) {
        return Err(refusal(refuse(
            StatusCode::UNPROCESSABLE_ENTITY,
            "unknown_kind",
            &format!(
                "`{kind}` is not a seller kind this market sells under; use one of: {}",
                ever_now_plugin_profiles::store::PROFILE_KINDS.join(", ")
            ),
        )));
    }
    let key = body.idempotency_key.trim().to_owned();
    if key.is_empty() || key.chars().count() > 200 {
        return Err(refusal(refuse(
            StatusCode::UNPROCESSABLE_ENTITY,
            "idempotency_key_required",
            "send an idempotency_key of 1–200 characters and reuse it on every retry",
        )));
    }
    // The card's own rules, BEFORE anything is written: a name the card would refuse must refuse
    // the creation, never leave an account behind with no card (FR-019's "changes nothing").
    let display_name = body
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty());
    ever_now_plugin_profiles::store::validate_profile(display_name, None, None, None, &kind, 1)
        .map_err(|error| refusal((StatusCode::UNPROCESSABLE_ENTITY, error.to_string())))?;
    let now = OffsetDateTime::now_utc();
    let mut conn = pool
        .acquire()
        .await
        .map_err(|e| refusal(service_unavailable(e)))?;
    let mut tx = conn
        .begin()
        .await
        .map_err(|e| refusal(service_unavailable(e)))?;
    // Serialise on the handle, then on the key, for the rest of this transaction. Two identical
    // requests at once otherwise both miss the replay read below, and the loser answers
    // `409 handle_taken` (or a 503 off the key's UNIQUE) where FR-019 promises the replay. Handle
    // before key in every request, so two requests can never hold them in opposite orders.
    for lock in [
        format!("ws-account:{}:{handle}", caller.workspace.id),
        format!("ws-key:{}:{key}", caller.workspace.id),
    ] {
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(&lock)
            .execute(&mut *tx)
            .await
            .map_err(|e| refusal(service_unavailable(e)))?;
    }

    // ── replay ────────────────────────────────────────────────────────────────
    let earlier = workspace::earlier_request(&mut tx, &caller.workspace.id, &handle, &key)
        .await
        .map_err(|e| refusal(service_unavailable(e)))?;
    if let Some(by_key) = earlier.iter().find(|r| r.idempotency_key == key)
        && by_key.handle != handle
    {
        return Err(refusal(refuse(
            StatusCode::CONFLICT,
            "idempotency_mismatch",
            &format!(
                "this idempotency_key already created `{}`; a key names one creation",
                by_key.handle
            ),
        )));
    }
    if let Some(by_handle) = earlier.iter().find(|r| r.handle == handle) {
        if by_handle.kind != kind {
            return Err(refusal(refuse(
                StatusCode::CONFLICT,
                "seller_kind_mismatch",
                &format!(
                    "`{handle}` was created as `{}`; a seller's kind is declared once",
                    by_handle.kind
                ),
            )));
        }
        let account_id = by_handle.account_id.clone();
        tx.commit()
            .await
            .map_err(|e| refusal(service_unavailable(e)))?;
        drop(conn);
        // A different display name on replay is a profile write, not an identity change; an
        // unchanged one writes nothing at all.
        apply_display_name(state, caller, &account_id, &handle, &kind, display_name).await?;
        let mut conn = pool
            .acquire()
            .await
            .map_err(|e| refusal(service_unavailable(e)))?;
        let owned = owned_or_404(&mut conn, caller, &account_id)
            .await
            .map_err(refusal)?;
        let value = account_json(&mut conn, state, &caller.workspace, &owned)
            .await
            .map_err(refusal)?;
        return Ok((StatusCode::OK, value));
    }

    // ── a new account ─────────────────────────────────────────────────────────
    refuse_over_rate(
        &mut tx,
        &caller.workspace.id,
        Some(ACTION_ACCOUNT_CREATE),
        ACCOUNT_CREATIONS_PER_MINUTE,
        now,
    )
    .await?;
    let count = workspace::owned_account_count(&mut tx, &caller.workspace.id)
        .await
        .map_err(|e| refusal(service_unavailable(e)))?;
    if count >= MAX_ACCOUNTS {
        return Err(refusal(refuse(
            StatusCode::CONFLICT,
            "workspace_full",
            &format!("a workspace holds at most {MAX_ACCOUNTS} accounts"),
        )));
    }
    // The claim path's own checks, in its order: well-formedness and retirement before a model call.
    if !ever_now_core::is_claimable_handle(&handle) {
        return Err(refusal((
            StatusCode::UNPROCESSABLE_ENTITY,
            "handles are 3–30 characters, lowercase letter first, letters/digits/hyphens; reserved \
             names are pages, never sellers"
                .to_owned(),
        )));
    }
    if ever_now_auth::handle_retirement(&mut tx, &handle)
        .await
        .map_err(|e| refusal(service_unavailable(e)))?
        .is_some()
    {
        return Err(refusal((
            StatusCode::UNPROCESSABLE_ENTITY,
            "handle_gone".to_owned(),
        )));
    }
    if ever_now_auth::account_by_handle(&mut tx, &handle)
        .await
        .map_err(|e| refusal(service_unavailable(e)))?
        .is_some()
    {
        return Err(refusal(refuse(
            StatusCode::CONFLICT,
            "handle_taken",
            "that handle is taken",
        )));
    }
    let submission = ever_now_plugin_moderation_ai::store::NewSubmission::new(
        ever_now_moderation_api::Surface::Handle,
        "handle",
        &handle,
        &handle,
    );
    let decision = crate::moderation::decide(state, &mut tx, &submission)
        .await
        .map_err(refusal)?;
    crate::moderation::record(state, &mut tx, &submission, &decision, now)
        .await
        .map_err(refusal)?;
    if !decision.publishes() {
        // The review row is the only thing that can ever unblock this name: it commits, the
        // account does not exist.
        tx.commit()
            .await
            .map_err(|e| refusal(service_unavailable(e)))?;
        return Err(refusal(refuse(
            StatusCode::CONFLICT,
            "handle_under_review",
            &crate::moderation::held_message(ever_now_moderation_api::Surface::Handle),
        )));
    }
    let account_id = match workspace::create_owned_account(
        &mut tx,
        &caller.workspace.id,
        &handle,
        &kind,
        &key,
        now,
    )
    .await
    {
        Ok(id) => id,
        Err(EverNowError::Invalid(message)) if message.contains("taken") => {
            return Err(refusal(refuse(
                StatusCode::CONFLICT,
                "handle_taken",
                &message,
            )));
        }
        Err(EverNowError::Invalid(message)) => {
            return Err(refusal((StatusCode::UNPROCESSABLE_ENTITY, message)));
        }
        Err(other) => return Err(refusal(service_unavailable(other))),
    };
    workspace::audit(
        &mut tx,
        &caller.workspace.id,
        caller.actor_kind(),
        caller.actor_id(),
        ACTION_ACCOUNT_CREATE,
        Some(&account_id),
        &serde_json::json!({ "handle": handle, "kind": kind }),
        now,
    )
    .await
    .map_err(|e| refusal(service_unavailable(e)))?;
    tx.commit()
        .await
        .map_err(|e| refusal(service_unavailable(e)))?;
    drop(conn);

    // The declared kind lands on the card through the console's own save, so it is write-once from
    // the first write and screened like any name (FR-009, FR-023). The name was validated above, so
    // only a storage failure can separate the two — and a replay heals that, because it writes a
    // missing card.
    apply_display_name(state, caller, &account_id, &handle, &kind, display_name).await?;
    let mut conn = pool
        .acquire()
        .await
        .map_err(|e| refusal(service_unavailable(e)))?;
    let owned = owned_or_404(&mut conn, caller, &account_id)
        .await
        .map_err(refusal)?;
    let value = account_json(&mut conn, state, &caller.workspace, &owned)
        .await
        .map_err(refusal)?;
    Ok((StatusCode::CREATED, value))
}

/// Writes the card's kind and display name through the console's own save, preserving everything
/// else the card holds — its bio, tagline, intake line, concurrency, links and private access record
/// — so a creation replay that renames an account never wipes what was pushed to its profile.
///
/// A replay of an unchanged creation writes nothing at all (`detect_noop`), and a real change is
/// audited in the save's own transaction.
async fn apply_display_name(
    state: &AppState,
    caller: &Caller,
    account_id: &str,
    handle: &str,
    kind: &str,
    display_name: Option<&str>,
) -> Result<(), Refused> {
    let Some(pool) = state.pool.as_ref() else {
        return Err(Refused::from((
            StatusCode::SERVICE_UNAVAILABLE,
            "no database".to_owned(),
        )));
    };
    let card = {
        let mut conn = pool
            .acquire()
            .await
            .map_err(|e| Refused::from(service_unavailable(e)))?;
        ever_now_plugin_profiles::store::owner_profile(&mut conn, handle)
            .await
            .map_err(|e| Refused::from(service_unavailable(e)))?
    };
    if let Some((card, _)) = card.as_ref()
        && card.display_name.as_deref() == display_name
    {
        return Ok(());
    }
    let mut payload = serde_json::json!({ "kind": kind });
    if let Some(name) = display_name {
        payload["display_name"] = serde_json::json!(name);
    }
    // Absent means CLEAR for the text fields and KEEP for concurrency and the access record, so
    // the text fields and the links are re-submitted as they stand.
    if let Some((card, links)) = card.as_ref() {
        payload["bio"] = serde_json::json!(card.bio);
        payload["tagline"] = serde_json::json!(card.tagline);
        payload["intake"] = serde_json::json!(card.intake);
        payload["links"] = serde_json::json!(
            links
                .iter()
                .map(|link| serde_json::json!({ "kind": link.kind, "url": link.url, "label": link.label }))
                .collect::<Vec<_>>()
        );
    }
    let body: crate::profiles::ProfileBody = serde_json::from_value(payload)
        .map_err(|e| Refused::from((StatusCode::INTERNAL_SERVER_ERROR, e.to_string())))?;
    crate::profiles::save_profile_for(
        state,
        handle,
        body,
        crate::profiles::SaveContext {
            expected_version: None,
            detect_noop: true,
            audit: Some(crate::profiles::WorkspaceAudit {
                workspace_id: &caller.workspace.id,
                actor_kind: caller.actor_kind(),
                actor_id: caller.actor_id(),
                account_id,
                source: caller.source(),
            }),
        },
    )
    .await
    .map(|_| ())
    .map_err(Refused::from)
}

/// The body of `PATCH /v1/seller-workspace/accounts/{id}`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchAccountBody {
    /// Pause or resume selling, exactly as `PUT /v1/sellers/{seller}/pause` (D43).
    #[serde(default)]
    pub paused: Option<bool>,
    /// Deactivate (stop selling, leave public surfaces) or reactivate. Reversible (US9.2).
    #[serde(default)]
    pub deactivated: Option<bool>,
}

/// PATCH `/v1/seller-workspace/accounts/{id}` — pause, deactivate, and their reversals.
///
/// # Errors
/// As [`resolve`]; `403 missing_scope` without `accounts.write`; `404` outside the workspace; `409`
/// pausing an account with no listing; `409 payee_required` or `409 payee_cannot_receive`
/// putting an account on sale, by a resume or by a reactivation that restores a sale, with no
/// payee or with one that cannot be paid yet; `429` over the write rate.
pub async fn patch_account(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(account_id): Path<String>,
    body: crate::auth::DeferredJson<PatchAccountBody>,
) -> Result<Json<serde_json::Value>, Refused> {
    let caller = resolve(&state, &headers).await?;
    caller.require_write(Scope::AccountsWrite)?;
    let body = crate::auth::body_after_authority(body)?;
    let r = Refused::from;
    let Some(pool) = state.pool.as_ref() else {
        return Err(r((
            StatusCode::SERVICE_UNAVAILABLE,
            "no database".to_owned(),
        )));
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool
        .acquire()
        .await
        .map_err(|e| r(service_unavailable(e)))?;
    let owned = owned_or_404(&mut conn, &caller, &account_id)
        .await
        .map_err(r)?;
    refuse_owned_suspended(&owned).map_err(r)?;
    let handle = handle_of(&owned).map_err(r)?.to_owned();
    refuse_over_rate(
        &mut conn,
        &caller.workspace.id,
        None,
        WRITES_PER_MINUTE,
        now,
    )
    .await?;
    if owned.deactivated_at.is_some()
        && body.deactivated != Some(false)
        && body.paused == Some(false)
    {
        return Err(r(refuse(
            StatusCode::CONFLICT,
            "account_deactivated",
            "reactivate the account before resuming its sales",
        )));
    }
    let mut tx = conn.begin().await.map_err(|e| r(service_unavailable(e)))?;
    // Locked once, before either write, and compared once, after both: a pause and a deactivation
    // in one request are one listing change, or none when they cancel out (spec 033 FR-015).
    let before = ever_now_plugin_auction::store::lock_listing(&mut tx, &handle)
        .await
        .map_err(|e| r(service_unavailable(e)))?;
    if let Some(paused) = body.paused {
        apply_pause(&mut tx, &caller, &account_id, &handle, paused, now).await?;
    }
    if let Some(deactivated) = body.deactivated {
        let actor = DeactivationActor {
            workspace_id: &caller.workspace.id,
            kind: caller.actor_kind(),
            id: caller.actor_id(),
            detail: serde_json::json!({}),
        };
        apply_deactivation(&mut tx, &actor, &account_id, &handle, deactivated, now)
            .await
            .map_err(|e| r(service_unavailable(e)))?;
    }
    // The way INTO sale, judged on what the request did as a whole: the listing was not on sale
    // before it and is after it — a resume, or a reactivation that restores a sale. A resume and
    // a deactivation in one request cancel out, put nothing on sale, and are not asked. Before
    // anything is committed: the refusal drops the transaction, audit rows included.
    let on_sale_after = ever_now_plugin_auction::store::read_listing(&mut tx, &handle)
        .await
        .map_err(|e| r(service_unavailable(e)))?
        .is_some_and(|listing| !listing.paused);
    if on_sale_after && before.as_ref().is_none_or(|listing| listing.paused) {
        refuse_sale_without_payee(&mut tx, &state, &caller.workspace, &account_id)
            .await
            .map_err(r)?;
    }
    crate::market::publish_listing_change(
        &mut tx,
        &handle,
        before.as_ref(),
        ever_now_plugin_auction::listing::Source::WorkspaceApi,
    )
    .await
    .map_err(r)?;
    tx.commit().await.map_err(|e| r(service_unavailable(e)))?;
    let owned = owned_or_404(&mut conn, &caller, &account_id)
        .await
        .map_err(r)?;
    Ok(Json(
        account_json(&mut conn, &state, &caller.workspace, &owned)
            .await
            .map_err(r)?,
    ))
}

/// The code of the refusal for an account with no payee ([`refuse_sale_without_payee`]).
pub const PAYEE_REQUIRED: &str = "payee_required";

/// The code of the refusal for an account whose payee cannot be paid yet.
pub const PAYEE_CANNOT_RECEIVE: &str = "payee_cannot_receive";

/// Refuses to put a workspace account on sale while its sales have nowhere to be paid.
///
/// A sale does not read the payee. The buyer is charged, and the seller's share is transferred
/// afterwards to the payee the account is routed to; with no route that transfer waits
/// (`crates/worker/src/rail.rs`), and to a payee that cannot receive it is refused by the rail
/// and parked. Either way the buyer has paid for a sale nobody can be paid for yet. So a
/// workspace account goes ON sale only when it is routed to a payee that can receive payouts
/// NOW. It is held here for every way a workspace's listing comes to be on sale through this API:
/// a resume, a reactivation that restores a sale, and a listing's first write — by a session, an
/// admin, or an `accounts.write` / `listing.write` credential.
///
/// # It binds in every process
///
/// There is always a lane that can take a sale: the checkout where this process has a payment
/// rail, and the direct bid and purchase lanes where it has none or runs the demo rail (they are
/// shut only under a real rail, where the checkout is open). The worker settles a direct sale on
/// its own rail whatever this process was given. So the rule does not depend on what was
/// configured. A process with no rail cannot read a route or hold a payee at all, and there the
/// refusal says exactly that: no workspace account can be put on sale through it.
///
/// # "Can receive" is the stored standing
///
/// The payee's standing is the copy this deployment keeps (`PayeeRecord`): written when the rail's
/// `account.updated` notification arrives and when a payout page re-reads a stale copy. It is not
/// asked of the rail here: this runs inside the listing's transaction, with the listing locked,
/// and a network call there would hold the lock for as long as the rail took. So it is as fresh
/// as the rail's last word, which is what the console shows the owner too. A payee that stops
/// receiving later pauses nothing by itself.
///
/// An account that is already on sale is not touched: this is asked only on the way INTO sale.
/// Called inside the write's own transaction; the refusal drops it, so nothing is written.
async fn refuse_sale_without_payee(
    tx: &mut sqlx::PgConnection,
    state: &AppState,
    workspace: &Workspace,
    account_id: &str,
) -> Result<(), Refusal> {
    let Some(deps) = state.checkout.as_ref() else {
        return Err(refuse(
            StatusCode::CONFLICT,
            PAYEE_REQUIRED,
            "this deployment's API has no payment rail (EVER_NOW_RAIL), so no account can be \
             routed to a payee, and an account is put on sale only once it is: a sale needs \
             somewhere to be paid",
        ));
    };
    let entity = ever_now_core::PlatformEntity::new(workspace.platform_entity.clone())
        .map_err(service_unavailable)?;
    let Some(position) = deps
        .backend
        .account_route(&mut *tx, &entity, account_id)
        .await
        .map_err(service_unavailable)?
    else {
        return Err(refuse(
            StatusCode::CONFLICT,
            PAYEE_REQUIRED,
            "route this account to a payee before putting it on sale: a sale needs somewhere to \
             be paid",
        ));
    };
    let receiving = deps
        .backend
        .workspace_payees(&mut *tx, &entity, &workspace.id)
        .await
        .map_err(service_unavailable)?
        .iter()
        .any(|payee| payee.record.position == position && payee.record.can_receive);
    if receiving {
        return Ok(());
    }
    Err(refuse(
        StatusCode::CONFLICT,
        PAYEE_CANNOT_RECEIVE,
        "this account's payee cannot receive payouts yet: finish its onboarding before putting \
         the account on sale",
    ))
}

/// Pauses or resumes one account's listing (D43), audited; a no-op writes nothing.
///
/// Whether a resume may put the account on sale is asked by the caller, once, on what the whole
/// request did ([`refuse_sale_without_payee`]).
async fn apply_pause(
    tx: &mut sqlx::PgConnection,
    caller: &Caller,
    account_id: &str,
    handle: &str,
    paused: bool,
    now: OffsetDateTime,
) -> Result<(), Refused> {
    let r = Refused::from;
    let listing = ever_now_plugin_auction::store::lock_listing(&mut *tx, handle)
        .await
        .map_err(|e| r(service_unavailable(e)))?
        .ok_or_else(|| {
            r(refuse(
                StatusCode::CONFLICT,
                "no_listing",
                "this account lists nothing yet; PUT its listing first",
            ))
        })?;
    if listing.paused == paused {
        return Ok(());
    }
    ever_now_plugin_auction::store::set_paused(&mut *tx, handle, paused)
        .await
        .map_err(|e| r(service_unavailable(e)))?;
    workspace::audit(
        &mut *tx,
        &caller.workspace.id,
        caller.actor_kind(),
        caller.actor_id(),
        if paused {
            "account.pause"
        } else {
            "account.resume"
        },
        Some(account_id),
        &serde_json::json!({}),
        now,
    )
    .await
    .map_err(|e| r(service_unavailable(e)))
}

/// Who deactivates or reactivates an account, as the audit row records it.
pub(crate) struct DeactivationActor<'a> {
    pub(crate) workspace_id: &'a str,
    pub(crate) kind: ActorKind,
    pub(crate) id: &'a str,
    /// What the row says beside `paused_by_deactivation`: an object, never a secret.
    pub(crate) detail: serde_json::Value,
}

/// Deactivates or reactivates one account (US9.2), audited; a no-op writes nothing. Returns whether
/// anything changed.
///
/// Deactivation stops the selling through the same pause a seller uses (D43) and records whether
/// IT paused, so reactivating restores exactly what was there — a listing the seller had paused
/// themselves stays paused.
///
/// Restoring a sale is putting the account on sale; whether it may is asked by the caller, once,
/// on what the whole request did ([`refuse_sale_without_payee`]).
pub(crate) async fn apply_deactivation(
    tx: &mut sqlx::PgConnection,
    actor: &DeactivationActor<'_>,
    account_id: &str,
    handle: &str,
    deactivated: bool,
    now: OffsetDateTime,
) -> Result<bool, EverNowError> {
    let changed =
        workspace::set_deactivated(&mut *tx, actor.workspace_id, account_id, deactivated, now)
            .await?;
    if !changed {
        return Ok(false);
    }
    let listing = ever_now_plugin_auction::store::lock_listing(&mut *tx, handle).await?;
    let mut paused_by_deactivation = false;
    if let Some(listing) = listing.as_ref() {
        if deactivated && !listing.paused {
            ever_now_plugin_auction::store::set_paused(&mut *tx, handle, true).await?;
            paused_by_deactivation = true;
        } else if !deactivated
            && listing.paused
            && last_deactivation_paused(&mut *tx, actor.workspace_id, account_id)
                .await
                .map_err(|error| EverNowError::Upstream {
                    service: "postgres".to_owned(),
                    message: error.to_string(),
                })?
        {
            ever_now_plugin_auction::store::set_paused(&mut *tx, handle, false).await?;
        }
    }
    let mut detail = actor.detail.clone();
    detail["paused_by_deactivation"] = serde_json::json!(paused_by_deactivation);
    workspace::audit(
        &mut *tx,
        actor.workspace_id,
        actor.kind,
        actor.id,
        if deactivated {
            "account.deactivate"
        } else {
            "account.reactivate"
        },
        Some(account_id),
        &detail,
        now,
    )
    .await?;
    Ok(true)
}

async fn last_deactivation_paused(
    conn: &mut sqlx::PgConnection,
    workspace_id: &str,
    account_id: &str,
) -> Result<bool, sqlx::Error> {
    let paused: Option<bool> = sqlx::query_scalar(
        "SELECT (detail->>'paused_by_deactivation')::BOOLEAN FROM workspace_audit
          WHERE workspace_id = $1 AND target = $2 AND action = 'account.deactivate'
          ORDER BY id DESC LIMIT 1",
    )
    .bind(workspace_id)
    .bind(account_id)
    .fetch_optional(&mut *conn)
    .await?
    .flatten();
    Ok(paused.unwrap_or(false))
}

// ── profile ───────────────────────────────────────────────────────────────────

fn if_match(headers: &HeaderMap) -> Option<String> {
    headers
        .get(header::IF_MATCH)
        .and_then(|value| value.to_str().ok())
        .map(|value| {
            value
                .trim()
                .trim_start_matches("W/")
                .trim_matches('"')
                .to_owned()
        })
        .filter(|value| !value.is_empty())
}

fn version_mismatch(current: Option<&str>) -> Refusal {
    refuse(
        StatusCode::PRECONDITION_FAILED,
        "version_mismatch",
        &format!(
            "this was changed since you read it (current version {}). Read it again, then write.",
            current.unwrap_or("none")
        ),
    )
}

/// GET `/v1/seller-workspace/accounts/{id}/profile` — the owner's card, private access fields
/// included.
///
/// # Errors
/// As [`resolve`]; `404` outside the workspace or before a card exists.
pub async fn get_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(account_id): Path<String>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let caller = resolve(&state, &headers).await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let owned = owned_or_404(&mut conn, &caller, &account_id).await?;
    let handle = handle_of(&owned)?;
    let (card, links) = ever_now_plugin_profiles::store::owner_profile(&mut conn, handle)
        .await
        .map_err(service_unavailable)?
        .ok_or_else(|| {
            refuse(
                StatusCode::NOT_FOUND,
                "no_profile",
                "this account has no card yet",
            )
        })?;
    let card_json = crate::profiles::owner_card(&mut conn, &card, &links)
        .await
        .map_err(service_unavailable)?;
    Ok(Json(card_json))
}

/// PUT `/v1/seller-workspace/accounts/{id}/profile` — the body of `PUT /v1/my/profile`, written
/// through the same save (FR-023). `If-Match: <version>` answers `412` when the card moved.
///
/// # Errors
/// As [`resolve`]; `403 missing_scope` without `listing.write`; `404` outside the workspace; `412`
/// on a stale `If-Match`; everything `PUT /v1/my/profile` refuses, unchanged.
pub async fn put_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(account_id): Path<String>,
    body: crate::auth::DeferredJson<crate::profiles::ProfileBody>,
) -> Result<Json<serde_json::Value>, Refused> {
    let caller = resolve(&state, &headers).await?;
    caller.require_write(Scope::ListingWrite)?;
    let body = crate::auth::body_after_authority(body)?;
    let r = Refused::from;
    let Some(pool) = state.pool.as_ref() else {
        return Err(r((
            StatusCode::SERVICE_UNAVAILABLE,
            "no database".to_owned(),
        )));
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool
        .acquire()
        .await
        .map_err(|e| r(service_unavailable(e)))?;
    let owned = owned_or_404(&mut conn, &caller, &account_id)
        .await
        .map_err(r)?;
    refuse_owned_suspended(&owned).map_err(r)?;
    let handle = handle_of(&owned).map_err(r)?.to_owned();
    refuse_over_rate(
        &mut conn,
        &caller.workspace.id,
        None,
        WRITES_PER_MINUTE,
        now,
    )
    .await?;
    drop(conn);
    // The kind recorded at creation is the account's kind: a body may repeat it, never change it,
    // even in the moment before the card exists (FR-009).
    if let Some(kind) = body.kind.as_deref()
        && kind.trim() != owned.kind
    {
        return Err(r(refuse(
            StatusCode::CONFLICT,
            "seller_kind_mismatch",
            &format!(
                "this account was created as `{}`; a seller's kind is declared once",
                owned.kind
            ),
        )));
    }
    let expected_version = match if_match(&headers) {
        None => None,
        Some(raw) => Some(
            raw.parse::<i64>()
                .map_err(|_| r(version_mismatch(Some("unknown"))))?,
        ),
    };
    let (Json(saved), _) = crate::profiles::save_profile_for(
        &state,
        &handle,
        body,
        crate::profiles::SaveContext {
            expected_version,
            detect_noop: true,
            audit: Some(crate::profiles::WorkspaceAudit {
                workspace_id: &caller.workspace.id,
                actor_kind: caller.actor_kind(),
                actor_id: caller.actor_id(),
                account_id: &account_id,
                source: caller.source(),
            }),
        },
    )
    .await
    .map_err(r)?;
    Ok(Json(saved))
}

// ── listing ───────────────────────────────────────────────────────────────────

/// The listing's version (spec 034 FR-020): the auction plugin's digest, the one `listing.updated`
/// carries too (spec 033 FR-015), so an `If-Match` and an event can be compared.
fn listing_version(listing: &ever_now_plugin_auction::store::ListingRow) -> String {
    ever_now_plugin_auction::listing::version(listing)
}

async fn last_listing_source(
    conn: &mut sqlx::PgConnection,
    workspace_id: &str,
    account_id: &str,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT detail->>'source' FROM workspace_audit
          WHERE workspace_id = $1 AND target = $2 AND action = 'listing.write'
          ORDER BY id DESC LIMIT 1",
    )
    .bind(workspace_id)
    .bind(account_id)
    .fetch_optional(&mut *conn)
    .await
    .map(Option::flatten)
}

fn listing_json(
    listing: &ever_now_plugin_auction::store::ListingRow,
    source: Option<&str>,
) -> serde_json::Value {
    serde_json::json!({
        "block_minutes": listing.block.whole_minutes(),
        "floor_minor": listing.floor.minor(),
        "currency": listing.floor.currency().code(),
        "pending_floor_minor": listing.pending_floor.map(ever_now_core::Money::minor),
        "lead_minutes": listing.lead_offset.whole_minutes(),
        "escrow": listing.escrow,
        "paused": listing.paused,
        "start_rule": listing.start_rule.token(),
        // Spec 037: how the listing is sold and, for a fixed price, what it offers.
        "mode": listing.pricing.mode.token(),
        "list_price_minor": listing.pricing.list_price.map(ever_now_core::Money::minor),
        "offers": listing_offers(listing),
        "billing_mode": listing
            .pricing
            .billing_mode
            .map(ever_now_plugin_auction::fixed::BillingMode::token),
        // Spec 040: whether it offers a trial, and how long that lasts.
        "trial_offered": listing.trial_hours.is_some(),
        "trial_hours": listing.trial_hours,
        // Spec 039: whether its sales are paid out whole or as their hours are used.
        "settlement": listing.settlement.token(),
        "pool_validity_days": listing.settlement.validity_days(),
        "version": listing_version(listing),
        "source": source,
    })
}

/// A fixed-price listing's offers as the read-back states them: each priced, with whether it
/// reaches the minimum sale (spec 037 FR-008, FR-023). An auction listing offers none.
fn listing_offers(listing: &ever_now_plugin_auction::store::ListingRow) -> serde_json::Value {
    let Some(list_price) = listing
        .pricing
        .list_price
        .filter(|_| listing.is_fixed_price())
    else {
        return serde_json::json!([]);
    };
    let minimum = crate::settings::minimum_sale();
    ever_now_plugin_auction::fixed::priced_offers(
        list_price,
        listing.block,
        &listing.pricing.offers,
    )
    .map_or_else(
        |_| serde_json::json!([]),
        |offers| {
            serde_json::Value::Array(offers.iter().map(|offer| offer.to_json(minimum)).collect())
        },
    )
}

/// GET `/v1/seller-workspace/accounts/{id}/listing` — the listing as it stands, with its version and
/// who wrote it last (`console` or `workspace_api`).
///
/// # Errors
/// As [`resolve`]; `404` outside the workspace or before a listing exists.
pub async fn get_listing(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(account_id): Path<String>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let caller = resolve(&state, &headers).await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let owned = owned_or_404(&mut conn, &caller, &account_id).await?;
    let handle = handle_of(&owned)?;
    let listing = ever_now_plugin_auction::store::read_listing(&mut conn, handle)
        .await
        .map_err(service_unavailable)?
        .ok_or_else(|| {
            refuse(
                StatusCode::NOT_FOUND,
                "no_listing",
                "this account lists nothing yet",
            )
        })?;
    let source = last_listing_source(&mut conn, &caller.workspace.id, &account_id)
        .await
        .map_err(service_unavailable)?;
    Ok(Json(listing_json(&listing, source.as_deref())))
}

/// The body of `PUT /v1/seller-workspace/accounts/{id}/listing`: the console's listing body plus
/// `paused` and `start_rule`. Fields owned by specs not built yet (spec 037's list price and blocks) are
/// unknown fields until they ship (FR-018).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceListingBody {
    /// The slot length on offer, in whole minutes.
    pub block_minutes: i64,
    /// The floor in minor units.
    pub floor_minor: i64,
    /// ISO-4217 code.
    pub currency: String,
    /// "Start after" offset in minutes (D36).
    #[serde(default)]
    pub lead_minutes: i64,
    /// "Paid after work" (D40).
    #[serde(default)]
    pub escrow: bool,
    /// Pause or resume in the same write (D43); absent keeps what is stored.
    #[serde(default)]
    pub paused: Option<bool>,
    /// `queue` or `operator_slots` (FR-038); absent keeps what is stored.
    #[serde(default)]
    pub start_rule: Option<String>,
    /// `auction` or `fixed_price` (spec 037); absent keeps the stored mode and its terms.
    #[serde(default)]
    pub mode: Option<String>,
    /// The hourly list price, minor units (`fixed_price` only).
    #[serde(default)]
    pub list_price_minor: Option<i64>,
    /// Up to five hour-block offers, replacing the stored ones (`fixed_price` only).
    #[serde(default)]
    pub offers: Option<Vec<crate::market::OfferBody>>,
    /// `team_rate` or `per_member` (`fixed_price` only; `per_member` needs pool settlement).
    #[serde(default)]
    pub billing_mode: Option<String>,
    /// Whether the listing offers a trial (spec 040); absent keeps what is stored.
    #[serde(default)]
    pub trial_offered: Option<bool>,
    /// How many whole hours the trial lasts, sent with `trial_offered: true`.
    #[serde(default)]
    pub trial_hours: Option<i16>,
    /// `block` or `pool` (spec 039); absent keeps what is stored.
    #[serde(default)]
    pub settlement: Option<String>,
    /// How many days a pool's hours can be used, sent with `settlement: pool`.
    #[serde(default)]
    pub pool_validity_days: Option<i32>,
}

/// The workspace's listing body written through the console's own write (spec 034 FR-023), with its
/// pause in the same transaction.
async fn write_listing(
    tx: &mut sqlx::PgConnection,
    handle: &str,
    body: &WorkspaceListingBody,
    trial: &ever_now_plugin_trials::TrialPolicy,
) -> Result<(), Refusal> {
    let console_body = crate::market::ListingBody {
        block_minutes: body.block_minutes,
        floor_minor: body.floor_minor,
        currency: body.currency.clone(),
        lead_minutes: body.lead_minutes,
        escrow: body.escrow,
        start_rule: body.start_rule.clone(),
        mode: body.mode.clone(),
        list_price_minor: body.list_price_minor,
        offers: body.offers.clone(),
        billing_mode: body.billing_mode.clone(),
        trial_offered: body.trial_offered,
        trial_hours: body.trial_hours,
        settlement: body.settlement.clone(),
        pool_validity_days: body.pool_validity_days,
    };
    crate::market::upsert_listing_for(&mut *tx, handle, &console_body).await?;
    crate::trials::write_offer(
        &mut *tx,
        handle,
        console_body.trial_offered,
        console_body.trial_hours,
        trial,
    )
    .await?;
    if let Some(paused) = body.paused {
        ever_now_plugin_auction::store::set_paused(&mut *tx, handle, paused)
            .await
            .map_err(service_unavailable)?;
    }
    Ok(())
}

/// PUT `/v1/seller-workspace/accounts/{id}/listing` — the console's listing write, with `If-Match`.
///
/// # Errors
/// As [`resolve`]; `403 missing_scope` without `listing.write`; `404` outside the workspace; `412`
/// on a stale `If-Match`; `409 payee_required` or `409 payee_cannot_receive` when the write would
/// put an account on sale (a first listing that is not `paused: true`, or `paused: false` on a
/// paused one) with no payee or with one that cannot be paid yet; everything
/// `PUT /v1/sellers/{seller}/listing` refuses, unchanged.
pub async fn put_listing(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(account_id): Path<String>,
    body: crate::auth::DeferredJson<WorkspaceListingBody>,
) -> Result<Json<serde_json::Value>, Refused> {
    let caller = resolve(&state, &headers).await?;
    caller.require_write(Scope::ListingWrite)?;
    let body = crate::auth::body_after_authority(body)?;
    let r = Refused::from;
    let Some(pool) = state.pool.as_ref() else {
        return Err(r((
            StatusCode::SERVICE_UNAVAILABLE,
            "no database".to_owned(),
        )));
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool
        .acquire()
        .await
        .map_err(|e| r(service_unavailable(e)))?;
    let owned = owned_or_404(&mut conn, &caller, &account_id)
        .await
        .map_err(r)?;
    refuse_owned_suspended(&owned).map_err(r)?;
    if owned.deactivated_at.is_some() && body.paused == Some(false) {
        return Err(r(refuse(
            StatusCode::CONFLICT,
            "account_deactivated",
            "reactivate the account before resuming its sales",
        )));
    }
    let handle = handle_of(&owned).map_err(r)?.to_owned();
    refuse_over_rate(
        &mut conn,
        &caller.workspace.id,
        None,
        WRITES_PER_MINUTE,
        now,
    )
    .await?;
    let mut tx = conn.begin().await.map_err(|e| r(service_unavailable(e)))?;
    // Locked before the If-Match comparison, so nothing can move the version between the check and
    // the write.
    let before = ever_now_plugin_auction::store::lock_listing(&mut tx, &handle)
        .await
        .map_err(|e| r(service_unavailable(e)))?;
    let before_version = before.as_ref().map(listing_version);
    if let Some(expected) = if_match(&headers)
        && before_version.as_deref() != Some(expected.as_str())
    {
        return Err(r(version_mismatch(before_version.as_deref())));
    }
    write_listing(&mut tx, &handle, &body, &state.trial_policy)
        .await
        .map_err(r)?;
    let after = ever_now_plugin_auction::store::read_listing(&mut tx, &handle)
        .await
        .map_err(|e| r(service_unavailable(e)))?
        .ok_or_else(|| {
            r((
                StatusCode::SERVICE_UNAVAILABLE,
                "the listing was written but could not be read back".to_owned(),
            ))
        })?;
    // The way INTO sale: a listing that did not exist or was paused, and is on sale after this
    // write — `paused: false` on a paused listing, or a first write that does not say
    // `paused: true`. Judged on what the write did, not on which field asked for it, and before
    // anything is committed: the refusal drops the transaction.
    if !after.paused && before.as_ref().is_none_or(|listing| listing.paused) {
        refuse_sale_without_payee(&mut tx, &state, &caller.workspace, &account_id)
            .await
            .map_err(r)?;
    }
    let after_version = listing_version(&after);
    if before_version.as_deref() == Some(after_version.as_str()) {
        // Nothing changed: no version moves, no audit row, nothing for a listener (FR-020). The
        // transaction is rolled back, so even `updated_at` stays where it was.
        let source = last_listing_source(&mut tx, &caller.workspace.id, &account_id)
            .await
            .map_err(|e| r(service_unavailable(e)))?;
        tx.rollback().await.map_err(|e| r(service_unavailable(e)))?;
        return Ok(Json(listing_json(&after, source.as_deref())));
    }
    crate::market::publish_listing_change(
        &mut tx,
        &handle,
        before.as_ref(),
        ever_now_plugin_auction::listing::Source::WorkspaceApi,
    )
    .await
    .map_err(r)?;
    workspace::audit(
        &mut tx,
        &caller.workspace.id,
        caller.actor_kind(),
        caller.actor_id(),
        "listing.write",
        Some(&account_id),
        &serde_json::json!({ "version": after_version, "source": caller.source() }),
        now,
    )
    .await
    .map_err(|e| r(service_unavailable(e)))?;
    tx.commit().await.map_err(|e| r(service_unavailable(e)))?;
    Ok(Json(listing_json(&after, Some(caller.source()))))
}

// ── availability (operator windows) ───────────────────────────────────────────

/// GET `/v1/seller-workspace/accounts/{id}/availability` — the account's operator windows for the
/// next 14 days, each with what is booked and held (spec 034 FR-041).
///
/// # Errors
/// As [`resolve`]; `404` outside the workspace.
pub async fn get_availability(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(account_id): Path<String>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let caller = resolve(&state, &headers).await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let owned = owned_or_404(&mut conn, &caller, &account_id).await?;
    let handle = handle_of(&owned)?.to_owned();
    Ok(Json(
        crate::market::availability_json(&mut conn, &handle, OffsetDateTime::now_utc()).await?,
    ))
}

/// PUT `/v1/seller-workspace/accounts/{id}/availability` — replace the account's windows for the
/// next 14 days; booked or held capacity is kept and reported in `conflicts` (FR-041).
///
/// # Errors
/// As [`resolve`]; `403 missing_scope` without `availability.write`; `404` outside the workspace or
/// before a listing exists; `422` for a push the rules refuse; `429` over the write rate.
pub async fn put_availability(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(account_id): Path<String>,
    body: crate::auth::DeferredJson<crate::market::AvailabilityBody>,
) -> Result<Json<serde_json::Value>, Refused> {
    let caller = resolve(&state, &headers).await?;
    caller.require_write(Scope::AvailabilityWrite)?;
    let body = crate::auth::body_after_authority(body)?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()).into());
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let owned = owned_or_404(&mut conn, &caller, &account_id).await?;
    refuse_owned_suspended(&owned)?;
    let handle = handle_of(&owned)?.to_owned();
    refuse_over_rate(
        &mut conn,
        &caller.workspace.id,
        None,
        WRITES_PER_MINUTE,
        now,
    )
    .await?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let conflicts =
        crate::market::replace_availability_for(&mut tx, &handle, &body, caller.source(), now)
            .await?;
    workspace::audit(
        &mut tx,
        &caller.workspace.id,
        caller.actor_kind(),
        caller.actor_id(),
        "availability.write",
        Some(&account_id),
        &serde_json::json!({
            "windows": body.windows.len(),
            "conflicts": conflicts.len(),
            "source": caller.source(),
        }),
        now,
    )
    .await
    .map_err(service_unavailable)?;
    tx.commit().await.map_err(service_unavailable)?;
    let mut value = crate::market::availability_json(&mut conn, &handle, now).await?;
    value["conflicts"] = serde_json::json!(conflicts);
    Ok(Json(value))
}

// ── the console: workspaces, credentials, members, audit ─────────────────────

/// The body of `POST /v1/my/workspaces`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateWorkspaceBody {
    /// The provider's name for it.
    pub name: String,
    /// The owner accepts the seller terms for every account the workspace will hold (FR-002).
    pub accept_seller_terms: bool,
}

/// POST `/v1/my/workspaces` — a signed-in person opens a workspace and becomes its owner.
///
/// # Errors
/// `401` without a session; `403` to a key; `422` without accepting the seller terms or with a bad
/// name; `503` without a database.
pub async fn create_workspace(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: crate::auth::DeferredJson<CreateWorkspaceBody>,
) -> Result<(StatusCode, Json<serde_json::Value>), Refusal> {
    let account = crate::auth::console_account(&state, &headers, "open a seller workspace").await?;
    let body = crate::auth::body_after_authority(body)?;
    if !body.accept_seller_terms {
        return Err(refuse(
            StatusCode::UNPROCESSABLE_ENTITY,
            "seller_terms_required",
            "opening a workspace accepts the seller terms for every account it will hold; set \
             accept_seller_terms to true",
        ));
    }
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let ws = workspace::create_workspace(
        &mut tx,
        &account,
        &body.name,
        state.money_scope.platform_entity.as_str(),
        ever_now_checkout::LEGAL_VERSIONS.tos,
        now,
    )
    .await
    .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;
    workspace::audit(
        &mut tx,
        &ws.id,
        ActorKind::Session,
        &account.id,
        "workspace.create",
        Some(&ws.id),
        &serde_json::json!({ "tos_version": ws.tos_version }),
        now,
    )
    .await
    .map_err(service_unavailable)?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({ "workspace": workspace_json(&ws), "role": "owner" })),
    ))
}

/// GET `/v1/my/workspaces` — the workspaces the signed-in person belongs to.
///
/// # Errors
/// `401` without a session; `403` to a key; `503` without a database.
pub async fn my_workspaces(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, Refusal> {
    let account = crate::auth::console_account(&state, &headers, "list your workspaces").await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let memberships = workspace::workspaces_of(&mut conn, &account.id)
        .await
        .map_err(service_unavailable)?;
    let pending = workspace::pending_invitations(&mut conn, &account.id)
        .await
        .map_err(service_unavailable)?;
    let listed = |rows: &[(Workspace, Role)]| -> Vec<serde_json::Value> {
        rows.iter()
            .map(|(ws, role)| {
                let mut value = workspace_json(ws);
                value["role"] = serde_json::json!(role.token());
                value
            })
            .collect()
    };
    Ok(Json(serde_json::json!({
        "workspaces": listed(&memberships),
        "invitations": listed(&pending),
    })))
}

/// The body of `POST /v1/my/workspaces/{id}/accept`. An invited admin or member sends none.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AcceptBody {
    /// The OWNER of a workspace staff provisioned accepts the seller terms for every account it
    /// holds, exactly as opening a workspace does (FR-002, spec 045).
    #[serde(default)]
    pub accept_seller_terms: bool,
}

/// POST `/v1/my/workspaces/{id}/accept` — the invited person, signed in as themselves, accepts;
/// only now is their role live (FR-003).
///
/// The owner of a workspace staff provisioned for them (spec 045) accepts the same way, and that
/// accept is also where the seller terms are accepted: the workspace has no acceptance on record
/// until its owner sends `accept_seller_terms: true`, and without it nothing is accepted at all.
///
/// # Errors
/// `401` without a session; `403` to a key; `404` without a pending invitation; `422` for a body
/// that is not this route's, or for an owner who has not accepted the seller terms.
pub async fn accept_invitation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(workspace_id): Path<String>,
    body: axum::body::Bytes,
) -> Result<Json<serde_json::Value>, Refusal> {
    let account =
        crate::auth::console_account(&state, &headers, "accept a workspace invitation").await?;
    // Authority first, body second, and no body at all is the ordinary case.
    let body: AcceptBody = if body.iter().all(u8::is_ascii_whitespace) {
        AcceptBody::default()
    } else {
        serde_json::from_slice(&body)
            .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?
    };
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let role = workspace::accept_invitation(&mut tx, &workspace_id, &account.id, now)
        .await
        .map_err(|error| match error {
            EverNowError::NotFound(_) => refuse(
                StatusCode::NOT_FOUND,
                "invitation_not_found",
                "no pending invitation to that workspace",
            ),
            other => service_unavailable(other),
        })?;
    let mut detail = serde_json::json!({ "role": role.token() });
    if role == Role::Owner
        && workspace::workspace_by_id(&mut tx, &workspace_id)
            .await
            .map_err(service_unavailable)?
            .is_some_and(|ws| ws.tos_accepted_at.is_none())
    {
        if !body.accept_seller_terms {
            // Returning drops the transaction, so the membership is not accepted either: an owner
            // takes a workspace over with its terms or not at all.
            return Err(refuse(
                StatusCode::UNPROCESSABLE_ENTITY,
                "seller_terms_required",
                "this workspace was set up for you and is yours to accept. Accepting it accepts                  the seller terms for every account it holds; set accept_seller_terms to true",
            ));
        }
        let tos = ever_now_checkout::LEGAL_VERSIONS.tos;
        workspace::record_seller_terms(&mut tx, &workspace_id, tos, now)
            .await
            .map_err(service_unavailable)?;
        detail["tos_version"] = serde_json::json!(tos);
    }
    workspace::audit(
        &mut tx,
        &workspace_id,
        ActorKind::Session,
        &account.id,
        "member.accept",
        Some(&account.id),
        &detail,
        now,
    )
    .await
    .map_err(service_unavailable)?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok(Json(
        serde_json::json!({ "ok": true, "workspace_id": workspace_id, "role": role.token() }),
    ))
}

fn credential_json(summary: &workspace::CredentialSummary) -> serde_json::Value {
    serde_json::json!({
        "id": summary.id,
        "name": summary.name,
        "prefix": summary.prefix,
        "scopes": summary.scopes.iter().map(|scope| scope.token()).collect::<Vec<_>>(),
        "created_by": summary.created_by,
        "created_at": rfc3339(summary.created_at),
        "last_used_at": summary.last_used_at.map(rfc3339),
        "revoked_at": summary.revoked_at.map(rfc3339),
    })
}

/// GET `/v1/seller-workspace/credentials` — owners and admins, signed in.
///
/// # Errors
/// As [`resolve`]; `403 console_only` to a credential; `403` to a member.
pub async fn list_credentials(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, Refusal> {
    let caller = resolve(&state, &headers).await?;
    caller.console_person("read the workspace's credentials", false)?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let credentials = workspace::list_credentials(&mut conn, &caller.workspace.id)
        .await
        .map_err(service_unavailable)?;
    Ok(Json(serde_json::json!({
        "credentials": credentials.iter().map(credential_json).collect::<Vec<_>>(),
    })))
}

/// The body of `POST /v1/seller-workspace/credentials`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MintBody {
    /// The owner's name for it.
    pub name: String,
    /// The scopes it may use (FR-011).
    pub scopes: Vec<String>,
}

/// POST `/v1/seller-workspace/credentials` — the owner mints a credential, with a code if enrolled
/// (FR-012, FR-049). The raw token is in this response and nowhere else, ever.
///
/// # Errors
/// As [`resolve`]; `403 console_only` to a credential; `403 owner_only`; `403
/// second_factor_required` / `second_factor_invalid`; `422` for an unknown scope or a bad name.
pub async fn mint_credential(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: crate::auth::DeferredJson<MintBody>,
) -> Result<(StatusCode, Json<serde_json::Value>), Refusal> {
    let caller = resolve(&state, &headers).await?;
    let owner = caller.console_person("mint a credential", true)?.clone();
    if caller.workspace.suspended_at.is_some() {
        return Err(suspended());
    }
    let body = crate::auth::body_after_authority(body)?;
    let scopes = body
        .scopes
        .iter()
        .map(|token| {
            Scope::parse(token.trim()).ok_or_else(|| {
                refuse(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "unknown_scope",
                    &format!(
                        "`{token}` is not a workspace scope; use any of: {}",
                        Scope::ALL.map(Scope::token).join(", ")
                    ),
                )
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    check_owner_factor(&state, &headers, &owner).await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let issued = workspace::mint_credential(
        &mut tx,
        &caller.workspace.id,
        &body.name,
        &scopes,
        &owner.id,
        now,
    )
    .await
    .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;
    workspace::audit(
        &mut tx,
        &caller.workspace.id,
        ActorKind::Session,
        &owner.id,
        "credential.mint",
        Some(&issued.summary.id),
        &serde_json::json!({
            "name": issued.summary.name,
            "prefix": issued.summary.prefix,
            "scopes": issued.summary.scopes.iter().map(|scope| scope.token()).collect::<Vec<_>>(),
        }),
        now,
    )
    .await
    .map_err(service_unavailable)?;
    tx.commit().await.map_err(service_unavailable)?;
    let mut payload = credential_json(&issued.summary);
    payload["token"] = serde_json::json!(issued.raw);
    payload["shown_once"] = serde_json::json!(true);
    Ok((StatusCode::CREATED, Json(payload)))
}

/// POST `/v1/seller-workspace/credentials/{id}/revoke` — immediate (FR-014).
///
/// # Errors
/// As [`mint_credential`]; `404` for a credential outside the workspace.
pub async fn revoke_credential(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(credential_id): Path<String>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let caller = resolve(&state, &headers).await?;
    let owner = caller.console_person("revoke a credential", true)?.clone();
    check_owner_factor(&state, &headers, &owner).await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    workspace::revoke_credential(&mut tx, &caller.workspace.id, &credential_id, now)
        .await
        .map_err(|_| {
            refuse(
                StatusCode::NOT_FOUND,
                "credential_not_found",
                "no such credential in this workspace",
            )
        })?;
    workspace::audit(
        &mut tx,
        &caller.workspace.id,
        ActorKind::Session,
        &owner.id,
        "credential.revoke",
        Some(&credential_id),
        &serde_json::json!({}),
        now,
    )
    .await
    .map_err(service_unavailable)?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok(Json(serde_json::json!({ "ok": true, "id": credential_id })))
}

fn member_json(member: &workspace::Member) -> serde_json::Value {
    serde_json::json!({
        "account_id": member.account_id,
        "email": member.email,
        "role": member.role.token(),
        "added_at": rfc3339(member.added_at),
        "accepted": member.accepted,
    })
}

/// GET `/v1/seller-workspace/members` — any member, signed in.
///
/// # Errors
/// As [`resolve`]; `403 console_only` to a credential.
pub async fn list_members(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, Refusal> {
    let caller = resolve(&state, &headers).await?;
    caller.signed_in_person("read the workspace's people")?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let members = workspace::list_members(&mut conn, &caller.workspace.id)
        .await
        .map_err(service_unavailable)?;
    Ok(Json(serde_json::json!({
        "members": members.iter().map(member_json).collect::<Vec<_>>(),
    })))
}

/// The body of `POST /v1/seller-workspace/members`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PutMemberBody {
    /// The person's own e-mail; they are invited by a magic link to it (FR-003).
    pub email: String,
    /// `admin` or `member`.
    pub role: String,
}

/// POST `/v1/seller-workspace/members` — the owner adds a person (or changes their role) and the
/// person receives a magic link to their own address.
///
/// # Errors
/// As [`mint_credential`]; `422` for an implausible address or the owner role.
pub async fn put_member(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: crate::auth::DeferredJson<PutMemberBody>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let caller = resolve(&state, &headers).await?;
    let owner = caller
        .console_person("change the workspace's people", true)?
        .clone();
    if caller.workspace.suspended_at.is_some() {
        return Err(suspended());
    }
    let body = crate::auth::body_after_authority(body)?;
    let role = Role::parse(body.role.trim()).ok_or_else(|| {
        refuse(
            StatusCode::UNPROCESSABLE_ENTITY,
            "unknown_role",
            "a member is an `admin` or a `member`",
        )
    })?;
    check_owner_factor(&state, &headers, &owner).await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let (person, _) = ever_now_auth::find_or_create_account(&mut tx, &body.email)
        .await
        .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;
    workspace::put_member(&mut tx, &caller.workspace.id, &person, role, &owner.id, now)
        .await
        .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;
    // The invitation is a magic link to the person's own mailbox: they sign in as themselves.
    let login_url = format!("{}/login/verify", state.web_url);
    if let Some(email) = person.email.as_deref() {
        ever_now_auth::issue_login(&mut tx, email, &login_url, now)
            .await
            .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;
    }
    workspace::audit(
        &mut tx,
        &caller.workspace.id,
        ActorKind::Session,
        &owner.id,
        "member.put",
        Some(&person.id),
        &serde_json::json!({ "role": role.token() }),
        now,
    )
    .await
    .map_err(service_unavailable)?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok(Json(serde_json::json!({
        "ok": true, "account_id": person.id, "role": role.token(),
    })))
}

/// POST `/v1/seller-workspace/members/{account}/remove` — the owner removes a non-owner member.
///
/// # Errors
/// As [`mint_credential`]; `404` for a person who is not a member; `422` for the owner.
pub async fn remove_member(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(member_id): Path<String>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let caller = resolve(&state, &headers).await?;
    let owner = caller
        .console_person("change the workspace's people", true)?
        .clone();
    check_owner_factor(&state, &headers, &owner).await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    workspace::remove_member(&mut tx, &caller.workspace.id, &member_id, now)
        .await
        .map_err(|error| match error {
            EverNowError::NotFound(_) => {
                refuse(StatusCode::NOT_FOUND, "member_not_found", "no such member")
            }
            other => (StatusCode::UNPROCESSABLE_ENTITY, other.to_string()),
        })?;
    workspace::audit(
        &mut tx,
        &caller.workspace.id,
        ActorKind::Session,
        &owner.id,
        "member.remove",
        Some(&member_id),
        &serde_json::json!({}),
        now,
    )
    .await
    .map_err(service_unavailable)?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// The body of `POST /v1/seller-workspace/ownership`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransferBody {
    /// The admin who becomes the owner.
    pub to_account_id: String,
}

/// POST `/v1/seller-workspace/ownership` — the owner hands the workspace to an admin and stays as an
/// admin; a workspace is never ownerless.
///
/// # Errors
/// As [`mint_credential`]; `422` when the target is not an admin.
pub async fn transfer_ownership(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: crate::auth::DeferredJson<TransferBody>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let caller = resolve(&state, &headers).await?;
    let owner = caller
        .console_person("transfer the workspace", true)?
        .clone();
    let body = crate::auth::body_after_authority(body)?;
    check_owner_factor(&state, &headers, &owner).await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    // The workspace's own payee is the outgoing owner's personal KYC record: handing the workspace
    // over while accounts are routed there would keep paying them after they no longer own it.
    let routed = payees::routed_to_own_payee_of(&mut conn, &state, &caller, &owner.id).await?;
    if routed > 0 {
        return Err(refuse(
            StatusCode::CONFLICT,
            "own_payee_in_use",
            &format!(
                "{routed} account(s) are routed to the payee you onboarded, which is your own \
                 receiving account. Route them to the new owner's payee first."
            ),
        ));
    }
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    workspace::transfer_ownership(
        &mut tx,
        &caller.workspace.id,
        &owner.id,
        &body.to_account_id,
    )
    .await
    .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;
    workspace::audit(
        &mut tx,
        &caller.workspace.id,
        ActorKind::Session,
        &owner.id,
        "ownership.transfer",
        Some(&body.to_account_id),
        &serde_json::json!({}),
        now,
    )
    .await
    .map_err(service_unavailable)?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok(Json(
        serde_json::json!({ "ok": true, "owner": body.to_account_id }),
    ))
}

/// Paging for the audit log.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditPage {
    /// Rows older than this id.
    #[serde(default)]
    pub before: Option<i64>,
    /// Page size, 1–200 (default 50).
    #[serde(default)]
    pub limit: Option<i64>,
}

/// GET `/v1/seller-workspace/audit` — owners and admins, signed in (FR-050).
///
/// # Errors
/// As [`resolve`]; `403 console_only` to a credential; `403` to a member.
pub async fn audit_log(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(page): Query<AuditPage>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let caller = resolve(&state, &headers).await?;
    caller.console_person("read the workspace's audit log", false)?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let rows = workspace::audit_log(
        &mut conn,
        &caller.workspace.id,
        page.before,
        page.limit.unwrap_or(50),
    )
    .await
    .map_err(service_unavailable)?;
    let rows: Vec<serde_json::Value> = rows
        .iter()
        .map(|row| {
            serde_json::json!({
                "id": row.id, "actor_kind": row.actor_kind, "actor_id": row.actor_id,
                "action": row.action, "target": row.target, "detail": row.detail,
                "at": rfc3339(row.at),
            })
        })
        .collect();
    Ok(Json(serde_json::json!({ "audit": rows })))
}

// ── the owner's second factor on the public site ─────────────────────────────

/// POST `/v1/my/second-factor/enrol` — mint a TOTP seed and ten recovery codes, shown once
/// (D97 §1's machinery, reused for workspace owners — FR-049). Replacing a live factor requires
/// presenting it in `Ever-Now-Second-Factor`, and leaves it in force until the new one is confirmed.
///
/// # Its own limit, and what it leaves on a workspace's log
///
/// While no factor is enrolled this asks for no code, so a signed-in session could call it in a
/// loop. Two things keep that the caller's problem and nobody else's:
///
/// - **a limit per account**, [`ENROLMENTS_PER_MINUTE`](ever_now_auth::staff::ENROLMENTS_PER_MINUTE),
///   counted from the recovery-code sets the enrolments mint. The one over the limit answers
///   `429 enrol_rate_limited` and writes nothing: the seed begun before it stands;
/// - **an audit row only when something changed.** A workspace's log is told when its owner's
///   factor begins to be set up and when the replacement of a live one begins. Beginning again over
///   an enrolment that was never confirmed swaps one unconfirmed seed for another, which changes
///   nothing a workspace depends on, and writes no row. Those rows count toward the workspace's
///   write budget (`refuse_over_rate`), so a row per call would let one person's loop refuse
///   every write of every workspace they own.
///
/// # Errors
/// `401` without a session; `403` to a key; `403` without `EVER_NOW_TOTP_KEY`; `409` when a live factor
/// exists and its code was not presented; `429` over the enrolment limit.
pub async fn second_factor_enrol(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, Refused> {
    let account = crate::auth::console_account(&state, &headers, "enrol a second factor").await?;
    let Some(key) = state.totp_key.as_deref() else {
        return Err(refuse(
            StatusCode::FORBIDDEN,
            "second_factor_unavailable",
            "this deployment has no EVER_NOW_TOTP_KEY, so a second factor cannot be enrolled",
        )
        .into());
    };
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()).into());
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    // One factor per person serves both sites. A staff capability holder enrols it on the admin
    // origin, under the staff gate (D97 §1); the public site never mints or replaces the factor a
    // staff grant depends on.
    // Asked of the grant rows themselves: a grant this build cannot name is still a grant.
    if ever_now_auth::scopes::holds_live_grant(&mut conn, &account.id)
        .await
        .map_err(service_unavailable)?
    {
        return Err(refuse(
            StatusCode::FORBIDDEN,
            "staff_factor",
            "you hold a staff capability, so your second factor is enrolled on the admin site; \
             the same factor then serves your workspaces",
        )
        .into());
    }
    let factor = ever_now_auth::staff::factor_state(&mut conn, &account.id)
        .await
        .map_err(service_unavailable)?;
    let enrolled = factor
        .as_ref()
        .is_some_and(ever_now_auth::staff::FactorState::is_enrolled);
    // An enrolment begun and never confirmed: beginning another changes nothing but the seed.
    let pending = factor
        .as_ref()
        .is_some_and(|factor| factor.is_pending() || factor.replacement_pending);
    let caller_verified = if enrolled {
        require_second_factor(&state, &headers, &account).await?;
        true
    } else {
        false
    };
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let enrolment = ever_now_auth::staff::begin_enrolment(
        &mut tx,
        key,
        &account,
        "Ever Now",
        caller_verified,
        now,
    )
    .await
    .map_err(|error| match error {
        EverNowError::Conflict(message) => (StatusCode::CONFLICT, message),
        other => service_unavailable(other),
    })?;
    // Counted after the enrolment is written, in its transaction: the count includes this one,
    // and a request racing it waits on the factor row and then counts both. Over the limit the
    // transaction is dropped, so the seed begun before this one stands.
    let begun = ever_now_auth::staff::enrolments_in_last_minute(&mut tx, &account.id, now)
        .await
        .map_err(service_unavailable)?;
    if begun > ever_now_auth::staff::ENROLMENTS_PER_MINUTE {
        let (status, body) = refuse(
            StatusCode::TOO_MANY_REQUESTS,
            "enrol_rate_limited",
            &format!(
                "you began setting up a second factor {} times in the last minute; the limit is \
                 {}. Scan the code you already have, or retry after the minute.",
                begun - 1,
                ever_now_auth::staff::ENROLMENTS_PER_MINUTE,
            ),
        );
        return Err(Refused {
            status,
            body,
            retry_after: true,
        });
    }
    if !pending {
        audit_factor(
            &mut tx,
            &account,
            ENROL_ACTION,
            &serde_json::json!({ "replaced": caller_verified }),
            now,
        )
        .await?;
    }
    tx.commit().await.map_err(service_unavailable)?;
    Ok(Json(serde_json::json!({
        "provisioning_uri": enrolment.provisioning_uri,
        "recovery_codes": enrolment.recovery_codes,
        "notice": "These ten codes are shown once and are never recoverable. Store them somewhere \
                   safe. Enrolment is not complete until you confirm a code.",
    })))
}

/// The body of `POST /v1/my/second-factor/confirm`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfirmFactorBody {
    /// A live code from the authenticator that just took the seed.
    pub code: String,
    /// The recovery codes were saved (D99 §1).
    pub codes_acknowledged: bool,
}

/// POST `/v1/my/second-factor/confirm` — complete enrolment.
///
/// # Errors
/// `401` without a session; `403` to a key or without `EVER_NOW_TOTP_KEY`; `403` for a wrong code;
/// `404` with no pending enrolment.
pub async fn second_factor_confirm(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: crate::auth::DeferredJson<ConfirmFactorBody>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let account = crate::auth::console_account(&state, &headers, "confirm a second factor").await?;
    let body = crate::auth::body_after_authority(body)?;
    let Some(key) = state.totp_key.as_deref() else {
        return Err(refuse(
            StatusCode::FORBIDDEN,
            "second_factor_unavailable",
            "this deployment has no EVER_NOW_TOTP_KEY, so a second factor cannot be enrolled",
        ));
    };
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let replaced = ever_now_auth::staff::factor_state(&mut tx, &account.id)
        .await
        .map_err(service_unavailable)?
        .is_some_and(|factor| factor.replacement_pending);
    let outcome = ever_now_auth::staff::confirm_enrolment(
        &mut tx,
        key,
        &account.id,
        &body.code,
        body.codes_acknowledged,
        now,
    )
    .await;
    if outcome.is_ok() {
        audit_factor(
            &mut tx,
            &account,
            CONFIRM_ACTION,
            &serde_json::json!({ "replaced": replaced }),
            now,
        )
        .await?;
    }
    // Commit on both paths: a wrong code is counted toward the lockout (D97 §1.3).
    tx.commit().await.map_err(service_unavailable)?;
    match outcome {
        Ok(_) => Ok(Json(serde_json::json!({ "ok": true, "enrolled": true }))),
        Err(EverNowError::NotFound(message)) => Err((StatusCode::NOT_FOUND, message)),
        Err(EverNowError::TooMany(message)) => Err((StatusCode::TOO_MANY_REQUESTS, message)),
        Err(EverNowError::Invalid(message) | EverNowError::Forbidden(message)) => {
            Err((StatusCode::FORBIDDEN, message))
        }
        Err(other) => Err(service_unavailable(other)),
    }
}

/// The audit actions a person's second factor leaves on each workspace they own.
pub const ENROL_ACTION: &str = "second_factor.enrol";
/// See [`ENROL_ACTION`].
pub const CONFIRM_ACTION: &str = "second_factor.confirm";
/// See [`ENROL_ACTION`].
pub const RECOVER_ACTION: &str = "second_factor.recover";

/// Writes one audit row for a change to `account`'s second factor on every workspace they OWN.
///
/// An owner's factor is what guards a workspace's payees, credentials, people and ownership, so
/// a workspace's log must show when it was set up, confirmed or reset — to a co-owner later, to
/// an admin, to support. A person who owns no workspace gets no row: there is no account-level
/// log in this database to write one to. For them the record of a reset is the mail it sends.
async fn audit_factor(
    tx: &mut sqlx::PgConnection,
    account: &Account,
    action: &str,
    detail: &serde_json::Value,
    now: OffsetDateTime,
) -> Result<(), Refusal> {
    for (owned, role) in workspace::workspaces_of(&mut *tx, &account.id)
        .await
        .map_err(service_unavailable)?
    {
        if role != Role::Owner {
            continue;
        }
        workspace::audit(
            &mut *tx,
            &owned.id,
            ActorKind::Session,
            &account.id,
            action,
            None,
            detail,
            now,
        )
        .await
        .map_err(service_unavailable)?;
    }
    Ok(())
}

/// The body of `POST /v1/my/second-factor/recover`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecoverFactorBody {
    /// One of the ten recovery codes shown at enrolment.
    pub code: String,
}

/// POST `/v1/my/second-factor/recover` — a person who has lost their authenticator spends one
/// recovery code (spec 047 FR-010).
///
/// The factor is presumed lost — which includes "in somebody else's hands" — so this does not let
/// them in on it. In one transaction (`ever_now_auth::staff::recover_factor`):
///
/// - the code is spent, once: the consuming `UPDATE` is the gate, so two racing requests cannot
///   both spend it;
/// - the factor is turned OFF and its seed retired, so no code of the lost authenticator can
///   confirm it back into service;
/// - every OTHER session of the account is signed out. Until a new factor is confirmed a session
///   is all there is, and any live session could otherwise enrol a factor of its own;
/// - the account's address is mailed that this happened;
/// - each workspace the person owns gets an audit row.
///
/// Owner actions can then proceed without a code until a fresh factor is
/// enrolled, which needs no old code. A wrong, used or superseded code counts toward the same
/// lockout as a wrong authenticator code — one budget across both, never two — and that count is
/// committed although the request is refused.
///
/// # Errors
/// `401` without a session; `403` to a key, without `EVER_NOW_TOTP_KEY`, to a staff capability
/// holder (their factor is the admin site's), and for a code that is not usable; `404` with no
/// factor at all; `409` when the factor is not enrolled (nothing to recover; the code is not
/// spent); `429` under the lockout.
pub async fn second_factor_recover(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: crate::auth::DeferredJson<RecoverFactorBody>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let account = crate::auth::console_account(&state, &headers, "recover a second factor").await?;
    let body = crate::auth::body_after_authority(body)?;
    if state.totp_key.is_none() {
        return Err(refuse(
            StatusCode::FORBIDDEN,
            "second_factor_unavailable",
            "this deployment has no EVER_NOW_TOTP_KEY, so there is no second factor to recover",
        ));
    }
    // The session this request came on: the one that stays signed in.
    let Some(session) = crate::auth::presented_token(&headers) else {
        return Err((
            StatusCode::UNAUTHORIZED,
            "sign in to recover a second factor".to_owned(),
        ));
    };
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    // One factor per person serves both sites, and a staff grant depends on it: the public site
    // never resets the factor a staff capability rests on (as it never mints one). Asked of the
    // grant rows themselves: a grant this build cannot name is still a grant.
    if ever_now_auth::scopes::holds_live_grant(&mut conn, &account.id)
        .await
        .map_err(service_unavailable)?
    {
        return Err(refuse(
            StatusCode::FORBIDDEN,
            "staff_factor",
            "you hold a staff capability, so your second factor is recovered on the admin site",
        ));
    }
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let outcome =
        ever_now_auth::staff::recover_factor(&mut tx, &account, body.code.trim(), &session, now)
            .await;
    if let Ok(recovered) = &outcome {
        audit_factor(
            &mut tx,
            &account,
            RECOVER_ACTION,
            &serde_json::json!({ "sessions_signed_out": recovered.sessions_revoked }),
            now,
        )
        .await?;
    }
    // Commit on both paths: a spent code with everything that goes with it, or a wrong code's
    // count toward the lockout (D97 §1.3) on its own.
    tx.commit().await.map_err(service_unavailable)?;
    match outcome {
        Ok(recovered) => Ok(Json(serde_json::json!({
            "ok": true,
            "enrolled": false,
            "recovery_codes_left": 0,
            "sessions_signed_out": recovered.sessions_revoked,
            "notice": "Your second factor is off and every other session of your account was \
                       signed out. You can set up a new second factor at any time. \
                       The other recovery codes of that set no longer work: a new set comes with \
                       the new factor.",
        }))),
        Err(EverNowError::NotFound(message)) => Err((StatusCode::NOT_FOUND, message)),
        Err(EverNowError::TooMany(message)) => Err((StatusCode::TOO_MANY_REQUESTS, message)),
        Err(EverNowError::Conflict(_)) => Err(refuse(
            StatusCode::CONFLICT,
            "second_factor_not_enrolled",
            "no second factor is enrolled on this account, so there is nothing to recover: set \
             one up",
        )),
        Err(EverNowError::Invalid(_) | EverNowError::Forbidden(_)) => Err(refuse(
            StatusCode::FORBIDDEN,
            "recovery_code_invalid",
            "that recovery code is not usable: it is wrong, already used, or from before your \
             last enrolment",
        )),
        Err(other) => Err(service_unavailable(other)),
    }
}

// ── webhooks and the replay (phase 2: FR-034–FR-036) ──────────────────────────

/// GET `/v1/seller-workspace/webhooks` — the workspace's endpoints, newest first, never a secret.
///
/// # Errors
/// As [`resolve`].
pub async fn list_webhooks(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, Refusal> {
    let caller = resolve(&state, &headers).await?;
    require_webhooks_scope(&caller)?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let endpoints =
        ever_now_plugin_webhooks::store::list_for_workspace(&mut conn, &caller.workspace.id)
            .await
            .map_err(service_unavailable)?;
    Ok(Json(serde_json::json!({
        "endpoints": endpoints.iter().map(crate::webhook_desk::endpoint_json).collect::<Vec<_>>(),
    })))
}

/// FR-017 files the endpoint list under `webhooks.write`: where a workspace's events go is the
/// integration's own business, and a credential minted to read payouts has none of it.
fn require_webhooks_scope(caller: &Caller) -> Result<(), Refusal> {
    if let Who::Credential { name, scopes, .. } = &caller.who
        && !scopes.contains(&Scope::WebhooksWrite)
    {
        return Err(refuse(
            StatusCode::FORBIDDEN,
            "missing_scope",
            &format!("the credential `{name}` does not hold the `webhooks.write` scope"),
        ));
    }
    Ok(())
}

/// Who may read the workspace's replay: a credential holding `events.read` — the scope minted for
/// exactly this — or `webhooks.write`, which can register an endpoint that is posted every one of
/// these events anyway. Nothing else (spec 033): since version 2 the replay
/// carries each operated profile's Ever Ops link, the provider's id, team members, movement keys
/// and every sale's price breakdown, and a credential minted to read payouts, write listings or
/// push availability has no business with the integration's whole stream. A person reads it like
/// the read-back: any member.
fn require_event_read(caller: &Caller) -> Result<(), Refusal> {
    if let Who::Credential { name, scopes, .. } = &caller.who
        && !scopes.contains(&Scope::EventsRead)
        && !scopes.contains(&Scope::WebhooksWrite)
    {
        return Err(refuse(
            StatusCode::FORBIDDEN,
            "missing_scope",
            &format!(
                "the credential `{name}` holds neither `events.read` nor `webhooks.write`, one of \
                 which reading the workspace's events takes"
            ),
        ));
    }
    Ok(())
}

/// Whether the replay may name the buyer to this caller: one who sees the contact in the read-back
/// (`payouts.read`, or an owner or admin), or a `webhooks.write` credential — it can register an
/// endpoint that is posted `slot.contact_exchange_ready` with the handle in it. Anyone else reads
/// that event with `buyer_handle` null (spec 033).
fn names_buyers(caller: &Caller) -> bool {
    readback::sees_contact(caller)
        || matches!(
            &caller.who,
            Who::Credential { scopes, .. } if scopes.contains(&Scope::WebhooksWrite)
        )
}

/// POST `/v1/seller-workspace/webhooks` — one endpoint for the whole workspace (FR-034, FR-035):
/// it hears every account the workspace owns. The signing secret is in this response once.
///
/// # Errors
/// As [`resolve`]; `403 missing_scope` without `webhooks.write`; `422` for a URL that is not
/// absolute `https` (or loopback `http`).
pub async fn register_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: crate::auth::DeferredJson<crate::webhook_desk::RegisterBody>,
) -> Result<(StatusCode, Json<serde_json::Value>), Refused> {
    let caller = resolve(&state, &headers).await?;
    caller.require_write(Scope::WebhooksWrite)?;
    let body = crate::auth::body_after_authority(body)?;
    let r = Refused::from;
    let Some(pool) = state.pool.as_ref() else {
        return Err(r((
            StatusCode::SERVICE_UNAVAILABLE,
            "no database".to_owned(),
        )));
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool
        .acquire()
        .await
        .map_err(|e| r(service_unavailable(e)))?;
    refuse_over_rate(
        &mut conn,
        &caller.workspace.id,
        None,
        WRITES_PER_MINUTE,
        now,
    )
    .await?;
    let mut tx = conn.begin().await.map_err(|e| r(service_unavailable(e)))?;
    let made = ever_now_plugin_webhooks::store::register_pinned(
        &mut tx,
        ever_now_plugin_webhooks::store::Owner::Workspace(&caller.workspace.id),
        &body.url,
        &body.event_types,
        &body.event_versions,
    )
    .await
    .map_err(|error| {
        r(match error {
            EverNowError::Invalid(message) => (StatusCode::UNPROCESSABLE_ENTITY, message),
            EverNowError::Conflict(message) => (StatusCode::CONFLICT, message),
            other => service_unavailable(other),
        })
    })?;
    workspace::audit(
        &mut tx,
        &caller.workspace.id,
        caller.actor_kind(),
        caller.actor_id(),
        "webhook.register",
        Some(&made.endpoint.id),
        &serde_json::json!({
            "url": made.endpoint.url,
            "event_types": made.endpoint.event_types,
            "event_versions": made.endpoint.event_versions,
        }),
        now,
    )
    .await
    .map_err(|e| r(service_unavailable(e)))?;
    tx.commit().await.map_err(|e| r(service_unavailable(e)))?;
    let mut value = crate::webhook_desk::endpoint_json(&made.endpoint);
    value["secret"] = serde_json::Value::String(made.secret);
    value["secret_note"] = serde_json::Value::String(
        "This is the only time this secret is shown. Store it now. It cannot be read back."
            .to_owned(),
    );
    Ok((StatusCode::CREATED, Json(value)))
}

/// POST `/v1/seller-workspace/webhooks/{id}/disable` — turn one off; its delivery history stays.
///
/// # Errors
/// As [`resolve`]; `403 missing_scope` without `webhooks.write`; `404` for an endpoint this
/// workspace does not own, or one already off.
pub async fn disable_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(endpoint_id): Path<String>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let caller = resolve(&state, &headers).await?;
    caller.require_write(Scope::WebhooksWrite)?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let disabled = ever_now_plugin_webhooks::store::disable_for_workspace(
        &mut tx,
        &caller.workspace.id,
        &endpoint_id,
    )
    .await
    .map_err(service_unavailable)?;
    if !disabled {
        return Err(refuse(
            StatusCode::NOT_FOUND,
            "endpoint_not_found",
            "no such live endpoint in this workspace",
        ));
    }
    workspace::audit(
        &mut tx,
        &caller.workspace.id,
        caller.actor_kind(),
        caller.actor_id(),
        "webhook.disable",
        Some(&endpoint_id),
        &serde_json::json!({}),
        now,
    )
    .await
    .map_err(service_unavailable)?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok(Json(
        serde_json::json!({ "id": endpoint_id, "disabled": true }),
    ))
}

/// PATCH `/v1/seller-workspace/webhooks/{id}` — replace one endpoint's version pins (spec 033
/// FR-002), audited.
///
/// # Errors
/// As [`resolve`]; `403 missing_scope` without `webhooks.write`; `404` for an endpoint this
/// workspace does not own, or one disabled; `422` for a pin the catalogue cannot honour.
pub async fn set_webhook_versions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(endpoint_id): Path<String>,
    body: crate::auth::DeferredJson<crate::webhook_desk::PinsBody>,
) -> Result<Json<serde_json::Value>, Refused> {
    let caller = resolve(&state, &headers).await?;
    caller.require_write(Scope::WebhooksWrite)?;
    let body = crate::auth::body_after_authority(body)?;
    let r = Refused::from;
    let Some(pool) = state.pool.as_ref() else {
        return Err(r((
            StatusCode::SERVICE_UNAVAILABLE,
            "no database".to_owned(),
        )));
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool
        .acquire()
        .await
        .map_err(|e| r(service_unavailable(e)))?;
    refuse_over_rate(
        &mut conn,
        &caller.workspace.id,
        None,
        WRITES_PER_MINUTE,
        now,
    )
    .await?;
    let mut tx = conn.begin().await.map_err(|e| r(service_unavailable(e)))?;
    let updated = ever_now_plugin_webhooks::store::set_pins(
        &mut tx,
        ever_now_plugin_webhooks::store::Owner::Workspace(&caller.workspace.id),
        &endpoint_id,
        &body.event_versions,
    )
    .await
    .map_err(|error| {
        r(match error {
            EverNowError::Invalid(message) => (StatusCode::UNPROCESSABLE_ENTITY, message),
            other => service_unavailable(other),
        })
    })?;
    let Some(endpoint) = updated else {
        return Err(r(refuse(
            StatusCode::NOT_FOUND,
            "endpoint_not_found",
            "no such live endpoint in this workspace",
        )));
    };
    workspace::audit(
        &mut tx,
        &caller.workspace.id,
        caller.actor_kind(),
        caller.actor_id(),
        "webhook.versions",
        Some(&endpoint_id),
        &serde_json::json!({ "event_versions": endpoint.event_versions }),
        now,
    )
    .await
    .map_err(|e| r(service_unavailable(e)))?;
    tx.commit().await.map_err(|e| r(service_unavailable(e)))?;
    Ok(Json(crate::webhook_desk::endpoint_json(&endpoint)))
}

/// GET `/v1/seller-workspace/events?after=` — the workspace's replay (FR-017): exactly the events
/// its endpoints are addressed, read in outbox order, so an Ever Ops instance that missed deliveries
/// recovers them. The boundary is `store::workspace_topics` — the fan-out's own rule, not a second
/// one that could drift from it.
///
/// # Errors
/// As [`resolve`].
pub async fn events(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<crate::webhook_desk::ReplayQuery>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let caller = resolve(&state, &headers).await?;
    require_event_read(&caller)?;
    let names_buyers = names_buyers(&caller);
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let limit = query
        .limit
        .unwrap_or(50)
        .clamp(1, crate::webhook_desk::REPLAY_MAX);
    let after = query.after.unwrap_or_default();
    // In the statement, never over the result: a cursor that advanced past rows the caller may
    // not see would make a recovering receiver skip its own events.
    let topics = ever_now_plugin_webhooks::store::workspace_topics(&mut conn, &caller.workspace.id)
        .await
        .map_err(service_unavailable)?;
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
    let events = rows
        .iter()
        .map(|row| {
            // The delivered body, item for item (spec 033 FR-001): the same `id` a pushed
            // delivery carries, so a receiver that dedupes on it acts once across both paths.
            let event_type: String = row.try_get("event_type").map_err(service_unavailable)?;
            let mut data: serde_json::Value = row.try_get("data").map_err(service_unavailable)?;
            if event_type == ever_now_plugin_auction::engine::CONTACT_EXCHANGE_READY
                && !names_buyers
                && data.get("buyer_handle").is_some()
            {
                data["buyer_handle"] = serde_json::Value::Null;
            }
            Ok(ever_now_plugin_webhooks::store::event_body(
                &row.try_get::<String, _>("id")
                    .map_err(service_unavailable)?,
                &event_type,
                row.try_get("created_at").map_err(service_unavailable)?,
                &data,
            ))
        })
        .collect::<Result<Vec<_>, Refusal>>()?;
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

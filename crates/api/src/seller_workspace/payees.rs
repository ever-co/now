// SPDX-License-Identifier: Apache-2.0
//! Payees and payout routing for a seller workspace (spec 034 FR-026–FR-033, ruling D120).
//!
//! # One connected account, many seller accounts
//!
//! A workspace may hold dozens of seller accounts and one receiving position. The rail keeps ONE
//! KYC record per connected account, held by the account that onboarded it; the workspace holds a
//! **grant** to route payouts there, and each account carries a **route**. Transfers read the
//! route first and fall back to the account's own payee, so a personal seller is paid at the payee
//! it onboarded (FR-029), and one `account.updated` updates the standing of every routed account at
//! once (FR-030). Tier, guard and refusal window stay the selling account's own (FR-031).
//!
//! # Who may do what
//!
//! - Attaching or detaching a payee, and onboarding the workspace's own, are **owner-only** with
//!   a code if enrolled (FR-049): they decide where money may go. A credential is refused them.
//! - Choosing an account's payee among the attached ones is `payouts.route` for a credential, or an
//!   owner or admin signed in — a least-privilege scope of its own (spec 034 deviation 1).
//! - Reading the payees is open to every caller of the workspace.
//!
//! # No rail identifier leaves this module
//!
//! A payee is named by [`payee_id`] — a digest of its entity and position — never by the rail's
//! own identifier for the connected account.

use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
};
use ever_now_auth::workspace::{self, ActorKind, Scope, WRITES_PER_MINUTE};
use ever_now_checkout::CheckoutDeps;
use ever_now_checkout::backend::{
    GrantKind, GrantedPayee, PayeeRecord, RegisteredPayee, RevokeOutcome, RouteOutcome, payee_id,
};
use ever_now_checkout::payouts::{self, StartedFrom};
use ever_now_core::PlatformEntity;
use serde::Deserialize;
use sqlx::Acquire as _;
use time::OffsetDateTime;

use super::{
    Caller, Refusal, Refused, check_owner_factor, owned_or_404, refuse, refuse_over_rate, resolve,
    rfc3339, service_unavailable, suspended,
};
use crate::AppState;

/// The version of the seller-of-record terms an owner accepts when attaching such a payee
/// (FR-028, FR-052). Drafted now, reviewed by counsel later (D112).
pub const SELLER_OF_RECORD_TERMS_VERSION: &str = "2026-10-29";

/// What an owner is told before attaching a seller-of-record payee — the terms shown at
/// attachment (FR-028).
pub const SELLER_OF_RECORD_TERMS: &str = "Attaching this payee makes its holder the seller of \
    record for every sale of every account you route to it: the buyer is charged by Ever Now, and \
    the seller's net of each sale is transferred to this payee, not to you. You settle with the \
    payee's holder under your own agreement with them. You can route an account elsewhere at any \
    time; the payee cannot be detached while any account is routed to it.";

pub(super) fn deps(state: &AppState) -> Result<&CheckoutDeps, Refusal> {
    state.checkout.as_ref().ok_or_else(|| {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            "this deployment has no payout rail".to_owned(),
        )
    })
}

pub(super) fn entity_of(caller: &Caller) -> Result<PlatformEntity, Refusal> {
    PlatformEntity::new(caller.workspace.platform_entity.clone()).map_err(service_unavailable)
}

fn standing_json(record: &PayeeRecord) -> serde_json::Value {
    serde_json::json!({
        "can_receive": record.can_receive,
        "onboarding_complete": record.onboarding_complete,
        "blocked_reason": record.blocked_reason,
        "requirements_due": record.outstanding,
        "last_read_at": record.last_read_at.map(rfc3339),
    })
}

pub(super) fn granted_json(
    entity: &PlatformEntity,
    payee: &GrantedPayee,
    owner_account_id: &str,
) -> serde_json::Value {
    serde_json::json!({
        "id": payee_id(entity, &payee.record.position),
        "kind": payee.kind.token(),
        "label": payee.label.clone().unwrap_or_else(|| match payee.kind {
            GrantKind::Own => "Your own payee".to_owned(),
            GrantKind::SellerOfRecord => "Seller of record".to_owned(),
        }),
        "entity": entity.as_str(),
        "kyc": standing_json(&payee.record),
        "accounts_routed": payee.routed_accounts,
        // Whose KYC record it is: an `own` payee is the person who onboarded it, and after an
        // ownership transfer that may no longer be the owner.
        "held_by_owner": payee.holder_account_id == owner_account_id,
        "granted_at": rfc3339(payee.granted_at),
    })
}

/// How many of the workspace's accounts are routed to an `own` payee `account_id` holds — what an
/// ownership transfer away from that person would leave paid into their personal account.
pub(super) async fn routed_to_own_payee_of(
    conn: &mut sqlx::PgConnection,
    state: &AppState,
    caller: &Caller,
    account_id: &str,
) -> Result<i64, Refusal> {
    let Some(deps) = state.checkout.as_ref() else {
        return Ok(0);
    };
    let entity = entity_of(caller)?;
    Ok(deps
        .backend
        .workspace_payees(conn, &entity, &caller.workspace.id)
        .await
        .map_err(service_unavailable)?
        .iter()
        .filter(|payee| payee.kind == GrantKind::Own && payee.holder_account_id == account_id)
        .map(|payee| payee.routed_accounts)
        .sum())
}

fn registered_json(entity: &PlatformEntity, payee: &RegisteredPayee) -> serde_json::Value {
    serde_json::json!({
        "id": payee_id(entity, &payee.record.position),
        "kind": GrantKind::SellerOfRecord.token(),
        "label": payee.label,
        "entity": entity.as_str(),
        "kyc": standing_json(&payee.record),
        "registered_at": rfc3339(payee.registered_at),
        "terms": {
            "version": SELLER_OF_RECORD_TERMS_VERSION,
            "text": SELLER_OF_RECORD_TERMS,
        },
    })
}

/// The workspace's attached payees, as `GET /` and `GET /payees` show them. Empty on a deployment
/// with no payout rail — there is nothing to attach there.
pub(super) async fn workspace_payees_json(
    conn: &mut sqlx::PgConnection,
    state: &AppState,
    caller: &Caller,
) -> Result<Vec<serde_json::Value>, Refusal> {
    let Some(deps) = state.checkout.as_ref() else {
        return Ok(Vec::new());
    };
    let entity = entity_of(caller)?;
    let payees = deps
        .backend
        .workspace_payees(conn, &entity, &caller.workspace.id)
        .await
        .map_err(service_unavailable)?;
    Ok(payees
        .iter()
        .map(|payee| granted_json(&entity, payee, &caller.workspace.owner_account_id))
        .collect())
}

/// The id of the payee an account's payouts are routed to, if a route is set.
pub(super) async fn account_payee_id(
    conn: &mut sqlx::PgConnection,
    state: &AppState,
    platform_entity: &str,
    account_id: &str,
) -> Result<Option<String>, Refusal> {
    let Some(deps) = state.checkout.as_ref() else {
        return Ok(None);
    };
    let entity = PlatformEntity::new(platform_entity.to_owned()).map_err(service_unavailable)?;
    Ok(deps
        .backend
        .account_route(conn, &entity, account_id)
        .await
        .map_err(service_unavailable)?
        .map(|position| payee_id(&entity, &position)))
}

/// Asks the rail how the workspace's own payee stands, while it cannot be paid yet: the owner who
/// comes back from the rail's form lands on a page that shows this list, and the rail's own
/// message can be late or lost. No answer leaves the stored standing, which the list then shows.
async fn refresh_own_payee(state: &AppState, pool: &sqlx::PgPool, caller: &Caller) {
    let Some(deps) = state.checkout.as_ref() else {
        return;
    };
    let owner = &caller.workspace.owner_account_id;
    let read = payouts::standing(pool, deps, owner, OffsetDateTime::now_utc()).await;
    if let Err(error) = read {
        tracing::warn!(workspace = caller.workspace.id, %error, "own payee's standing not read");
    }
}

/// GET `/v1/seller-workspace/payees` — the payees the workspace may route payouts to, each with its
/// KYC state and how many accounts are routed there. The state of the workspace's own payee is read
/// from the rail when what is stored is old and says it cannot be paid.
///
/// # Errors
/// As [`resolve`].
pub async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, Refusal> {
    let caller = resolve(&state, &headers).await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    refresh_own_payee(&state, pool, &caller).await;
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let payees = workspace_payees_json(&mut conn, &state, &caller).await?;
    Ok(Json(serde_json::json!({ "payees": payees })))
}

/// GET `/v1/seller-workspace/payees/available` — the seller-of-record payees an owner may attach
/// under the workspace's entity (FR-028, FR-032), each with the terms shown at attachment.
///
/// # Errors
/// As [`resolve`]; `403 console_only` to a credential; `403` to a member; `503` without a rail.
pub async fn available(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, Refusal> {
    let caller = resolve(&state, &headers).await?;
    caller.console_person("choose a payee to attach", false)?;
    let deps = deps(&state)?;
    let entity = entity_of(&caller)?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let registered = deps
        .backend
        .sellers_of_record(&mut conn, &entity)
        .await
        .map_err(service_unavailable)?;
    Ok(Json(serde_json::json!({
        "payees": registered.iter().map(|payee| registered_json(&entity, payee)).collect::<Vec<_>>(),
    })))
}

/// The body of `POST /v1/seller-workspace/payees`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttachBody {
    /// The payee, as `GET /payees/available` names it.
    pub payee_id: String,
    /// The seller-of-record terms version the owner was shown and accepts.
    pub accept_terms_version: String,
}

/// POST `/v1/seller-workspace/payees` — the owner attaches a seller-of-record payee, with the
/// second factor if enrolled and the terms accepted (FR-028, FR-049).
///
/// # Errors
/// As [`resolve`]; `403 console_only` to a credential; `403 owner_only`; `403
/// second_factor_required` / `second_factor_invalid`; `404 payee_not_found` for a payee not
/// registered under the workspace's entity; `422 terms_not_accepted`; `503` without a rail.
pub async fn attach(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: crate::auth::DeferredJson<AttachBody>,
) -> Result<(StatusCode, Json<serde_json::Value>), Refusal> {
    let caller = resolve(&state, &headers).await?;
    let owner = caller.console_person("attach a payee", true)?.clone();
    if caller.workspace.suspended_at.is_some() {
        return Err(suspended());
    }
    let body = crate::auth::body_after_authority(body)?;
    if body.accept_terms_version.trim() != SELLER_OF_RECORD_TERMS_VERSION {
        return Err(refuse(
            StatusCode::UNPROCESSABLE_ENTITY,
            "terms_not_accepted",
            &format!(
                "attaching a seller-of-record payee needs the seller-of-record terms accepted: \
                 send accept_terms_version `{SELLER_OF_RECORD_TERMS_VERSION}` after showing them \
                 (GET /v1/seller-workspace/payees/available carries the text)"
            ),
        ));
    }
    check_owner_factor(&state, &headers, &owner).await?;
    let deps = deps(&state)?;
    let entity = entity_of(&caller)?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    // Only a payee registered under the workspace's OWN entity is offered, so one onboarded under
    // another merchant of record is a miss here, never an attachment (FR-032).
    let registered = deps
        .backend
        .sellers_of_record(&mut tx, &entity)
        .await
        .map_err(service_unavailable)?;
    let Some(payee) = registered
        .iter()
        .find(|payee| payee_id(&entity, &payee.record.position) == body.payee_id.trim())
    else {
        return Err(refuse(
            StatusCode::NOT_FOUND,
            "payee_not_found",
            "no seller-of-record payee with that id is registered for this workspace's merchant \
             of record",
        ));
    };
    deps.backend
        .grant_payee(
            &mut tx,
            &entity,
            &payee.record.position,
            &caller.workspace.id,
            GrantKind::SellerOfRecord,
            &owner.id,
            now,
        )
        .await
        .map_err(service_unavailable)?;
    let id = payee_id(&entity, &payee.record.position);
    workspace::audit(
        &mut tx,
        &caller.workspace.id,
        ActorKind::Session,
        &owner.id,
        "payee.attach",
        Some(&id),
        &serde_json::json!({
            "kind": GrantKind::SellerOfRecord.token(),
            "label": payee.label,
            "terms_version": SELLER_OF_RECORD_TERMS_VERSION,
        }),
        now,
    )
    .await
    .map_err(service_unavailable)?;
    tx.commit().await.map_err(service_unavailable)?;
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let attached = workspace_payees_json(&mut conn, &state, &caller)
        .await?
        .into_iter()
        .find(|payee| payee["id"] == serde_json::json!(id))
        .unwrap_or(serde_json::Value::Null);
    Ok((StatusCode::CREATED, Json(attached)))
}

/// The body of `POST /v1/seller-workspace/payees/onboard`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OnboardBody {
    /// ISO-3166 alpha-2, e.g. `US` — refused when outside the entity's payout regions (D72 §2.3).
    pub country: String,
}

/// POST `/v1/seller-workspace/payees/onboard` — the owner starts (or resumes) the Express
/// onboarding of the workspace's OWN payee, with a code if enrolled (FR-027). The KYC record is the
/// owner's account's; the workspace is granted it as its own the moment the position exists.
///
/// # Errors
/// As [`attach`]; `409 entity_mismatch` when the workspace contracts with a merchant of record
/// this deployment does not onboard for; `422` for a country outside the payout regions; `502`
/// when the rail refuses; `503` without a rail or when it gives no usable answer. The last two
/// say so in this product's words, and the rail's own text goes to the log
/// (`crate::payouts::onboarding_refused`).
pub async fn onboard(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: crate::auth::DeferredJson<OnboardBody>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let caller = resolve(&state, &headers).await?;
    let owner = caller
        .console_person("onboard the workspace's payee", true)?
        .clone();
    if caller.workspace.suspended_at.is_some() {
        return Err(suspended());
    }
    let body = crate::auth::body_after_authority(body)?;
    if body.country.len() != 2 || !body.country.chars().all(|c| c.is_ascii_alphabetic()) {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "country must be a two-letter ISO-3166 code, e.g. US".to_owned(),
        ));
    }
    check_owner_factor(&state, &headers, &owner).await?;
    let deps = deps(&state)?;
    let entity = entity_of(&caller)?;
    if entity != deps.scope.platform_entity {
        return Err(refuse(
            StatusCode::CONFLICT,
            "entity_mismatch",
            &format!(
                "this workspace contracts with `{entity}`, and this deployment onboards payees for \
                 `{}` only; a payee is attachable only under the entity it was onboarded with",
                deps.scope.platform_entity
            ),
        ));
    }
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    // A person always has a mailbox (the workspace-owned accounts are the ones without), and the
    // rail's onboarding is addressed to the person who will complete the KYC.
    let Some(email) = owner.email.as_deref() else {
        return Err((
            StatusCode::CONFLICT,
            "the workspace owner has no address to onboard with".to_owned(),
        ));
    };
    let profile_url = match owner.handle.as_deref() {
        Some(handle) => ever_now_core::profile_url(&deps.web_url, handle),
        None => deps.web_url.clone(),
    };
    let now = OffsetDateTime::now_utc();
    let started = payouts::onboard_at(
        pool,
        deps,
        &owner.id,
        &profile_url,
        email,
        &body.country,
        StartedFrom::Workspace(&caller.workspace.id),
    )
    .await
    .map_err(service_unavailable)?;
    let (url, expires_at) = match started {
        Ok(started) => started,
        // The owner's console is told what happened in this product's words; the rail's own
        // account of it, which can name the provider's account, goes to the log.
        Err(refusal) => return Err(crate::payouts::onboarding_refused(&owner.id, &refusal)),
    };
    let id = grant_own(
        pool,
        deps,
        &entity,
        &caller,
        &owner.id,
        &body.country.to_ascii_uppercase(),
        now,
    )
    .await?;
    Ok(Json(serde_json::json!({
        "payee_id": id,
        "url": url,
        "expires_at": expires_at.unix_timestamp(),
    })))
}

/// Grants the workspace the payee its owner just onboarded, as its own, and audits it — in one
/// transaction, after the rail call (no transaction is ever held across it).
async fn grant_own(
    pool: &sqlx::PgPool,
    deps: &CheckoutDeps,
    entity: &PlatformEntity,
    caller: &Caller,
    owner_id: &str,
    country: &str,
    now: OffsetDateTime,
) -> Result<String, Refusal> {
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let record = deps
        .backend
        .payee(&mut tx, entity, owner_id)
        .await
        .map_err(service_unavailable)?
        .ok_or_else(|| {
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "the rail answered with an onboarding link but no receiving position was recorded"
                    .to_owned(),
            )
        })?;
    deps.backend
        .grant_payee(
            &mut tx,
            entity,
            &record.position,
            &caller.workspace.id,
            GrantKind::Own,
            owner_id,
            now,
        )
        .await
        .map_err(service_unavailable)?;
    let id = payee_id(entity, &record.position);
    workspace::audit(
        &mut tx,
        &caller.workspace.id,
        ActorKind::Session,
        owner_id,
        "payee.onboard",
        Some(&id),
        &serde_json::json!({ "kind": GrantKind::Own.token(), "country": country }),
        now,
    )
    .await
    .map_err(service_unavailable)?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok(id)
}

/// POST `/v1/seller-workspace/payees/{id}/detach` — the owner removes a payee from the workspace,
/// with a code if enrolled; refused while any account is routed to it (FR-033).
///
/// # Errors
/// As [`attach`]; `404 payee_not_found` for a payee the workspace does not hold; `409
/// payee_in_use` while accounts are routed to it.
pub async fn detach(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let caller = resolve(&state, &headers).await?;
    let owner = caller.console_person("detach a payee", true)?.clone();
    check_owner_factor(&state, &headers, &owner).await?;
    let deps = deps(&state)?;
    let entity = entity_of(&caller)?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let not_found = || {
        refuse(
            StatusCode::NOT_FOUND,
            "payee_not_found",
            "this workspace holds no payee with that id",
        )
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let held = deps
        .backend
        .workspace_payees(&mut tx, &entity, &caller.workspace.id)
        .await
        .map_err(service_unavailable)?;
    let Some(payee) = held
        .iter()
        .find(|payee| payee_id(&entity, &payee.record.position) == id)
    else {
        return Err(not_found());
    };
    match deps
        .backend
        .revoke_payee_grant(
            &mut tx,
            &entity,
            &payee.record.position,
            &caller.workspace.id,
            &owner.id,
            now,
        )
        .await
        .map_err(service_unavailable)?
    {
        RevokeOutcome::Revoked => {}
        RevokeOutcome::NotGranted => return Err(not_found()),
        RevokeOutcome::InUse { accounts } => {
            return Err(refuse(
                StatusCode::CONFLICT,
                "payee_in_use",
                &format!(
                    "{accounts} account(s) of this workspace are routed to this payee; route them \
                     to another payee first (PUT /v1/seller-workspace/accounts/{{id}}/payee)"
                ),
            ));
        }
    }
    workspace::audit(
        &mut tx,
        &caller.workspace.id,
        ActorKind::Session,
        &owner.id,
        "payee.detach",
        Some(&id),
        &serde_json::json!({ "kind": payee.kind.token() }),
        now,
    )
    .await
    .map_err(service_unavailable)?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok(Json(
        serde_json::json!({ "ok": true, "id": id, "detached": true }),
    ))
}

/// The body of `PUT /v1/seller-workspace/accounts/{id}/payee`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteBody {
    /// One of the workspace's attached payees.
    pub payee_id: String,
}

/// PUT `/v1/seller-workspace/accounts/{id}/payee` — route an account's payouts to one of the
/// workspace's attached payees (FR-017, FR-033). Idempotent: routing it where it already goes
/// changes nothing and writes no audit row.
///
/// # Errors
/// As [`resolve`]; `403 missing_scope` without `payouts.route`; `404` for an account outside the
/// workspace; `422 payee_not_attached` for a payee the workspace does not hold; `409
/// payee_cannot_receive` moving an account that is on sale to a payee that cannot receive yet;
/// `429` over the write rate; `503` without a rail.
pub async fn route(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(account_id): Path<String>,
    body: crate::auth::DeferredJson<RouteBody>,
) -> Result<Json<serde_json::Value>, Refused> {
    let caller = resolve(&state, &headers).await?;
    caller.require_write(Scope::PayoutsRoute)?;
    let body = crate::auth::body_after_authority(body)?;
    let deps = deps(&state)?;
    let entity = entity_of(&caller)?;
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
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let owned = owned_or_404(&mut tx, &caller, &account_id).await?;
    let not_attached = || -> Refused {
        refuse(
            StatusCode::UNPROCESSABLE_ENTITY,
            "payee_not_attached",
            "that payee is not attached to this workspace; the owner attaches payees in the \
             console, and GET /v1/seller-workspace/payees lists the ones you can route to",
        )
        .into()
    };
    let held = deps
        .backend
        .workspace_payees(&mut tx, &entity, &caller.workspace.id)
        .await
        .map_err(service_unavailable)?;
    let Some(payee) = held
        .iter()
        .find(|payee| payee_id(&entity, &payee.record.position) == body.payee_id.trim())
    else {
        return Err(not_attached());
    };
    // The rule, held from the other side. An account that is ON SALE is paid at the payee it is
    // routed to, so it may not be moved to one that cannot receive: that would leave on sale,
    // one step later, exactly what a resume refuses (`refuse_sale_without_payee`). A paused
    // account may be routed to any payee the workspace holds, which is how an owner prepares an
    // account while the payee's onboarding is still under way. The listing is locked first, so
    // a resume cannot land between this read and the route: it waits, and then reads the route
    // this request wrote.
    if !payee.record.can_receive
        && let Some(handle) = owned.handle.as_deref()
        && ever_now_plugin_auction::store::lock_listing(&mut tx, handle)
            .await
            .map_err(service_unavailable)?
            .is_some_and(|listing| !listing.paused)
    {
        return Err(refuse(
            StatusCode::CONFLICT,
            super::PAYEE_CANNOT_RECEIVE,
            "this account is on sale, and that payee cannot receive payouts yet: route it to a \
             payee that can, or pause the account first",
        )
        .into());
    }
    let changed = match deps
        .backend
        .route_account(
            &mut tx,
            &entity,
            &owned.id,
            &caller.workspace.id,
            &payee.record.position,
            caller.actor_id(),
            now,
        )
        .await
        .map_err(service_unavailable)?
    {
        RouteOutcome::Routed { changed } => changed,
        RouteOutcome::NotAttached => return Err(not_attached()),
    };
    let id = payee_id(&entity, &payee.record.position);
    if changed {
        workspace::audit(
            &mut tx,
            &caller.workspace.id,
            caller.actor_kind(),
            caller.actor_id(),
            "account.payee",
            Some(&owned.id),
            &serde_json::json!({ "payee_id": id }),
            now,
        )
        .await
        .map_err(service_unavailable)?;
    }
    tx.commit().await.map_err(service_unavailable)?;
    Ok(Json(serde_json::json!({
        "account_id": owned.id,
        "payee_id": id,
        "changed": changed,
    })))
}

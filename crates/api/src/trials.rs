// SPDX-License-Identifier: Apache-2.0
//! Trial applications over HTTP (spec 040 phase A, ruling D124).
//!
//! A listing may offer a trial. A signed-in person applies with the address they signed in with, and
//! the seller approves or declines: in the console for a seller who signs in as themselves, here,
//! and through `/v1/seller-workspace/trial-applications` for the accounts of a workspace
//! ([`crate::seller_workspace::trials`]). Both decide through [`decide`], so a rule cannot hold on
//! one of them only.
//!
//! # What this module composes
//!
//! The trials plugin owns the application, its state machine and the rule of one trial per company
//! per seller. It reads no other plugin's tables (T4), so this root hands it the seller's workspace
//! and hours, holds the operator window an approval needs, and fills the seller's own facts onto the
//! events, all in the transaction that decides.
//!
//! # Nothing is charged here
//!
//! An approval writes the fee down and the deadline to pay it by. Taking that payment is another
//! route's work.
//!
//! # The text is private
//!
//! An application is shown to the person who wrote it and to the seller it was sent to, and to
//! nobody else. The applicant's account id is shown to neither (D86).

use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
};
use ever_now_core::EverNowError;
use ever_now_plugin_auction::operator::{self, Holder, StartRule};
use ever_now_plugin_auction::pool::{self, Settlement};
use ever_now_plugin_auction::store::{self as listings, ListingRow};
use ever_now_plugin_trials::{
    Answers, Application, DecidedBy, Grant, MANIFEST, NewApplication, Refusal as Refused, Seller,
    Start, Status, TrialPolicy, store,
};
use serde::Deserialize;
use sqlx::{Acquire as _, PgConnection};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use crate::AppState;
use crate::auth::{DeferredJson, body_after_authority};

/// A refusal in this API's shape.
type Refusal = (StatusCode, String);

/// The largest page of applications.
pub const PAGE_MAX: i64 = 100;
/// The page when none is asked for.
const PAGE_DEFAULT: i64 = 50;
/// The most of their own applications a person reads at once.
const MINE_MAX: i64 = 200;

fn service_unavailable<E: core::fmt::Display>(error: E) -> Refusal {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

fn refuse(status: StatusCode, code: &str, sentence: &str) -> Refusal {
    (status, format!("{code}: {sentence}"))
}

/// The plugin's refusal with the status it answers under.
fn refused(refusal: &Refused) -> Refusal {
    let status = match refusal {
        Refused::NoCompany => StatusCode::UNPROCESSABLE_ENTITY,
        Refused::TooMany => StatusCode::TOO_MANY_REQUESTS,
        Refused::CompanyHasTrial { .. }
        | Refused::AlreadyApplied { .. }
        | Refused::AlreadyDecided { .. }
        | Refused::FreeMail => StatusCode::CONFLICT,
    };
    refuse(status, refusal.code(), &refusal.sentence())
}

fn rfc3339(at: OffsetDateTime) -> String {
    at.format(&Rfc3339).unwrap_or_default()
}

// ── the offer ────────────────────────────────────────────────────────────────

/// Writes whether a listing offers a trial and how long it lasts (FR-001), for the two routes that
/// write a listing. Called after the listing itself is written and before the change is published.
/// A body that names neither field keeps what is stored, and the stored offer is still judged
/// against the listing as this save leaves it: a currency the fee is not charged in cannot keep one.
///
/// # Errors
/// `422` for a trial without its length, a length this deployment does not allow, or a currency the
/// fee is not charged in; `503` on storage failure.
pub(crate) async fn write_offer(
    tx: &mut PgConnection,
    seller: &str,
    offered: Option<bool>,
    hours: Option<i16>,
    policy: &TrialPolicy,
) -> Result<(), Refusal> {
    let unprocessable = |sentence: String| (StatusCode::UNPROCESSABLE_ENTITY, sentence);
    let Some(listing) = listings::read_listing(&mut *tx, seller)
        .await
        .map_err(service_unavailable)?
    else {
        return Ok(());
    };
    let wanted = match (offered, hours) {
        (None, None) => listing.trial_hours,
        (None, Some(_)) => {
            return Err(unprocessable(
                "send `trial_offered` with `trial_hours`: the two are written together".to_owned(),
            ));
        }
        (Some(false), _) => None,
        (Some(true), None) => {
            return Err(unprocessable(
                "say how long the trial lasts: send `trial_hours` with `trial_offered: true`"
                    .to_owned(),
            ));
        }
        (Some(true), Some(hours)) => Some(hours),
    };
    if let Some(hours) = wanted
        && let Some(refusal) = policy.refuses_offer(hours, listing.floor.currency())
    {
        return Err(unprocessable(refusal));
    }
    if wanted != listing.trial_hours {
        listings::set_trial(&mut *tx, seller, wanted)
            .await
            .map_err(service_unavailable)?;
    }
    Ok(())
}

/// The seller's listing and the length of the trial it offers.
///
/// # Errors
/// `404 no_trial` for a seller who lists nothing, offers no trial, or is closed.
async fn offer_of(
    conn: &mut PgConnection,
    seller: &str,
    policy: &TrialPolicy,
) -> Result<(ListingRow, i16), Refusal> {
    let none = || {
        refuse(
            StatusCode::NOT_FOUND,
            "no_trial",
            &format!("`{seller}` offers no trial"),
        )
    };
    let listing = listings::read_listing(conn, seller)
        .await
        .map_err(service_unavailable)?
        .ok_or_else(none)?;
    let hours = offered_hours(&listing, policy).ok_or_else(none)?;
    Ok((listing, hours))
}

/// How long the listing's trial lasts, or `None` when it offers none this deployment can sell.
fn offered_hours(listing: &ListingRow, policy: &TrialPolicy) -> Option<i16> {
    listing.trial_hours.filter(|hours| {
        policy
            .refuses_offer(*hours, listing.floor.currency())
            .is_none()
    })
}

/// The trial a seller offers, as every surface that shows their listing states it (FR-019), or
/// `None` when they offer none.
///
/// # Errors
/// `503` on storage failure.
pub(crate) async fn offered(
    conn: &mut PgConnection,
    seller: &str,
    policy: &TrialPolicy,
) -> Result<Option<serde_json::Value>, Refusal> {
    let listing = listings::read_listing(conn, seller)
        .await
        .map_err(service_unavailable)?;
    Ok(listing.and_then(|listing| offer_json(&listing, policy)))
}

/// The trial `listing` offers, in the one shape of every public read (spec 042), or `None`.
pub(crate) fn offer_json(listing: &ListingRow, policy: &TrialPolicy) -> Option<serde_json::Value> {
    let hours = offered_hours(listing, policy)?;
    Some(serde_json::json!({
        "offered": true,
        "hours": hours,
        "fee_minor": policy.fee.minor(),
        "currency": policy.fee.currency().code(),
    }))
}

/// Whether what this listing sells is hours used over time (D123), which its trial then is too.
fn sold_over_time(listing: &ListingRow) -> bool {
    matches!(listing.settlement, Settlement::Pool { .. })
}

/// The start the seller's market offers now, or `None` when it offers none.
async fn next_start(
    conn: &mut PgConnection,
    seller: &str,
    now: OffsetDateTime,
) -> Result<Option<OffsetDateTime>, Refusal> {
    let starts = ever_now_plugin_auction::matching::next_starts(conn, &[seller.to_owned()], now)
        .await
        .map_err(service_unavailable)?;
    Ok(starts.get(seller).and_then(|next| next.start))
}

/// How a trial's start is found on this listing, as the application records it.
const fn start_basis(rule: StartRule) -> &'static str {
    match rule {
        StartRule::Queue => "queue",
        StartRule::OperatorSlots => "operator_slot",
    }
}

/// GET `/v1/sellers/{seller}/trial` — the trial a seller offers, as the form states it before
/// anybody applies: how long, what it costs, and when it would start (FR-004).
///
/// # Errors
/// `404 no_trial` when the seller offers none; `503` without a database.
pub async fn terms(
    State(state): State<AppState>,
    Path(seller): Path<String>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let policy = &state.trial_policy;
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    crate::seller_workspace::refuse_closed_seller(&mut conn, &seller).await?;
    let (listing, hours) = offer_of(&mut conn, &seller, policy).await?;
    let start = next_start(&mut conn, &seller, now).await?;
    let intake = ever_now_plugin_profiles::store::profile(&mut conn, &seller)
        .await
        .map_err(service_unavailable)?
        .and_then(|(card, _)| card.intake);
    Ok(Json(serde_json::json!({
        "seller": seller,
        "hours": hours,
        "valid_days": sold_over_time(&listing).then(|| policy.valid_days()),
        "fee": {
            "amount_minor": policy.fee.minor(),
            "currency": policy.fee.currency().code(),
        },
        "fee_refundable": false,
        "decide_within_days": policy.decide_within.whole_days(),
        "pay_within_hours": policy.pay_within.whole_hours(),
        "starts_at": start.map(rfc3339),
        "start_basis": start_basis(listing.start_rule),
        "paused": listing.paused,
        "intake": intake,
    })))
}

// ── applying ─────────────────────────────────────────────────────────────────

/// The body of `POST /v1/sellers/{seller}/trial-applications`. The address is not in it: it is the
/// one the applicant signed in with, which is the only proof it is theirs.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplyBody {
    /// The company's name.
    #[serde(default)]
    pub company: Option<String>,
    /// Its website.
    #[serde(default)]
    pub website: Option<String>,
    /// Up to five repositories.
    #[serde(default)]
    pub repo_urls: Vec<String>,
    /// Up to ten tools.
    #[serde(default)]
    pub tools: Vec<String>,
    /// What they want done, up to 2,000 characters.
    pub what_they_want_to_do: String,
    /// The members of a team they ask for, by handle.
    #[serde(default)]
    pub requested_members: Option<Vec<String>>,
}

/// POST `/v1/sellers/{seller}/trial-applications` — apply for a trial (FR-003 to FR-006). Nothing is
/// charged. `201` with the application, or `200` with the open one when the same answers are sent
/// again.
///
/// # Errors
/// `401` without a session; `403` to a key, to a suspended account, and `own_trial` to the seller's
/// own people; `404 no_trial`; `409 company_has_trial`, `already_applied` or `seller_not_selling`;
/// `422` for answers outside the limits; `429 too_many_applications`.
pub async fn apply(
    State(state): State<AppState>,
    Path(seller): Path<String>,
    headers: HeaderMap,
    body: DeferredJson<ApplyBody>,
) -> Result<(StatusCode, Json<serde_json::Value>), Refusal> {
    let account = crate::auth::console_account(&state, &headers, "apply for a trial").await?;
    if let Some(refusal) = crate::auth::refuse_suspended(&account, "apply for a trial") {
        return Err(refusal);
    }
    let body = body_after_authority(body)?;
    let answers = Answers {
        company: body.company,
        website: body.website,
        repo_urls: body.repo_urls,
        tools: body.tools,
        what_they_want_to_do: body.what_they_want_to_do,
        requested_members: body.requested_members,
    }
    .checked()
    .map_err(|sentence| {
        refuse(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_application",
            &sentence,
        )
    })?;
    let Some(work_email) = account.email.clone() else {
        return Err(refused(&Refused::NoCompany));
    };
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    crate::seller_workspace::refuse_closed_seller(&mut conn, &seller).await?;
    let (listing, hours) = offer_of(&mut conn, &seller, &state.trial_policy).await?;
    if listing.paused {
        return Err(refuse(
            StatusCode::CONFLICT,
            "seller_not_selling",
            &format!("`{seller}` is not taking new work right now"),
        ));
    }
    let asked = seller_of(&mut conn, &seller).await?;
    refuse_own_trial(&state, &mut conn, &account, &asked).await?;
    if let Some(members) = answers.requested_members.as_deref() {
        refuse_unknown_members(&mut conn, &seller, members).await?;
    }
    let new = NewApplication {
        seller: asked,
        buyer_account: account.id.clone(),
        work_email,
        answers,
        hours,
        proposed_start: next_start(&mut conn, &seller, now).await?,
    };
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let recorded = ever_now_plugin_trials::apply(&mut tx, &new, &state.trial_policy, now)
        .await
        .map_err(service_unavailable)?
        .map_err(|refusal| refused(&refusal))?;
    let created = !recorded.effects.is_empty();
    publish(&mut tx, &state, recorded.effects).await?;
    tx.commit().await.map_err(service_unavailable)?;
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(application_json(&recorded.application))))
}

/// The seller as the plugin counts them: the handle, and the workspace its account is in.
async fn seller_of(conn: &mut PgConnection, handle: &str) -> Result<Seller, Refusal> {
    let account = ever_now_auth::account_by_handle(conn, handle)
        .await
        .map_err(service_unavailable)?;
    Ok(Seller {
        handle: handle.to_owned(),
        workspace_id: account.and_then(|account| account.workspace_id),
    })
}

/// A seller cannot try itself: not under its own account, not as one of its workspace's people, and
/// not from an account the rail knows to be the same person (D57).
///
/// # Errors
/// `403 own_trial`; `503` when the rail cannot answer, because a failed read is not "nobody".
async fn refuse_own_trial(
    state: &AppState,
    conn: &mut PgConnection,
    account: &ever_now_auth::Account,
    seller: &Seller,
) -> Result<(), Refusal> {
    let own = || {
        Err(refuse(
            StatusCode::FORBIDDEN,
            "own_trial",
            "a seller cannot apply for its own trial",
        ))
    };
    if account.handle.as_deref() == Some(seller.handle.as_str()) {
        return own();
    }
    if let Some(workspace) = seller.workspace_id.as_deref() {
        let role = ever_now_auth::workspace::member_role(conn, workspace, &account.id)
            .await
            .map_err(service_unavailable)?;
        if role.is_some() {
            return own();
        }
    }
    let linkage = state
        .checkout
        .as_ref()
        .filter(|deps| deps.backend.linkage_ready());
    if let Some(deps) = linkage {
        let pair = (seller.handle.clone(), account.id.clone());
        let linked = deps
            .backend
            .linked_parties(
                conn,
                &deps.scope.platform_entity,
                core::slice::from_ref(&pair.0),
                core::slice::from_ref(&pair.1),
            )
            .await
            .map_err(service_unavailable)?;
        if linked.contains(&pair) {
            return own();
        }
    }
    Ok(())
}

/// # Errors
/// `422 unknown_member` naming the first handle that is not a member the seller's page shows.
async fn refuse_unknown_members(
    conn: &mut PgConnection,
    seller: &str,
    asked: &[String],
) -> Result<(), Refusal> {
    let shown = ever_now_plugin_profiles::members::published_members(conn, seller)
        .await
        .map_err(service_unavailable)?;
    let unknown = asked.iter().find(|handle| {
        !shown
            .iter()
            .any(|member| member.handle.as_ref() == Some(*handle))
    });
    match unknown {
        None => Ok(()),
        Some(handle) => Err(refuse(
            StatusCode::UNPROCESSABLE_ENTITY,
            "unknown_member",
            &format!("`{handle}` is not a member of `{seller}`"),
        )),
    }
}

/// Publishes an application's events with the seller's own facts on them, and schedules its
/// deadline, in the transaction that wrote it.
async fn publish(
    tx: &mut PgConnection,
    state: &AppState,
    effects: ever_now_plugin_api::Effects,
) -> Result<(), Refusal> {
    let effects = ever_now_checkout::sale_facts::fill(tx, effects)
        .await
        .map_err(service_unavailable)?;
    ever_now_plugin_host::apply(
        tx,
        MANIFEST.id,
        MANIFEST.capabilities,
        &state.money_scope,
        &effects,
    )
    .await
    .map(|_| ())
    .map_err(service_unavailable)
}

// ── reading ──────────────────────────────────────────────────────────────────

/// An application as its two readers see it: the person who wrote it and the seller it was sent to.
/// Never the applicant's account id (D86): a seller who needs to name them has the address.
pub(crate) fn application_json(application: &Application) -> serde_json::Value {
    let answers = &application.answers;
    serde_json::json!({
        "id": application.id,
        "seller": application.seller_handle,
        "status": application.status.token(),
        "work_email": application.work_email,
        "company_key": application.company_key,
        "free_mail": application.free_mail,
        "company": answers.company,
        "website": answers.website,
        "repo_urls": answers.repo_urls,
        "tools": answers.tools,
        "what_they_want_to_do": answers.what_they_want_to_do,
        "requested_members": answers.requested_members,
        "hours": application.hours,
        "valid_days": application.valid_days,
        "proposed_start": application.proposed_start.map(rfc3339),
        "scheduled_start": application.scheduled_start.map(rfc3339),
        "start_basis": application.start_basis,
        "fee": application.fee.map(|fee| serde_json::json!({
            "amount_minor": fee.minor(),
            "currency": fee.currency().code(),
        })),
        "decide_by": rfc3339(application.decide_by),
        "pay_by": application.pay_by.map(rfc3339),
        "decided_by": application.decided_by,
        "decided_at": application.decided_at.map(rfc3339),
        "decline_reason": application.decline_reason,
        "created_at": rfc3339(application.created_at),
    })
}

/// The hours of a paid trial as its applicant reads them (FR-020): how many were used, and until when
/// the rest can be. `null` for a trial of one block, and while there is no sale. Its seller reads the
/// same but for what can go back, which is told in words to the applicant.
async fn hours_held(
    conn: &mut PgConnection,
    application: &Application,
    now: OffsetDateTime,
) -> Result<serde_json::Value, Refusal> {
    if application.valid_days.is_none() {
        return Ok(serde_json::Value::Null);
    }
    let slot = listings::slot_of_trial(&mut *conn, &application.id)
        .await
        .map_err(service_unavailable)?;
    let Some(slot) = slot else {
        return Ok(serde_json::Value::Null);
    };
    let held = pool::held_by_buyer(&mut *conn, &slot, now)
        .await
        .map_err(service_unavailable)?;
    Ok(held.map_or(serde_json::Value::Null, |mut held| {
        held["slot_id"] = serde_json::json!(slot);
        held
    }))
}

/// GET `/v1/my/trial-applications` — every trial the signed-in person applied for, newest first, with
/// the hours of each one that is used over time.
///
/// # Errors
/// `401` without a session; `403` to a key; `503` without a database.
pub async fn mine(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, Refusal> {
    let account =
        crate::auth::console_account(&state, &headers, "read your trial applications").await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let sent = store::for_applicant(&mut conn, &account.id, MINE_MAX)
        .await
        .map_err(service_unavailable)?;
    let now = OffsetDateTime::now_utc();
    let mut applications = Vec::with_capacity(sent.len());
    for application in &sent {
        let mut row = application_json(application);
        row["pool"] = hours_held(&mut conn, application, now).await?;
        applications.push(row);
    }
    Ok(Json(serde_json::json!({ "applications": applications })))
}

/// Paging and the filter of a seller's list.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListQuery {
    /// Only applications in this state.
    #[serde(default)]
    pub status: Option<String>,
    /// The `next_before` of the previous page; absent starts at the newest.
    #[serde(default)]
    pub before: Option<String>,
    /// Page size, 1–100 (default 50).
    #[serde(default)]
    pub limit: Option<i64>,
}

/// One page of the applications sent to any of `sellers`, for a caller whose right to read them is
/// already decided.
///
/// # Errors
/// `422` for a state that does not exist; `503` on storage failure.
pub(crate) async fn page(
    conn: &mut PgConnection,
    sellers: &[String],
    query: &ListQuery,
) -> Result<serde_json::Value, Refusal> {
    let status = match query.status.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(token) => Some(Status::parse(token).ok_or_else(|| {
            let known = Status::ALL.map(Status::token).join(", ");
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                format!("status must be one of {known}, not `{token}`"),
            )
        })?),
    };
    let limit = query.limit.unwrap_or(PAGE_DEFAULT).clamp(1, PAGE_MAX);
    let received = store::for_sellers(conn, sellers, status, query.before.as_deref(), limit)
        .await
        .map_err(service_unavailable)?;
    let full = i64::try_from(received.len()).is_ok_and(|read| read == limit);
    let next = received.last().filter(|_| full).map(|last| last.id.clone());
    let now = OffsetDateTime::now_utc();
    let mut applications = Vec::with_capacity(received.len());
    for application in &received {
        let mut held = hours_held(&mut *conn, application, now).await?;
        if let Some(hours) = held.as_object_mut() {
            hours.remove("money_back");
        }
        let mut row = application_json(application);
        row["pool"] = held;
        applications.push(row);
    }
    Ok(serde_json::json!({
        "applications": applications,
        "next_before": next,
        "limit": limit,
    }))
}

/// The signed-in seller behind `seller`, or why this caller is not them.
async fn own_seller(
    state: &AppState,
    headers: &HeaderMap,
    seller: &str,
    action: &str,
) -> Result<ever_now_auth::Account, Refusal> {
    let account = crate::auth::console_account(state, headers, action).await?;
    if account.handle.as_deref() == Some(seller) {
        return Ok(account);
    }
    Err((
        StatusCode::FORBIDDEN,
        format!("only `{seller}` may {action}"),
    ))
}

/// GET `/v1/sellers/{seller}/trial-applications` — the applications sent to the signed-in seller,
/// newest first.
///
/// # Errors
/// `401` without a session; `403` to a key and to anybody but the seller; `422` for an unknown
/// state.
pub async fn received(
    State(state): State<AppState>,
    Path(seller): Path<String>,
    headers: HeaderMap,
    Query(query): Query<ListQuery>,
) -> Result<Json<serde_json::Value>, Refusal> {
    own_seller(&state, &headers, &seller, "read these trial applications").await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    Ok(Json(page(&mut conn, &[seller], &query).await?))
}

// ── deciding ─────────────────────────────────────────────────────────────────

/// The body of a decision, on both of its routes.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionBody {
    /// `approve` or `decline`.
    pub decision: String,
    /// Another free start than the one the applicant was shown, for a seller who sells in operator
    /// windows. Only with `approve`.
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub scheduled_start: Option<OffsetDateTime>,
    /// Why, up to 500 characters. The applicant reads it. Only with `decline`.
    #[serde(default)]
    pub reason: Option<String>,
    /// Approve an applicant whose address is at a free mail provider, so it names no company.
    #[serde(default)]
    pub override_free_mail: bool,
}

/// What a decision left behind.
pub(crate) struct Decided {
    /// The application as it stands.
    pub(crate) application: Application,
    /// Whether this request decided it. The same decision sent twice decides once.
    pub(crate) changed: bool,
}

/// One application sent to any of `sellers`, locked for the rest of the transaction.
///
/// # Errors
/// `404 application_not_found` for one that is not theirs; `503` on storage failure.
async fn received_by(
    tx: &mut PgConnection,
    id: &str,
    sellers: &[String],
) -> Result<Application, Refusal> {
    ever_now_plugin_trials::lock(tx, id)
        .await
        .map_err(service_unavailable)?
        .filter(|application| sellers.contains(&application.seller_handle))
        .ok_or_else(|| {
            refuse(
                StatusCode::NOT_FOUND,
                "application_not_found",
                "no such trial application was sent to you",
            )
        })
}

/// Decides one application sent to any of `sellers`, in the caller's transaction (FR-008, FR-009).
///
/// # Errors
/// `404 application_not_found` for one that is not theirs; `409` when it is already decided, its
/// company has a trial, its address is a free one, or no start is free; `422` for a body the
/// decision does not take.
pub(crate) async fn decide(
    tx: &mut PgConnection,
    state: &AppState,
    id: &str,
    sellers: &[String],
    body: &DecisionBody,
    by: DecidedBy,
    now: OffsetDateTime,
) -> Result<Decided, Refusal> {
    let unprocessable = |sentence: &str| {
        Err(refuse(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_decision",
            sentence,
        ))
    };
    let approving = match body.decision.trim() {
        "approve" => true,
        "decline" => false,
        _ => return unprocessable("decision must be `approve` or `decline`"),
    };
    if approving && body.reason.is_some() {
        return unprocessable("a reason goes with `decline`");
    }
    if !approving && (body.scheduled_start.is_some() || body.override_free_mail) {
        return unprocessable("`scheduled_start` and `override_free_mail` go with `approve`");
    }
    let application = received_by(&mut *tx, id, sellers).await?;
    if is_repeat(&application, body, approving) {
        return Ok(Decided {
            application,
            changed: false,
        });
    }
    let recorded = if approving {
        approve(tx, state, &application, body, by, now).await?
    } else {
        ever_now_plugin_trials::decline(&mut *tx, &application, body.reason.as_deref(), by, now)
            .await
            .map_err(storage_or_input)?
            .map_err(|refusal| refused(&refusal))?
    };
    publish(tx, state, recorded.effects).await?;
    Ok(Decided {
        application: recorded.application,
        changed: true,
    })
}

/// A plugin error on a decision: the caller's input, or the store.
fn storage_or_input(error: EverNowError) -> Refusal {
    match error {
        EverNowError::Invalid(sentence) => refuse(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_decision",
            &sentence,
        ),
        other => service_unavailable(other),
    }
}

/// Whether the decision is the one the application already carries: a console that lost the answer
/// asks again, and is told what stands. Another start is another decision.
fn is_repeat(application: &Application, body: &DecisionBody, approving: bool) -> bool {
    if approving {
        let same_start =
            body.scheduled_start.is_none() || body.scheduled_start == application.scheduled_start;
        application.status == Status::Approved && same_start
    } else {
        application.status == Status::Declined
    }
}

/// The approval: the plugin's rules, then a start, then the write.
async fn approve(
    tx: &mut PgConnection,
    state: &AppState,
    application: &Application,
    body: &DecisionBody,
    by: DecidedBy,
    now: OffsetDateTime,
) -> Result<ever_now_plugin_trials::Recorded, Refusal> {
    let handle = application.seller_handle.as_str();
    crate::seller_workspace::refuse_closed_seller(&mut *tx, handle).await?;
    let seller = seller_of(&mut *tx, handle).await?;
    let refusal = ever_now_plugin_trials::refuse_approval(
        &mut *tx,
        application,
        &seller,
        body.override_free_mail,
    )
    .await
    .map_err(service_unavailable)?;
    if let Some(refusal) = refusal {
        return Err(refused(&refusal));
    }
    let listing = listings::read_listing(&mut *tx, handle)
        .await
        .map_err(service_unavailable)?
        .ok_or_else(no_start)?;
    let over_time = sold_over_time(&listing);
    if over_time && seller.workspace_id.is_none() {
        return Err(refuse(
            StatusCode::CONFLICT,
            "hours_not_reported",
            "you sell hours that are used over time, and no workspace reports them any more. Sell \
             blocks of time, or join a workspace, then approve again",
        ));
    }
    let start = start_for(&mut *tx, application, &listing, body.scheduled_start, now).await?;
    ever_now_plugin_trials::approve(
        &mut *tx,
        application,
        &seller,
        Grant { start, over_time },
        by,
        &state.trial_policy,
        now,
    )
    .await
    .map_err(|error| match error {
        EverNowError::Conflict(sentence) => {
            refuse(StatusCode::CONFLICT, "already_decided", &sentence)
        }
        other => service_unavailable(other),
    })
}

/// The refusal of an approval with no start to give.
fn no_start() -> Refusal {
    refuse(
        StatusCode::CONFLICT,
        "no_start",
        "you have no free start in the next 14 days. Open a window in your availability, then \
         approve again",
    )
}

/// The start an approval gives. On operator windows it is held for the application: the one the
/// seller picked, else the one the applicant was shown while it is still free, else the next free
/// one. On a queue there is nothing to hold or to pick: it is where the queue ends now, and it is
/// worked out again when the fee is paid.
async fn start_for(
    tx: &mut PgConnection,
    application: &Application,
    listing: &ListingRow,
    picked: Option<OffsetDateTime>,
    now: OffsetDateTime,
) -> Result<Start, Refusal> {
    let handle = application.seller_handle.as_str();
    if listing.start_rule == StartRule::Queue {
        if picked.is_some() {
            return Err(refuse(
                StatusCode::UNPROCESSABLE_ENTITY,
                "start_not_selectable",
                "your sales start one after another, so there is no start to pick. Leave \
                 `scheduled_start` out",
            ));
        }
        let at = next_start(&mut *tx, handle, now)
            .await?
            .ok_or_else(no_start)?;
        return Ok(Start::Queue { at });
    }
    let holder = Holder::Trial(&application.id);
    if let Some(wanted) = picked {
        let held = if wanted < now {
            None
        } else {
            operator::hold_at(&mut *tx, handle, wanted, holder, now)
                .await
                .map_err(service_unavailable)?
        };
        return held.map(slot).ok_or_else(|| {
            refuse(
                StatusCode::CONFLICT,
                "start_not_free",
                "that start is not free. Pick one inside a window with room, or leave \
                 `scheduled_start` out for the next free one",
            )
        });
    }
    let earliest = now + listing.lead_offset;
    if let Some(shown) = application
        .proposed_start
        .filter(|shown| *shown >= earliest)
        && let Some(held) = operator::hold_at(&mut *tx, handle, shown, holder, now)
            .await
            .map_err(service_unavailable)?
    {
        return Ok(slot(held));
    }
    operator::hold_next(&mut *tx, handle, earliest, holder, now)
        .await
        .map_err(service_unavailable)?
        .map(slot)
        .ok_or_else(no_start)
}

/// A held window as the plugin writes it down.
const fn slot(held: operator::HeldStart) -> Start {
    Start::OperatorSlot {
        at: held.start_at,
        window_end: held.window_end,
    }
}

/// Calls a paid trial off for one of `sellers`, in the caller's transaction (FR-016): the applicant is
/// refunded all of the fee, the seller's credit for it is undone exactly, and the time is free again.
///
/// # Errors
/// `404 application_not_found` for one that is not theirs; `409 not_cancellable` for a trial that was
/// not paid, has started, or whose payment is not settled at the rail yet.
pub(crate) async fn cancel(
    tx: &mut PgConnection,
    state: &AppState,
    id: &str,
    sellers: &[String],
) -> Result<Decided, Refusal> {
    let refuse_cancel = |sentence: &str| refuse(StatusCode::CONFLICT, "not_cancellable", sentence);
    let application = received_by(&mut *tx, id, sellers).await?;
    if application.status == Status::Cancelled {
        return Ok(Decided {
            application,
            changed: false,
        });
    }
    if application.status != Status::Paid {
        return Err(refuse_cancel(&format!(
            "only a trial that is paid and has not started can be cancelled; this one is {}",
            application.status.token()
        )));
    }
    let placed = ever_now_plugin_auction::trial::cancel_trial(&mut *tx, id)
        .await
        .map_err(|error| match error {
            EverNowError::Invalid(sentence) => refuse_cancel(&sentence),
            other => service_unavailable(other),
        })?
        .ok_or_else(|| refuse_cancel("this trial's booking no longer stands"))?;
    ever_now_plugin_host::apply(
        &mut *tx,
        ever_now_plugin_auction::MANIFEST.id,
        ever_now_plugin_auction::MANIFEST.capabilities,
        &state.money_scope,
        &placed.effects,
    )
    .await
    .map_err(service_unavailable)?;
    let application = ever_now_plugin_trials::cancelled(&mut *tx, id)
        .await
        .map_err(service_unavailable)?;
    Ok(Decided {
        application,
        changed: true,
    })
}

/// POST `/v1/sellers/{seller}/trial-applications/{id}/cancel` — the signed-in seller calls a paid
/// trial off before it starts.
///
/// # Errors
/// `401` without a session; `403` to a key and to anybody but the seller; then as [`cancel`].
pub async fn cancel_own(
    State(state): State<AppState>,
    Path((seller, id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, Refusal> {
    own_seller(&state, &headers, &seller, "cancel these trials").await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let cancelled = cancel(&mut tx, &state, &id, &[seller]).await?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok(Json(application_json(&cancelled.application)))
}

/// POST `/v1/sellers/{seller}/trial-applications/{id}/decision` — the signed-in seller approves or
/// declines. An approval holds the start, freezes the fee and gives the applicant a deadline to pay
/// it; nothing is charged.
///
/// # Errors
/// `401` without a session; `403` to a key, to anybody but the seller, and to a suspended one; then
/// as [`decide`].
pub async fn decide_own(
    State(state): State<AppState>,
    Path((seller, id)): Path<(String, String)>,
    headers: HeaderMap,
    body: DeferredJson<DecisionBody>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let action = "decide these trial applications";
    let account = own_seller(&state, &headers, &seller, action).await?;
    if let Some(refusal) = crate::auth::refuse_suspended(&account, action) {
        return Err(refusal);
    }
    let body = body_after_authority(body)?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let decided = decide(
        &mut tx,
        &state,
        &id,
        &[seller],
        &body,
        DecidedBy::Console,
        now,
    )
    .await?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok(Json(application_json(&decided.application)))
}

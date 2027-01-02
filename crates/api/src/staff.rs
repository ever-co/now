// SPDX-License-Identifier: Apache-2.0
//! The staff surface: one gate, one audit, one second factor (D26, D82, D97, D99).
//!
//! # The shape, and why it is a separate router
//!
//! D26 §2: *"a public route that 'just happens' to return more for staff is the pattern that
//! leaks."* So nothing under `/v1/staff` is reachable with an ordinary session, and nothing outside
//! it consults a scope. The router is nested only when [`crate::AppState::totp_key`] is present —
//! a deployment that cannot verify a second factor must not serve a surface that depends on one,
//! and the refusal is a `404` on every staff path rather than a warning nobody reads. That is the
//! same reachability-tied posture the dev-mail door already takes.
//!
//! # There is no staff bit
//!
//! Spec 019 US7 AC2 and FR-032 are verbatim: *"There is no `is_staff`, `staff` role, role tier or
//! `Principal::Staff` shortcut."* Authority here derives **only** from live rows in
//! `account_scope`. `session.audience` is not authority — it records which origin minted the
//! session, which is what makes D26 §4's separate-origin boundary structural rather than
//! conventional: a session created on `now.ever.co` can never be used here, whatever grants its
//! account later receives.
//!
//! # The two predicates, and the deadlock that forces both to exist
//!
//! [`require_scope`] is the gate for every action. [`require_scope_grant`] is a deliberately
//! weaker one that admits only the enrolment lane and the desk's own status page. Without the
//! pair, the bootstrap deadlocks: a grant is inert until a factor is enrolled (D97 §1), and the
//! enrolment route would be unreachable behind a gate that requires enrolment. The difference
//! between them is the single most bypassable thing in this module, which is why both are named,
//! both are documented, and both are tested with controls.

use axum::{
    Json, Router,
    extract::{State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use ever_now_auth::{
    Account, Scope, SessionContext,
    scopes::{all_grants, grant_scope, live_scopes, lock_live_scope, revoke_scope},
    staff::{
        AUDIENCE_ADMIN, STAFF_SESSION_TTL, begin_enrolment, confirm_enrolment, factor_state,
        mark_session_verified, recover_factor, session_context, verify_code,
    },
};
use ever_now_core::EverNowError;
use serde::Deserialize;
use sqlx::{Acquire as _, PgConnection};
use time::OffsetDateTime;
use ulid::Ulid;

use crate::{AppState, auth::presented_token};

/// What the audit records as the "scope relied on" for the grant-present predicate.
///
/// [`require_scope_grant`] does not rely on any *particular* capability — it admits a session whose
/// account holds at least one. The column is `NOT NULL` and a lie there would be worse than a
/// placeholder, so the placeholder is explicit and documented.
const ANY_SCOPE: &str = "*";

/// The issuer an authenticator app shows beside the code.
const TOTP_ISSUER: &str = "Ever Now admin";

/// The result of passing [`require_scope`]: permission to act, plus an unspent obligation to
/// record having acted.
///
/// # Why this is a type and not a convention
///
/// Spec 019 US7 AC4 rules the hard part: *"Revocation races with a decision; the transaction either
/// observes the current grant and writes the action/audit together or writes neither."* Two obvious
/// designs both fail it. If the gate writes the audit row up front, a `409` from business logic
/// downstream is recorded as an action that happened. If the handler is merely *expected* to write
/// one afterwards, a committed action can lose its record the first time somebody adds an early
/// return.
///
/// So the gate hands back a value that is `#[must_use]`, not `Clone`, and whose only consumer is
/// [`AuthorisedAction::audit`] — which re-locks the grant and writes the row **inside the action's
/// own transaction**. The action and its record commit together or roll back together, because
/// they are the same transaction. Deliberately abandoning one (a business refusal that must not be
/// logged as an action) is [`AuthorisedAction::abandon`], which says so out loud; anything else
/// leaves an error in the log naming the action that went unrecorded.
#[must_use = "an authorised staff action MUST record itself: call `.audit(&mut tx, …)`, or \
              `.abandon(reason)` if the action did not happen"]
pub struct AuthorisedAction {
    account: Account,
    scope: Scope,
    action: &'static str,
    session_created_at: OffsetDateTime,
    session_expires_at: OffsetDateTime,
    spent: bool,
}

impl AuthorisedAction {
    /// The staff member acting.
    #[must_use]
    pub fn account(&self) -> &Account {
        &self.account
    }

    /// The capability this action is relying on — the value that lands in `staff_audit.scope`.
    #[must_use]
    pub const fn scope(&self) -> Scope {
        self.scope
    }

    /// The action name, as audited.
    #[must_use]
    pub const fn action(&self) -> &'static str {
        self.action
    }

    /// When the session was minted, and when it expires — what the desk shows a holder about how
    /// much of their twelve hours is left.
    #[must_use]
    pub const fn session_window(&self) -> (OffsetDateTime, OffsetDateTime) {
        (self.session_created_at, self.session_expires_at)
    }

    /// Records the action, in the caller's transaction, having re-checked the grant there.
    ///
    /// The re-check is [`lock_live_scope`], which takes a `FOR SHARE` lock: a concurrent
    /// revocation waits until this transaction ends, so it cannot land between the gate's check
    /// and this write. If the grant was *already* revoked, this refuses and the caller's
    /// transaction must roll back — "writes neither", as ruled.
    ///
    /// # Errors
    /// `403` when the grant is no longer live; `503` when the row cannot be written — and a failed
    /// audit write **fails the action**, because an action whose record could not be written is
    /// exactly the thing this table exists to make impossible.
    pub async fn audit(
        mut self,
        tx: &mut PgConnection,
        target: (&str, &str),
        detail: serde_json::Value,
    ) -> Result<(), (StatusCode, String)> {
        lock_live_scope(&mut *tx, &self.account.id, self.scope)
            .await
            .map_err(|error| (StatusCode::FORBIDDEN, error.to_string()))?;
        insert_audit(
            &mut *tx,
            &self.account.id,
            self.scope.as_str(),
            self.action,
            target,
            "allowed",
            detail,
        )
        .await
        .map_err(|error| {
            (
                StatusCode::SERVICE_UNAVAILABLE,
                format!("the action was refused because it could not be audited: {error}"),
            )
        })?;
        self.spent = true;
        Ok(())
    }

    /// Gives up the obligation deliberately: the action did **not** happen, so no `allowed` row is
    /// owed. Business refusals take this path; forgetting takes the other one and says so.
    pub fn abandon(mut self, reason: &str) {
        self.spent = true;
        tracing::debug!(
            target: "ever_now.staff.audit",
            actor = %self.account.id,
            scope = %self.scope,
            action = %self.action,
            reason,
            "an authorised staff action did not happen; no audit row is owed"
        );
    }
}

impl Drop for AuthorisedAction {
    fn drop(&mut self) {
        if !self.spent {
            // Not a panic: unwinding out of `Drop` during another unwind aborts the process, and
            // an audit gap must never be able to take the server down. An error log naming the
            // actor, scope and action is what a reviewer needs to find the route that forgot.
            tracing::error!(
                target: "ever_now.staff.audit",
                actor = %self.account.id,
                scope = %self.scope,
                action = %self.action,
                "an authorised staff action ended without writing its audit row"
            );
        }
    }
}

/// A live staff session that holds **at least one** grant — enrolled or not.
///
/// The only things it admits are 2FA enrolment and the desk's own status page. It exists because
/// [`require_scope`] cannot serve them: a first grant is inert until enrolment, and enrolment
/// behind a gate that requires enrolment is unreachable. It is deliberately the weaker predicate,
/// and every route that uses it is listed in [`router`].
pub struct GrantHolder {
    /// Who they are.
    pub account: Account,
    /// Every live grant they hold. Never empty — an empty set is not staff.
    pub scopes: Vec<Scope>,
    /// The session, for the factor rules that depend on it.
    pub session: SessionContext,
    /// The raw session token, so a verification can stamp *this* session.
    pub token: String,
}

fn service_unavailable<E: core::fmt::Display>(error: E) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

/// Maps a domain error onto the status a staff caller should see.
///
/// `Conflict` is `409` because re-enrolling over a live factor is a state problem the caller can
/// resolve; `TooMany` is `429` because the caller may act on it by waiting; a bad code is `401`
/// rather than `422`, because presenting a correct one is exactly what would make it work.
fn factor_status(error: &EverNowError) -> StatusCode {
    match error {
        EverNowError::Conflict(_) => StatusCode::CONFLICT,
        EverNowError::TooMany(_) => StatusCode::TOO_MANY_REQUESTS,
        EverNowError::NotFound(_) => StatusCode::NOT_FOUND,
        EverNowError::Invalid(_) | EverNowError::Forbidden(_) => StatusCode::UNAUTHORIZED,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    }
}

/// Hands back a factor refusal **after committing the count that produced it**.
///
/// `verify_code` and its siblings count a wrong code by writing `failed_attempts` into the
/// caller's transaction (`ever_now_auth::staff`'s `record_failure`). Returning through `?` drops
/// that transaction un-committed, Postgres rolls the increment back, and D97 §1.3's five-guess
/// budget silently becomes unbounded: the store-level test passes because it commits, while every
/// real HTTP caller discarded the counter.
///
/// So the error path COMMITS, and only then refuses. A commit failure is logged and does **not**
/// change the answer, for the same reason [`record_denial`] does not: the code was still wrong,
/// and swapping a `401` for a `503` because a counter write failed would tell an attacker about
/// our storage rather than about their code.
async fn refuse_and_keep_the_count(
    tx: sqlx::Transaction<'_, sqlx::Postgres>,
    error: &EverNowError,
    status: StatusCode,
) -> (StatusCode, String) {
    if let Err(commit) = tx.commit().await {
        tracing::error!(
            target: "ever_now.staff.2fa",
            %commit,
            "a wrong second-factor code went uncounted — the lockout budget did not move"
        );
    }
    (status, error.to_string())
}

/// The one write path for a `staff_audit` row. Private on purpose: the only way a route can
/// produce an `allowed` row is by spending an [`AuthorisedAction`] the gate minted.
async fn insert_audit(
    conn: &mut PgConnection,
    actor_id: &str,
    scope: &str,
    action: &str,
    target: (&str, &str),
    outcome: &str,
    detail: serde_json::Value,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO staff_audit (id, actor_id, scope, action, target_kind, target_id, outcome,
                                  detail)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(Ulid::new().to_string())
    .bind(actor_id)
    .bind(scope)
    .bind(action)
    .bind(target.0)
    .bind(target.1)
    .bind(outcome)
    .bind(detail)
    .execute(&mut *conn)
    .await
    .map(|_| ())
}

/// Records a refusal, on its own connection, committed immediately.
///
/// It has to be its own connection: the request is about to return, so there is no transaction to
/// ride, and a denial recorded inside a transaction that then rolls back would be a denial nobody
/// can see. A failure to write it is logged and does **not** turn into a different answer for the
/// caller — the refusal stands either way, and swapping a `403` for a `503` because a log write
/// failed would tell an attacker something about our storage rather than about their permissions.
async fn record_denial(
    state: &AppState,
    actor_id: &str,
    scope: &str,
    action: &'static str,
    target: (&str, &str),
    reason: &str,
) {
    let Some(pool) = state.pool.as_ref() else {
        return;
    };
    let Ok(mut conn) = pool.acquire().await else {
        tracing::error!(target: "ever_now.staff.audit", actor = %actor_id, action, "no connection for the denial record");
        return;
    };
    if let Err(error) = insert_audit(
        &mut conn,
        actor_id,
        scope,
        action,
        target,
        "denied",
        serde_json::json!({ "reason": reason }),
    )
    .await
    {
        tracing::error!(target: "ever_now.staff.audit", %error, actor = %actor_id, action, "a denial went unrecorded");
    }
}

/// One failing gate condition: why, what the caller is told, and with which status.
///
/// A struct rather than five inline `return`s so the order of the checks is readable in one place
/// (see [`scope_refusal`]) and so the audited `reason` and the answered `message` are written side
/// by side — they are different audiences, and letting them drift is how a log ends up saying
/// something the user was never told.
struct Refusal {
    /// The audited reason. Terse, stable, and safe to index on.
    reason: &'static str,
    /// The HTTP status.
    status: StatusCode,
    /// What the caller reads.
    message: &'static str,
}

/// Checks 2–5 of [`require_scope`], in order. `None` means admitted.
///
/// The order is the design, not an accident: audience before scope so a public-origin session
/// never even reveals whether the account holds a capability; enrolment before presentation so an
/// un-enrolled holder is told to enrol rather than to type a code they cannot produce.
async fn scope_refusal(
    conn: &mut PgConnection,
    session: &SessionContext,
    scope: Scope,
    now: OffsetDateTime,
) -> Result<Option<Refusal>, (StatusCode, String)> {
    if !session.is_admin_audience() {
        return Ok(Some(Refusal {
            reason: "session audience is not admin",
            status: StatusCode::FORBIDDEN,
            message: "this session was not created on the admin origin",
        }));
    }
    if !ever_now_auth::scopes::holds_scope(&mut *conn, &session.account.id, scope)
        .await
        .map_err(service_unavailable)?
    {
        return Ok(Some(Refusal {
            reason: "scope not held",
            status: StatusCode::FORBIDDEN,
            message: "you do not hold that capability",
        }));
    }
    let factor = factor_state(&mut *conn, &session.account.id)
        .await
        .map_err(service_unavailable)?;
    if !factor.is_some_and(|factor| factor.is_enrolled()) {
        return Ok(Some(Refusal {
            reason: "second factor not enrolled",
            status: StatusCode::FORBIDDEN,
            message: "this capability is inert until you enrol a second factor",
        }));
    }
    if session.totp_verified_at.is_none() {
        return Ok(Some(Refusal {
            reason: "factor not presented on this session",
            status: StatusCode::UNAUTHORIZED,
            message: "present your second factor for this session",
        }));
    }
    if !session.within_staff_ttl(now) {
        return Ok(Some(Refusal {
            reason: "session older than the staff TTL",
            status: StatusCode::UNAUTHORIZED,
            message: "this staff session has reached its twelve-hour limit: sign in again",
        }));
    }
    Ok(None)
}

/// The staff gate. **Every** staff action goes through it, names the scope it relies on, and gets
/// back either an [`AuthorisedAction`] or a refusal that has already been audited.
///
/// Five checks, in this order, every one of them load-bearing:
///
/// 1. **A live session** — else `401`, and **no audit row**: there is no actor to attribute it to,
///    and inventing one would be a lie in the log. (An unauthenticated probe is telemetry, not an
///    actor-attributed record.)
/// 2. **Minted on the admin origin** — else `403`. This is D26 §4 made structural.
/// 3. **The scope is held and live** — else `403`.
/// 4. **The factor is enrolled** — else `403`. **This is D97 §1's enrol-before-effect: a granted
///    scope is inert until the factor exists**, which is what stops the first grant creating an
///    unprotected privileged account.
/// 5. **This session presented the factor, and is younger than [`STAFF_SESSION_TTL`]** — else
///    `401`, step up.
///
/// Step 5's age re-check is deliberately separate from the session's own `expires_at`: a scope
/// granted *after* a long-lived session was minted must not inherit that session's life. The TTL is
/// enforced at mint and again here, at use, and only the second one covers that case.
///
/// Checks 2–5 write a `denied` row before returning.
///
/// # Errors
/// `401`/`403` per the list above; `503` without a database.
pub async fn require_scope(
    state: &AppState,
    headers: &HeaderMap,
    scope: Scope,
    action: &'static str,
    target: (&str, &str),
) -> Result<AuthorisedAction, (StatusCode, String)> {
    let now = OffsetDateTime::now_utc();
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let Some(token) = presented_token(headers) else {
        return Err((
            StatusCode::UNAUTHORIZED,
            "sign in at the admin origin".to_owned(),
        ));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let Some(session) = session_context(&mut conn, &token, now)
        .await
        .map_err(service_unavailable)?
    else {
        return Err((
            StatusCode::UNAUTHORIZED,
            "sign in at the admin origin".to_owned(),
        ));
    };
    let actor = session.account.id.clone();

    if let Some(refusal) = scope_refusal(&mut conn, &session, scope, now).await? {
        record_denial(
            state,
            &actor,
            scope.as_str(),
            action,
            target,
            refusal.reason,
        )
        .await;
        return Err((refusal.status, refusal.message.to_owned()));
    }

    Ok(AuthorisedAction {
        account: session.account,
        scope,
        action,
        session_created_at: session.created_at,
        session_expires_at: session.expires_at,
        spent: false,
    })
}

/// The weaker predicate: a live admin-origin session whose account holds **any** grant.
///
/// Enrolment and the desk's status page, and nothing else. It deliberately skips checks 4 and 5 of
/// [`require_scope`] — that is the whole reason it exists — and it still enforces the session's
/// age, because a stale session must not be able to enrol a new factor.
///
/// # Errors
/// `401` without a live, in-date session; `403` when the account holds no grant; `503` without a
/// database.
pub async fn require_scope_grant(
    state: &AppState,
    headers: &HeaderMap,
    action: &'static str,
) -> Result<GrantHolder, (StatusCode, String)> {
    let now = OffsetDateTime::now_utc();
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let Some(token) = presented_token(headers) else {
        return Err((
            StatusCode::UNAUTHORIZED,
            "sign in at the admin origin".to_owned(),
        ));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let Some(session) = session_context(&mut conn, &token, now)
        .await
        .map_err(service_unavailable)?
    else {
        return Err((
            StatusCode::UNAUTHORIZED,
            "sign in at the admin origin".to_owned(),
        ));
    };
    let actor = session.account.id.clone();

    if !session.is_admin_audience() {
        record_denial(
            state,
            &actor,
            ANY_SCOPE,
            action,
            ("account", &actor),
            "session audience is not admin",
        )
        .await;
        return Err((
            StatusCode::FORBIDDEN,
            "this session was not created on the admin origin".to_owned(),
        ));
    }
    if !session.within_staff_ttl(now) {
        record_denial(
            state,
            &actor,
            ANY_SCOPE,
            action,
            ("account", &actor),
            "session older than the staff TTL",
        )
        .await;
        return Err((
            StatusCode::UNAUTHORIZED,
            "this staff session has reached its twelve-hour limit: sign in again".to_owned(),
        ));
    }
    let scopes = live_scopes(&mut conn, &actor)
        .await
        .map_err(service_unavailable)?;
    if scopes.is_empty() {
        record_denial(
            state,
            &actor,
            ANY_SCOPE,
            action,
            ("account", &actor),
            "holds no live grant",
        )
        .await;
        return Err((
            StatusCode::FORBIDDEN,
            "this account holds no capability".to_owned(),
        ));
    }

    Ok(GrantHolder {
        account: session.account.clone(),
        scopes,
        session,
        token,
    })
}

// ── Routes ─────────────────────────────────────────────────────────────────────────────────────

/// The staff router, nested at `/v1/staff` by [`crate::router`] **only** when a TOTP key is
/// configured.
///
/// The grant-present lane (`require_scope_grant`) is exactly: `/2fa/*` and `/me`. Everything else
/// is `require_scope`. That list is short on purpose — it is the part of this module a reviewer
/// should read first.
///
/// One scope in the vocabulary has NO route here and that is deliberate: `refund.issue` is
/// grantable and auditable, and every refund path belongs to the money lane. A route that
/// existed but refused, or existed and moved nothing, would be worse than its absence.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/auth/login", post(login))
        .route("/auth/verify", post(verify))
        .route("/2fa/enrol", post(enrol))
        .route("/2fa/enrol/confirm", post(enrol_confirm))
        .route("/2fa/verify", post(verify_factor))
        .route("/2fa/recover", post(recover))
        .route("/me", get(me))
        .route("/scopes", get(list_scopes).post(change_scope))
        .route(
            "/moderation",
            get(crate::staff_moderation::queue).post(crate::staff_moderation::decide),
        )
        .route("/moderation/{id}", get(crate::staff_moderation::detail))
        .route("/appeals", get(crate::staff_ops::appeals))
        .route(
            "/appeals/{id}",
            get(crate::staff_ops::appeal_detail).post(crate::staff_ops::rule_appeal),
        )
        .route("/ledger/entries", get(crate::staff_ops::ledger_entries))
        .route("/accounts/{id}", get(crate::staff_ops::account_detail))
        .route(
            "/accounts/{id}/suspend",
            post(crate::staff_ops::set_suspended),
        )
        .route(
            "/workspaces/{id}/suspend",
            post(crate::staff_ops::set_workspace_suspended),
        )
        .route(
            "/accounts/{id}/payout-tier",
            post(crate::staff_ops::set_payout_tier),
        )
        .route(
            "/accounts/{id}/seller-kind",
            post(crate::staff_ops::set_seller_kind),
        )
        .route(
            "/accounts/{id}/seller-of-record",
            post(crate::staff_ops::register_seller_of_record),
        )
}

/// A staff login request.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginBody {
    /// The address to mail the link to.
    pub email: String,
}

/// POST `/v1/staff/auth/login` — a magic link that lands on the **admin** origin.
///
/// Answers identically for every plausible address, known or not, and says nothing about whether
/// the address holds any grant. A staff login endpoint that distinguished them would be a "who is
/// staff" oracle for anyone who can reach the origin.
///
/// # Errors
/// `503` without a database; `429` when the address's link rate limit is reached; `422` for an
/// implausible address.
pub async fn login(
    State(state): State<AppState>,
    Json(body): Json<LoginBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let login_url = format!("{}/login/verify", state.admin_url);
    let issued =
        ever_now_auth::issue_login(&mut tx, &body.email, &login_url, OffsetDateTime::now_utc())
            .await
            .map_err(|error| match error {
                EverNowError::TooMany(message) => (StatusCode::TOO_MANY_REQUESTS, message),
                other => (StatusCode::UNPROCESSABLE_ENTITY, other.to_string()),
            })?;
    tx.commit().await.map_err(service_unavailable)?;
    if state.dev_mail {
        return Ok(Json(
            serde_json::json!({ "ok": true, "dev_token": issued.raw }),
        ));
    }
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// A staff verification.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerifyBody {
    /// The raw magic-link token.
    pub token: String,
}

/// POST `/v1/staff/auth/verify` — mint an **admin-audience** session with the short TTL.
///
/// The session is not yet staff-grade: no scope works through it until the second factor has been
/// enrolled and presented. That is the point of the two-step design, not an omission.
///
/// # Errors
/// `503` without a database; `401` for a spent or expired link.
pub async fn verify(
    State(state): State<AppState>,
    Json(body): Json<VerifyBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let account = ever_now_auth::verify_login(&mut tx, &body.token, now)
        .await
        .map_err(|error| (StatusCode::UNAUTHORIZED, error.to_string()))?;
    let session = ever_now_auth::staff::create_admin_session(&mut tx, &account.id, now)
        .await
        .map_err(service_unavailable)?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok(Json(serde_json::json!({
        "session_token": session.raw,
        "audience": AUDIENCE_ADMIN,
        "expires_at": rfc3339(session.expires_at),
        "session_ttl_hours": STAFF_SESSION_TTL.whole_hours(),
        "account": { "id": account.id, "email": account.email },
    })))
}

/// POST `/v1/staff/2fa/enrol` — mint a seed and ten recovery codes, shown **once**.
///
/// Nothing is effective yet: `enrolled_at` stays NULL until [`enrol_confirm`]. Over a live factor the
/// new one waits beside it, and the live one stays in force until then.
///
/// # Errors
/// `409` when a factor is already enrolled and this session has not presented it; `403` without a
/// grant; `503` without a database or key.
pub async fn enrol(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let holder = require_scope_grant(&state, &headers, "staff.2fa.enrol").await?;
    let (pool, key) = pool_and_key(&state)?;
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let enrolment = begin_enrolment(
        &mut tx,
        key,
        &holder.account,
        TOTP_ISSUER,
        holder.session.totp_verified_at.is_some(),
        now,
    )
    .await
    .map_err(|error| (factor_status(&error), error.to_string()))?;
    tx.commit().await.map_err(service_unavailable)?;

    Ok(Json(serde_json::json!({
        "provisioning_uri": enrolment.provisioning_uri,
        "recovery_codes": enrolment.recovery_codes,
        "notice": "These ten codes are shown once and are never recoverable. Store them in your \
                   password manager AND on paper, not in the deployment's secret store and not \
                   in this system. \
                   Enrolment is not complete until you confirm a code below.",
    })))
}

/// A confirmation of enrolment.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfirmBody {
    /// A live code from the authenticator that just took the seed.
    pub code: String,
    /// D99 §1: enrolment must not complete until the codes have been shown *and acknowledged*.
    pub codes_acknowledged: bool,
}

/// POST `/v1/staff/2fa/enrol/confirm` — complete enrolment; every held grant becomes effective.
///
/// The session is stamped verified from the code it just checked, rather than from whatever
/// verification it happened to be carrying: writing the new seed cleared those on purpose, and
/// re-inheriting one would authorise a session against a seed it has never seen.
///
/// # Errors
/// `401` for a wrong or replayed code, `422` when the codes were not acknowledged, `429` under
/// lockout, `404` when no enrolment is pending.
pub async fn enrol_confirm(
    State(state): State<AppState>,
    headers: HeaderMap,
    // Deferred, so the CALLER is judged before the body is (`auth::malformed_body`). A staff
    // route that validated its body first told an unauthenticated prober which fields an admin
    // endpoint accepts and which it rejects as unknown, before ever refusing them.
    body: Result<Json<ConfirmBody>, JsonRejection>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let holder = require_scope_grant(&state, &headers, "staff.2fa.enrol.confirm").await?;
    let Json(body) = body.map_err(|rejection| crate::auth::malformed_body(&rejection))?;
    let (pool, key) = pool_and_key(&state)?;
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let outcome = confirm_enrolment(
        &mut tx,
        key,
        &holder.account.id,
        &body.code,
        body.codes_acknowledged,
        now,
    )
    .await;
    if let Err(error) = outcome {
        let status = if matches!(error, EverNowError::Invalid(_)) && !body.codes_acknowledged {
            StatusCode::UNPROCESSABLE_ENTITY
        } else {
            factor_status(&error)
        };
        return Err(refuse_and_keep_the_count(tx, &error, status).await);
    }
    mark_session_verified(&mut tx, &holder.token, now)
        .await
        .map_err(service_unavailable)?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok(Json(serde_json::json!({ "ok": true, "enrolled": true })))
}

/// A code presentation.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodeBody {
    /// The six-digit code, or a recovery code on the recovery route.
    pub code: String,
}

/// POST `/v1/staff/2fa/verify` — present the factor for this session.
///
/// # Errors
/// `401` for a wrong or replayed code; `429` under lockout; `404` when no factor is enrolled.
pub async fn verify_factor(
    State(state): State<AppState>,
    headers: HeaderMap,
    // Deferred, so the CALLER is judged before the body is (`auth::malformed_body`). A staff
    // route that validated its body first told an unauthenticated prober which fields an admin
    // endpoint accepts and which it rejects as unknown, before ever refusing them.
    body: Result<Json<CodeBody>, JsonRejection>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let holder = require_scope_grant(&state, &headers, "staff.2fa.verify").await?;
    let Json(body) = body.map_err(|rejection| crate::auth::malformed_body(&rejection))?;
    let (pool, key) = pool_and_key(&state)?;
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    if let Err(error) = verify_code(&mut tx, key, &holder.account.id, &body.code, now).await {
        let status = factor_status(&error);
        return Err(refuse_and_keep_the_count(tx, &error, status).await);
    }
    mark_session_verified(&mut tx, &holder.token, now)
        .await
        .map_err(service_unavailable)?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok(Json(serde_json::json!({ "ok": true, "verified": true })))
}

/// POST `/v1/staff/2fa/recover` — spend one recovery code.
///
/// The factor is presumed lost, so this does **not** restore it: `enrolled_at` is cleared and every
/// grant goes inert again until a fresh seed is enrolled. The old seed is retired, so a code of
/// the lost authenticator cannot confirm it back into service; every other session of the account
/// is signed out; and the account's address is mailed (`ever_now_auth::staff::recover_factor`).
///
/// # Errors
/// `401` for an unknown, used or superseded code; `409` when no factor is enrolled (nothing to
/// recover; the code is not spent); `429` under lockout.
pub async fn recover(
    State(state): State<AppState>,
    headers: HeaderMap,
    // Deferred, so the CALLER is judged before the body is (`auth::malformed_body`). A staff
    // route that validated its body first told an unauthenticated prober which fields an admin
    // endpoint accepts and which it rejects as unknown, before ever refusing them.
    body: Result<Json<CodeBody>, JsonRejection>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let holder = require_scope_grant(&state, &headers, "staff.2fa.recover").await?;
    let Json(body) = body.map_err(|rejection| crate::auth::malformed_body(&rejection))?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    // The same function the public site's route calls (`recover_factor`): the code is spent, the
    // seed retired, every other session of the account signed out and its address mailed.
    if let Err(error) =
        recover_factor(&mut tx, &holder.account, &body.code, &holder.token, now).await
    {
        let status = factor_status(&error);
        return Err(refuse_and_keep_the_count(tx, &error, status).await);
    }
    mark_session_verified(&mut tx, &holder.token, now)
        .await
        .map_err(service_unavailable)?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok(Json(serde_json::json!({
        "ok": true,
        "must_reenrol": true,
        "notice": "That code is spent and the old authenticator no longer works. Enrol a new \
                   factor now. Every capability you hold is inert until you do.",
    })))
}

/// GET `/v1/staff/me` — what this session can and cannot do, and why.
///
/// Behind [`require_scope_grant`], not [`require_scope`], deliberately: the state this page exists
/// to explain — *"you hold grants but the factor is not enrolled"* — is precisely the state
/// [`require_scope`] refuses. A desk that could not render its own blocking condition would send
/// its only user to the database to find out why nothing works.
///
/// # Errors
/// `401` without a live admin session; `403` without any grant.
pub async fn me(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let holder = require_scope_grant(&state, &headers, "staff.me").await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let factor = factor_state(&mut conn, &holder.account.id)
        .await
        .map_err(service_unavailable)?;
    let enrolled = factor
        .as_ref()
        .is_some_and(ever_now_auth::FactorState::is_enrolled);
    let now = OffsetDateTime::now_utc();
    Ok(Json(serde_json::json!({
        "account": { "id": holder.account.id, "email": holder.account.email },
        "scopes": holder.scopes.iter().map(|s| s.as_str()).collect::<Vec<_>>(),
        "factor": {
            "enrolled": enrolled,
            "presented_on_this_session": holder.session.totp_verified_at.is_some(),
            "recovery_codes_remaining": factor.as_ref().map_or(0, |f| f.recovery_codes_remaining),
            "locked": factor.as_ref().is_some_and(|f| f.is_locked(now)),
        },
        "session": {
            "created_at": rfc3339(holder.session.created_at),
            "expires_at": rfc3339(holder.session.expires_at),
            "audience": holder.session.audience,
        },
        // The one sentence that keeps an inert grant from reading as a broken system.
        "effective": enrolled && holder.session.totp_verified_at.is_some(),
    })))
}

/// GET `/v1/staff/scopes` — who holds what, and whether their factor is enrolled.
///
/// # Errors
/// `403` without `scope.grant`; `503` without a database.
pub async fn list_scopes(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let authorised = require_scope(
        &state,
        &headers,
        Scope::ScopeGrant,
        "scope.list",
        ("scope", "*"),
    )
    .await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let grants = all_grants(&mut tx).await.map_err(service_unavailable)?;
    authorised
        .audit(
            &mut tx,
            ("scope", "*"),
            serde_json::json!({ "grants": grants.len() }),
        )
        .await?;
    tx.commit().await.map_err(service_unavailable)?;

    let rendered: Vec<serde_json::Value> = grants
        .iter()
        .map(|grant| {
            serde_json::json!({
                "account_id": grant.account_id,
                "email": grant.email,
                "scope": grant.scope.as_str(),
                "granted_by": grant.granted_by,
                "granted_at": rfc3339(grant.granted_at),
                "revoked_at": grant.revoked_at.map(rfc3339),
                "revoked_by": grant.revoked_by,
                // An inert grant is not a working capability, and a desk that did not say so
                // would present one as if it were.
                "effective": grant.revoked_at.is_none() && grant.factor_enrolled,
                "factor_enrolled": grant.factor_enrolled,
            })
        })
        .collect();
    Ok(Json(serde_json::json!({
        "grants": rendered,
        "vocabulary": Scope::ALL.iter().map(|s| s.as_str()).collect::<Vec<_>>(),
    })))
}

/// A grant or revocation.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopeChangeBody {
    /// Whose authority changes.
    pub account_id: String,
    /// Which capability.
    pub scope: String,
    /// `true` to grant, `false` to revoke.
    pub granted: bool,
    /// Why — recorded in the audit's detail, never inferred.
    #[serde(default)]
    pub reason: Option<String>,
}

/// POST `/v1/staff/scopes` — grant or revoke one capability.
///
/// # Self-grant is refused, because spec 019 forbids it in as many words
///
/// Spec 019 US7 AC5: *"Grant administration cannot self-grant, imply itself from another scope, or
/// disappear from the audit."* Without this refusal, the holder of `scope.grant` is one request
/// away from all nine, and D26 §3's separation — *"the person doing moderation is not automatically
/// the person who can move money"* — collapses to a single hop. The hand bootstrap
/// (`crates/db/bootstrap/staff_scope_bootstrap.sql`) stays the only self-grant that exists, which
/// is exactly why it is a documented, audited, out-of-band act.
///
/// # Errors
/// `403` without `scope.grant`, or on a self-grant; `422` for an unknown scope or account.
pub async fn change_scope(
    State(state): State<AppState>,
    headers: HeaderMap,
    // Deferred so the CALLER is judged before the body is. As a bare `Json<ScopeChangeBody>` the
    // extractor ran in front of the gate, and an unauthenticated prober was handed `422` naming
    // this route's fields — the wire shape of the scope desk itself.
    body: crate::auth::DeferredJson<ScopeChangeBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    // PEEKED, not unwrapped. The audit record still wants to say what was attempted, and a body
    // that parsed is the best evidence of that — but a body that did NOT parse may not decide the
    // response, which is the whole defect. So a malformed body degrades the record to the scope's
    // own name and target, and the credential still answers first.
    let claimed = body.as_ref().ok();
    let action = claimed.map_or("scope.change", |claim| {
        if claim.granted {
            "scope.grant"
        } else {
            "scope.revoke"
        }
    });
    let authorised = require_scope(
        &state,
        &headers,
        Scope::ScopeGrant,
        action,
        (
            "account",
            claimed.map_or("-", |claim| claim.account_id.as_str()),
        ),
    )
    .await?;
    let body = crate::auth::body_after_authority(body)?;

    let Some(scope) = Scope::parse(body.scope.trim()) else {
        // The obligation is abandoned rather than spent: nothing happened, so no `allowed` row is
        // owed. The refusal is still recorded, because an attempt to name a scope that does not
        // exist is worth seeing.
        let actor = authorised.account().id.clone();
        authorised.abandon("unknown scope");
        record_denial(
            &state,
            &actor,
            Scope::ScopeGrant.as_str(),
            "scope.unknown",
            ("scope", body.scope.trim()),
            "not in the closed vocabulary",
        )
        .await;
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("`{}` is not a capability", body.scope.trim()),
        ));
    };

    if body.account_id == authorised.account().id {
        let actor = authorised.account().id.clone();
        authorised.abandon("self-grant refused");
        record_denial(
            &state,
            &actor,
            Scope::ScopeGrant.as_str(),
            "scope.self",
            ("account", &actor),
            "grant administration cannot self-grant (spec 019 US7 AC5)",
        )
        .await;
        return Err((
            StatusCode::FORBIDDEN,
            "grant administration cannot change its own holder's capabilities. Ask another \
             holder, or use the documented bootstrap"
                .to_owned(),
        ));
    }

    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;

    let actor_id = authorised.account().id.clone();
    let changed = if body.granted {
        grant_scope(&mut tx, &body.account_id, scope, &actor_id, now).await
    } else {
        revoke_scope(&mut tx, &body.account_id, scope, &actor_id, now).await
    }
    .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;

    authorised
        .audit(
            &mut tx,
            ("account", &body.account_id),
            serde_json::json!({
                "target_scope": scope.as_str(),
                "granted": body.granted,
                "changed": changed,
                "reason": body.reason,
            }),
        )
        .await?;
    tx.commit().await.map_err(service_unavailable)?;

    Ok(Json(serde_json::json!({
        "ok": true,
        "account_id": body.account_id,
        "scope": scope.as_str(),
        "granted": body.granted,
        "changed": changed,
        "notice": if body.granted {
            "This capability is inert until that account enrols a second factor."
        } else {
            "The grant row is kept and stamped revoked, so the history stays readable."
        },
    })))
}

/// The pool and the seed key, or a refusal. Both are required for any factor operation, and the
/// router is only mounted when the key exists, so this is a belt-and-braces read rather than the
/// primary gate.
fn pool_and_key(
    state: &AppState,
) -> Result<(&sqlx::PgPool, &ever_now_auth::SeedKey), (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let Some(key) = state.totp_key.as_deref() else {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "this deployment has no second-factor key configured".to_owned(),
        ));
    };
    Ok((pool, key))
}

fn rfc3339(at: OffsetDateTime) -> String {
    at.format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

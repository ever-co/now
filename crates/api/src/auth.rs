// SPDX-License-Identifier: Apache-2.0
//! Identity over HTTP: magic-link login, sessions, handle claims (D12).
//!
//! # Where the cookie lives, and why verification is a POST from the web server
//!
//! The session cookie must be set on the WEB origin — that is the only place a browser will
//! send it back to. So the magic link lands on the web's `/login/verify` page, whose server
//! function calls `POST /v1/auth/verify` here, receives the raw session token ONCE, and sets
//! the `HttpOnly` cookie on its own response. This API never speaks `Set-Cookie`: agents use the
//! same token as a bearer header, and one credential shape serves both callers. (`Set-Cookie`)
//!
//! # No user enumeration
//!
//! `POST /v1/auth/login` answers `{ok:true}` for every plausible address, known or not — the
//! difference is only whether a mail lands in the outbox. The dev convenience below does not
//! break this: it is compiled in but DISABLED unless the environment explicitly opts in.
//!
//! # The dev mail door (`EVER_NOW_DEV_MAIL=1`)
//!
//! A magic-link flow needs a mailbox, and local development has none. With the flag set —
//! run-stack and the e2e stack set it; nothing deployed ever may — `GET /v1/dev/mail?to=`
//! returns the outbox rows for one address so a test can walk the real flow end to end. The
//! flag is read ONCE at state construction: a deployment cannot drift into it at runtime.

use axum::{
    Json,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
};
use ever_now_auth::{
    claim_handle, create_session, issue_login, revoke_session, session_account, verify_login,
};
use serde::Deserialize;
use sqlx::{Acquire as _, Row as _};
use time::OffsetDateTime;

use crate::AppState;

fn service_unavailable<E: core::fmt::Display>(error: E) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

/// Every `Bearer` credential on the request, and every `x-ever-now-session` one, as raw strings.
///
/// Both header names may legally appear more than once — `HeaderMap` keeps them all and
/// `HeaderMap::get` hands back only the first — so the counting has to walk `get_all`. A
/// non-`Bearer` `Authorization` (the Basic-auth gate in front of the deployed sites sends one)
/// is not a credential this API reads and is not counted.
fn presented_credentials(headers: &HeaderMap) -> (Vec<String>, Vec<String>) {
    let bearers = headers
        .get_all("authorization")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .filter_map(|value| value.strip_prefix("Bearer "))
        .map(|token| token.trim().to_owned())
        .collect();
    let sessions = headers
        .get_all("x-ever-now-session")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .map(|value| value.trim().to_owned())
        .collect();
    (bearers, sessions)
}

/// Whether the request presents more than one distinct credential, and must therefore be refused
/// before anything is resolved (spec 017 FR-022, CHK019).
///
/// # The failure this closes
///
/// Reading `Authorization` first and falling through to `x-ever-now-session`, taking whichever is
/// found and never noticing that the other is there too, would resolve a request carrying an
/// agent's key in `Authorization` **and** a person's session in `x-ever-now-session` silently as
/// the key — the narrower, capped credential — with no indication to anyone that a second identity
/// had been presented and dropped. Reverse the precedence and the same request resolves as the
/// person, uncapped. Which account acted, and under which caps, would be decided by the order of
/// two lines rather than by anything the caller said.
///
/// A duplicated header is the same problem in one name: `Authorization` twice, with two different
/// tokens, would resolve as the first and drop the second.
///
/// So an ambiguous request is refused, and refused BEFORE the account lookup — there is no
/// database read, no `last_used_at` stamp on a key, and no mutation. Two credentials that are
/// byte-identical are not ambiguous: the web server forwarding the same token in both shapes is a
/// deployment detail, not a second identity.
///
/// `400` and not `401`: the credential may be perfectly live. What is wrong is the request.
fn ambiguous_credential(headers: &HeaderMap) -> Option<(StatusCode, String)> {
    let (bearers, sessions) = presented_credentials(headers);
    let distinct: std::collections::BTreeSet<&String> =
        bearers.iter().chain(sessions.iter()).collect();
    if bearers.len() + sessions.len() > 1 && distinct.len() > 1 {
        return Some((
            StatusCode::BAD_REQUEST,
            "this request presents more than one credential. Send exactly one, in either \
             `Authorization: Bearer` or `x-ever-now-session`, and never two that differ"
                .to_owned(),
        ));
    }
    None
}

/// The raw credential a request carries, from either header shape: `Authorization: Bearer`
/// (agents, API callers) or `x-ever-now-session` (the web server forwarding its cookie).
///
/// Unclassified on purpose — [`Credential`] decides what it IS.
///
/// `None` when the request is ambiguous, so every caller that does not go through
/// [`request_actor`] — the staff surface reads [`presented_token`] directly — fails closed rather
/// than picking one of two identities. [`presents_credential`] deliberately still answers `true`
/// for that request, so a money lane cannot demote an ambiguous caller to a guest and book their
/// purchase under a `guest-…` string.
fn raw_bearer(headers: &HeaderMap) -> Option<String> {
    if ambiguous_credential(headers).is_some() {
        return None;
    }
    let (bearers, sessions) = presented_credentials(headers);
    bearers
        .into_iter()
        .next()
        .or_else(|| sessions.into_iter().next())
}

/// What kind of credential a request presented.
///
/// # Why this is a type and not a boolean beside the token
///
/// Two credentials now arrive in the same `Authorization: Bearer` header — a magic-link session and
/// an operator-issued API key (D4, D96 §2) — and they must NEVER be resolved against each other's
/// table. Looking a key up as a session answers `401` for a perfectly good key; looking a session up
/// as a key would be worse, because [`ever_now_auth::keys::key_identity`] stamps `last_used_at` and
/// would be writing against a hash that means something else.
///
/// The discriminator is the raw value's `ever_now_live_` prefix, which is on the credential precisely so
/// that this decision needs no database round trip — and so a leaked key is recognisable as one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Credential {
    /// A magic-link session: the widest authority the product issues, and a person is behind it.
    Session(String),
    /// An operator-issued API key: narrower by construction, and capped.
    Key(String),
    /// A seller-workspace credential (`ever_now_ws_…`, spec 034): acts for a WORKSPACE, on the sell
    /// side only, and only on `/v1/seller-workspace/*`. Every other route refuses it — see
    /// [`request_actor`].
    Workspace(String),
}

/// Classifies whatever credential the request presented, if any.
#[must_use]
pub fn presented_credential(headers: &HeaderMap) -> Option<Credential> {
    raw_bearer(headers).map(|raw| {
        if ever_now_auth::keys::looks_like_key(&raw) {
            Credential::Key(raw)
        } else if ever_now_auth::workspace::looks_like_credential(&raw) {
            Credential::Workspace(raw)
        } else {
            Credential::Session(raw)
        }
    })
}

/// The SESSION token a request carries — `None` when it carried an API key instead.
///
/// The narrowing is the point rather than a convenience: `crates/api/src/staff.rs` resolves staff
/// sessions through this function, and a staff surface that accepted an agent's key as a candidate
/// session would be asking the session table a question about a credential from another table. It
/// would answer `401` today, which is correct by accident; returning `None` here makes it correct by
/// construction.
pub(crate) fn presented_token(headers: &HeaderMap) -> Option<String> {
    match presented_credential(headers)? {
        Credential::Session(token) => Some(token),
        Credential::Key(_) | Credential::Workspace(_) => None,
    }
}

/// Whether the request presents ANY credential shape at all.
///
/// For handlers that must tell "guest" apart from "dead session": a money action from a browser
/// whose session expired must answer `401`, never quietly demote the caller to a guest — the
/// person believes they are acting as their account, and booking the money elsewhere would make
/// that belief silently false. A presented-but-dead API KEY takes the same branch for the same
/// reason: an agent whose operator revoked its key must hear `401`, not spend as a guest.
///
/// An AMBIGUOUS request answers `true` here while [`raw_bearer`] answers `None`, and the
/// difference is deliberate: the caller plainly presented something, so the guest lanes must not
/// claim them as a guest — they get the `400` from [`request_actor`] instead.
#[must_use]
pub fn presents_credential(headers: &HeaderMap) -> bool {
    let (bearers, sessions) = presented_credentials(headers);
    !bearers.is_empty() || !sessions.is_empty()
}

/// Who is acting, and under which credential.
///
/// Every existing caller wants only the account and keeps using [`request_account`]. The handlers
/// that must treat a key differently — the ones that would let a key widen itself, and the ones that
/// spend — take this instead.
#[derive(Debug, Clone)]
pub struct Actor {
    /// The account the request acts as. Identical for both credential shapes: a key is a narrower
    /// way to act as one account (D93 §7.1, "caps attach to the human"), never a second account.
    pub account: ever_now_auth::Account,
    /// The key, when one was presented — with the caps the operator set on it.
    pub key: Option<ever_now_auth::KeyIdentity>,
}

/// The refusal a key gets on a route only a signed-in person may reach.
///
/// This one function IS the console-only asymmetry — *"a key must never be able to widen itself"* —
/// and it is one match arm rather than a permission subsystem on purpose: spend-control changes,
/// payout destinations, key management and the identity declaration are a short, closed list, and a
/// closed list guarded in one place cannot drift the way a scope vocabulary can.
///
/// `403` and not `401`: the credential is live and genuine, and presenting it again will never
/// help. `401` would tell an agent to retry with a better key, and there is no better key — the
/// operator has to do this themselves, signed in, which is what the message says.
#[must_use]
pub fn refuse_key(actor: &Actor, action: &str) -> Option<(StatusCode, String)> {
    actor.key.as_ref().map(|key| {
        (
            StatusCode::FORBIDDEN,
            format!(
                "console_only: the key `{}` cannot {action}. Spend caps, payout destinations, key \
                 management and the seller declaration are changed by a signed-in person in the web \
                 console and never by a credential, because a key must not be able to widen itself.",
                key.name
            ),
        )
    })
}

/// A JSON body whose parse is DEFERRED until the handler has decided the caller's authority.
///
/// # Why a route may not take `Json<T>` directly when it also refuses a credential
///
/// Axum runs extractors in declaration order and a body extractor must come last, so a handler
/// written as `(State, HeaderMap, Json<Body>)` has already rejected a body it cannot deserialize
/// **before its first line runs**. On a route that refuses API keys ([`refuse_key`]) that ordering
/// inverts the answer: a key attempting to widen itself was told `422 unknown field` — body
/// validation feedback — instead of `403 console_only`, and the console-only asymmetry was decided by
/// whether the agent happened to guess the right field names.
///
/// A caller with no authority on a route must learn exactly that, and must learn nothing else. So
/// these routes take the body as `DeferredJson<T>`, which is infallible as an extractor — the
/// rejection is CARRIED rather than returned — and unwrap it with [`body_after_authority`] once the
/// console check has passed.
///
/// The refusal an authorised caller gets for a genuinely bad body is unchanged, byte for byte: it
/// is the same [`JsonRejection`], reported with its own status and text. Only the precedence moved.
pub type DeferredJson<T> = Result<Json<T>, axum::extract::rejection::JsonRejection>;

/// Unwraps a [`DeferredJson`] body — call it AFTER the authorization check, never before.
///
/// # Errors
/// The rejection Axum would have returned on its own: `422` for a body the target type refuses,
/// `400` for malformed JSON, `415` without a JSON content type.
pub fn body_after_authority<T>(body: DeferredJson<T>) -> Result<T, (StatusCode, String)> {
    body.map(|Json(body)| body)
        .map_err(|rejection| (rejection.status(), rejection.body_text()))
}

/// The actor behind a request, or `None` — resolving whichever credential shape was presented.
///
/// # Errors
/// `503` when the request presents a credential but no database is configured, or the lookup fails.
pub async fn request_actor(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<Option<Actor>, (StatusCode, String)> {
    // Before anything is read: two different credentials on one request is a request whose
    // acting identity was going to be decided by header precedence. Refused here, so no lookup
    // runs, no key's `last_used_at` is stamped, and no lane downstream mutates (FR-022).
    if let Some(refusal) = ambiguous_credential(headers) {
        return Err(refusal);
    }
    let Some(credential) = presented_credential(headers) else {
        return Ok(None);
    };
    // A seller-workspace credential is refused HERE, before any lookup, on every route that
    // resolves its caller through this function — which is every route except
    // `/v1/seller-workspace/*` (spec 034 FR-012). The refusal is by construction, not by a list:
    // a route added tomorrow that calls `request_actor` refuses it without anyone remembering to.
    // It acts for a workspace on the sell side only; it is not a person, buys nothing, and holds no
    // `/v1/my/*`, staff, credential, payee or membership authority.
    if matches!(credential, Credential::Workspace(_)) {
        return Err(refuse_workspace_credential());
    }
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let now = OffsetDateTime::now_utc();
    match credential {
        Credential::Session(token) => Ok(session_account(&mut conn, &token, now)
            .await
            .map_err(service_unavailable)?
            .map(|account| Actor { account, key: None })),
        Credential::Key(raw) => Ok(ever_now_auth::keys::key_identity(&mut conn, &raw, now)
            .await
            .map_err(service_unavailable)?
            .map(|key| Actor {
                account: key.account.clone(),
                key: Some(key),
            })),
        Credential::Workspace(_) => Err(refuse_workspace_credential()),
    }
}

/// The refusal every route outside `/v1/seller-workspace/*` gives a workspace credential.
///
/// `403` and not `401`: the credential may be live, and presenting it again will never help — this
/// route is simply not one a workspace credential reaches.
#[must_use]
pub fn refuse_workspace_credential() -> (StatusCode, String) {
    (
        StatusCode::FORBIDDEN,
        "workspace_credential_not_accepted: a seller-workspace credential acts only on \
         /v1/seller-workspace routes. It cannot buy, bid, claim, check out, sign in or reach \
         /v1/my, staff, key, payee or membership routes."
            .to_owned(),
    )
}

/// The credential a request presented, or the `400` an ambiguous request earns — for the seller
/// workspace's own resolver, which must classify before it resolves and must refuse ambiguity the
/// same way [`request_actor`] does.
///
/// # Errors
/// `400` when the request carries more than one distinct credential.
pub fn classified_credential(
    headers: &HeaderMap,
) -> Result<Option<Credential>, (StatusCode, String)> {
    if let Some(refusal) = ambiguous_credential(headers) {
        return Err(refusal);
    }
    Ok(presented_credential(headers))
}

/// The refusal a gated lane gives a caller carrying NO credential, under `EVER_NOW_REQUIRE_AUTH`.
///
/// One function rather than a literal at each gated lane, so the four cannot drift apart on the
/// status: `401` and never `403`, because presenting a live session is exactly what makes the
/// request work. `action` completes "sign in to …", because a bare "sign in" leaves the caller
/// guessing which of several routes in one submission was refused.
#[must_use]
pub fn gate_closed(action: &str) -> (StatusCode, String) {
    (StatusCode::UNAUTHORIZED, format!("sign in to {action}"))
}

/// A deferred `Json` rejection, answered in this API's `(status, sentence)` shape — unchanged.
///
/// # Why a handler would defer one at all
///
/// **Axum runs the body extractor before a line of the handler.** A route written as
///
/// ```ignore
/// pub async fn dispute(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<Gate>)
/// ```
///
/// judges the BODY first and the CALLER second, so a request with no credential and a malformed
/// body is answered `422`. Two things are wrong with that, and the second is the serious one:
///
/// 1. It is untrue. `422` says the credentials were fine and the body was not.
/// 2. It is a disclosure. An unauthenticated prober learns the wire shape of a route they may not
///    call — including, on the staff surface, which field names an admin endpoint accepts and
///    which it rejects as unknown. Spec 017's private surface is explicit that a caller without a
///    session "learns nothing", and a body-validation error is something.
///
/// Observed on `/v1/slots/{id}/dispute`, which answered `422` to a credential-free request and
/// made a probe in this repository's own operating notes report the wrong thing.
///
/// # The shape that fixes it
///
/// Taking the body as `Result<Json<T>, JsonRejection>` makes extraction INFALLIBLE: the handler
/// receives the rejection instead of the request being refused before it runs. The handler then
/// resolves the caller first and unwraps the body second:
///
/// ```ignore
/// let buyer = answering_buyer(&state, &headers).await?;   // 401 first
/// let Json(body) = body.map_err(malformed_body)?;         // then 400/415/422, unchanged
/// ```
///
/// Nothing an AUTHENTICATED caller sees changes: the status and the sentence are Axum's own, read
/// straight off the rejection rather than re-invented here — a hand-written message would be a
/// second wording of an error the framework already words, and the two would drift.
#[must_use]
pub fn malformed_body(rejection: &axum::extract::rejection::JsonRejection) -> (StatusCode, String) {
    (rejection.status(), rejection.body_text())
}

/// The refusal a SUSPENDED account gets on a money or action lane (D78 §2).
///
/// # Why only those lanes
///
/// D78 rules that suspension *"stops the buyer buying"*, and nothing wider was ruled. So this
/// is called from the three lanes that already resolve an account in order to spend or list —
/// the claim, the bid and the listing mutation — and from nowhere else. Reads, the dashboard,
/// the profile and sign-in are untouched: a suspended person must still be able to see what
/// happened to them and read the reason, which is the difference between an enforcement action
/// and a disappearance.
///
/// # Why the reason is returned
///
/// The staff action requires one (`POST /v1/staff/accounts/{id}/suspend`), and a refusal that
/// withheld it would leave the person with a `403` and nothing to write to support about. There
/// is no published appeal right to point them at — the AUP deliberately promises none today — so
/// the reason IS the whole of what they get, which is the argument for returning it rather than
/// against.
#[must_use]
pub fn refuse_suspended(
    account: &ever_now_auth::Account,
    action: &str,
) -> Option<(StatusCode, String)> {
    account.suspended_at.map(|_| {
        (
            StatusCode::FORBIDDEN,
            format!(
                "this account is suspended and cannot {action}. Reason on file: see your \
                 dashboard, or reply to the notice you were sent."
            ),
        )
    })
}

/// The account behind a request, or `None`. Shared by every handler that cares.
///
/// Resolves EITHER credential shape, so every route that already reads an account works for an
/// agent's key with no edit — which is the whole point of accepting a key beside the session rather
/// than building a parallel API. The routes where that would be wrong take [`request_actor`] and
/// call [`refuse_key`]; there is no third possibility, and the list of those routes is short enough
/// to hold in one head.
///
/// # Errors
/// `503` when the request presents a credential but no database is configured, or the lookup fails.
pub async fn request_account(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<Option<ever_now_auth::Account>, (StatusCode, String)> {
    Ok(request_actor(state, headers)
        .await?
        .map(|actor| actor.account))
}

/// The account behind a request that only a signed-in PERSON may make.
///
/// The four routes that use it, plus `/v1/my/keys`, are the console-only closed list: key management,
/// spend-control changes, payout destinations, and the identity a seller trades under. Paying with a
/// card the person saved before (`/v1/checkout/intents/{id}/confirm`) is on it too: a key would
/// spend that card with no person present. A key that
/// could reach any of them could widen itself — directly, by re-capping; or in effect, by pointing
/// the money somewhere else or re-declaring what it is.
///
/// # Errors
/// `401` without any credential; `403` with the `console_only` refusal for an API key.
pub async fn console_account(
    state: &AppState,
    headers: &HeaderMap,
    action: &str,
) -> Result<ever_now_auth::Account, (StatusCode, String)> {
    let actor = request_actor(state, headers)
        .await?
        .ok_or((StatusCode::UNAUTHORIZED, "no live session".to_owned()))?;
    if let Some(refusal) = refuse_key(&actor, action) {
        return Err(refusal);
    }
    Ok(actor.account)
}

/// Refuses a purchase that does not fit inside the caps the operator set on the key.
///
/// # Why one function for all three spending lanes
///
/// A bid, a rank claim and a checkout intent are three different purchases with three different
/// bodies, and a cap enforced separately in each is a cap that is eventually enforced in two of
/// them. This is the whole decision — currency, per-purchase, approval, rolling day — in one place,
/// reading one pure function ([`ever_now_auth::keys::check_caps`]) whose arithmetic has its own unit
/// tests.
///
/// A SESSION-authenticated person is uncapped, exactly as today: caps are a property of a
/// credential an operator issued to something else, not of the person who issued it.
///
/// # Errors
/// `403` with the refusal's machine-readable code first (`cap_exceeded`, `approval_required`,
/// `cap_currency_mismatch`); `503` on storage failure. `403` rather than `401` because the
/// credential is live and genuine — presenting it again will never help, and only the operator,
/// signed in, can change the answer.
pub async fn refuse_over_cap(
    conn: &mut sqlx::PgConnection,
    actor: &Actor,
    amount_minor: i64,
    currency: &str,
) -> Result<(), (StatusCode, String)> {
    let Some(key) = actor.key.as_ref() else {
        return Ok(());
    };
    let spent = ever_now_auth::keys::spend_in_window(
        conn,
        &key.key_id,
        &key.caps.currency,
        OffsetDateTime::now_utc(),
    )
    .await
    .map_err(service_unavailable)?;
    match ever_now_auth::keys::check_caps(&key.caps, amount_minor, currency, spent) {
        None => Ok(()),
        Some(refusal) => Err((StatusCode::FORBIDDEN, refusal.message())),
    }
}

/// Books a purchase against the key that made it, in the caller's own transaction.
///
/// A no-op for a session. **Call it inside the transaction that commits the purchase** wherever the
/// lane has one: a spend recorded outside it is a cap that a crash between the two silently raises,
/// and it raises it in the direction that spends the operator's money.
///
/// # Errors
/// `503` on storage failure.
pub async fn book_key_spend(
    tx: &mut sqlx::PgConnection,
    actor: &Actor,
    amount_minor: i64,
    currency: &str,
    lane: &str,
    reference: Option<&str>,
) -> Result<(), (StatusCode, String)> {
    let Some(key) = actor.key.as_ref() else {
        return Ok(());
    };
    ever_now_auth::keys::record_spend(
        tx,
        &key.key_id,
        amount_minor,
        currency,
        lane,
        reference,
        OffsetDateTime::now_utc(),
    )
    .await
    .map_err(service_unavailable)
}

/// The account behind a request on a lane where **a body-supplied identity is not a credential**,
/// whatever `EVER_NOW_REQUIRE_AUTH` says.
///
/// The escrow gate's rule, extracted so the lanes that share it cannot
/// drift: some routes assert *you ARE an existing party*, on a call that moves that party's money
/// or writes against their name. `GET /v1/slots/{id}` names the buyer without a credential, so on
/// such a lane the body's `buyer` field would let anyone who can read a slot act as its buyer. An
/// assertion is not a credential.
///
/// The guest lane is deliberate elsewhere and stays: an anonymous visitor may BID, because a bid
/// mints its own throwaway identity and commits only the bidder.
///
/// **One refusal for every credential-free shape.** A `401` that distinguished "you sent nothing"
/// from "your session died" would tell an unauthenticated prober which slots have live sessions
/// behind them.
///
/// # Errors
/// `401` for a caller with no live session, in either shape; `503` when the lookup cannot run.
pub async fn session_only(
    state: &AppState,
    headers: &HeaderMap,
    action: &str,
) -> Result<ever_now_auth::Account, (StatusCode, String)> {
    match request_account(state, headers).await? {
        Some(account) => Ok(account),
        None if presents_credential(headers) => Err((
            StatusCode::UNAUTHORIZED,
            "your session has ended: sign in again".to_owned(),
        )),
        None => Err(gate_closed(action)),
    }
}

/// A login request, as posted.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginBody {
    /// The address to mail the link to.
    pub email: String,
}

/// POST `/v1/auth/login` — issue a magic link.
///
/// # Errors
/// `503` without a database; `422` for an implausible address (shape only — a plausible unknown
/// address still answers `{ok:true}`, see the module note on enumeration).
pub async fn login(
    State(state): State<AppState>,
    Json(body): Json<LoginBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    // Spec 044: a deployment whose switch leaves the magic link out issues no links. Answered like
    // a route that does not exist, the same way every switched-off surface here answers.
    if !state.sign_in.offers_email() {
        return Err((StatusCode::NOT_FOUND, "not found".to_owned()));
    }
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let login_url = format!("{}/login/verify", state.web_url);
    let issued = issue_login(&mut tx, &body.email, &login_url, OffsetDateTime::now_utc())
        .await
        .map_err(|error| match error {
            // A rate limit is not a malformed request, and a client that cannot tell them apart
            // will retry immediately and keep being refused. 429 is the only status that tells a
            // browser, a script and a person the same true thing: ask again later.
            ever_now_core::EverNowError::TooMany(message) => {
                (StatusCode::TOO_MANY_REQUESTS, message)
            }
            other => (StatusCode::UNPROCESSABLE_ENTITY, other.to_string()),
        })?;
    tx.commit().await.map_err(service_unavailable)?;

    // The raw token is dropped here in every real deployment; the dev door hands it back so a
    // local flow (and the e2e suite) can complete without SMTP.
    if state.dev_mail {
        return Ok(Json(
            serde_json::json!({ "ok": true, "dev_token": issued.raw }),
        ));
    }
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// A verification, as posted by the web server.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerifyBody {
    /// The raw magic-link token, straight from the link.
    pub token: String,
}

/// POST `/v1/auth/verify` — consume a magic link, mint a session.
///
/// # Errors
/// `503` without a database; `401` for an expired/used/unknown link.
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
    let account = verify_login(&mut tx, &body.token, now)
        .await
        .map_err(|error| (StatusCode::UNAUTHORIZED, error.to_string()))?;
    let session = create_session(&mut tx, &account.id, now)
        .await
        .map_err(service_unavailable)?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok(Json(serde_json::json!({
        "session_token": session.raw,
        "expires_at": session
            .expires_at
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default(),
        "account": { "id": account.id, "email": account.email, "handle": account.handle },
    })))
}

/// GET `/v1/me` — the account behind the presented session.
///
/// # Errors
/// `503` without a database; `401` without a live session.
pub async fn me(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let account = request_account(&state, &headers)
        .await?
        .ok_or((StatusCode::UNAUTHORIZED, "no live session".to_owned()))?;
    Ok(Json(serde_json::json!({
        "id": account.id, "email": account.email, "handle": account.handle,
    })))
}

/// GET `/v1/handles/{handle}` — is this root-namespace name held by anybody?
///
/// # Why a public read exists for this at all
///
/// `now.ever.co/{handle}` is the seller's address and the centre of gravity of the whole IA, and the
/// page had exactly two states: a card or a listing exists (200), or **nobody holds the name**
/// (404, "@name is available — sign in and claim it"). There is a third, and every new seller
/// passes through it: the dashboard's own checklist tells them to claim their handle, ticks
/// "✓ Done", and says *"Then share it: now.ever.co/{handle}"* — and until they save a profile card
/// or a listing, that URL answered **404 inviting somebody else to take the name**, and served a
/// search engine a 404 for the one URL the seller was told to share.
///
/// The web page cannot know this on its own. A claim writes `account.handle` and nothing else —
/// no profile row, no listing — so `GET /v1/profiles/{handle}` and `GET /v1/sellers/{h}/market`
/// both correctly answer "nothing", and "nothing" is what the page was rendering. This read is the
/// missing fact, and it is the smallest one that closes the gap: one boolean, no account
/// identity attached.
///
/// # It discloses nothing new
///
/// The 404 page has always told a stranger, in words, that a name is available; `POST
/// /v1/handles/claim` has always answered `422 that handle is taken` for one that is not. This
/// says the same thing in the other direction, without an email, an id, or a session behind it.
///
/// # The shape is a STATE, not a boolean
///
/// `{"state": "held" | "available" | "retired"}` rather than `{"held": true}`, because D88 needs a
/// third answer and a boolean has two. Retirement is the third value, so the
/// page's three branches are three branches.
///
/// **Retired is checked FIRST and answered reason-free.** A retired handle has no `account` row, so
/// asking "is it held?" first would answer `available` — which is the one wrong answer here, since
/// it invites a claim the write path then refuses. Nothing about why it ended or who held it is
/// projected: spec 007's data model makes reason, prior owner and release eligibility private, and
/// `ever_now_auth::HandleRetirement` does not carry them at all.
///
/// # Errors
/// `503` without a database.
pub async fn handle_state(
    State(state): State<AppState>,
    axum::extract::Path(handle): axum::extract::Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    // Folded to lowercase like the claim path folds it (`claim` lowercases into `wanted` before
    // screening, and `account.handle` only ever holds the folded form). Without this, `/Maya`
    // would report Maya's own name available to anybody who typed it with a capital.
    let wanted = handle.trim().to_lowercase();
    if let Some(retired) = ever_now_auth::handle_retirement(&mut conn, &wanted)
        .await
        .map_err(service_unavailable)?
    {
        return Ok(Json(serde_json::json!({
            "handle": wanted,
            "state": "retired",
            // The date, and nothing else. It is what makes "gone" legible to a reader rather than
            // indistinguishable from a typo, and it discloses nothing the policy protects.
            "retired_at": retired
                .retired_at
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap_or_default(),
        })));
    }
    let held = ever_now_auth::account_by_handle(&mut conn, &wanted)
        .await
        .map_err(service_unavailable)?
        .is_some();
    Ok(Json(serde_json::json!({
        "handle": wanted,
        "state": if held { "held" } else { "available" },
    })))
}

/// POST `/v1/auth/logout` — revoke the presented session. Idempotent.
///
/// # Errors
/// `503` without a database.
pub async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    if let Some(token) = presented_token(&headers) {
        let Some(pool) = state.pool.as_ref() else {
            return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
        };
        let mut conn = pool.acquire().await.map_err(service_unavailable)?;
        revoke_session(&mut conn, &token)
            .await
            .map_err(service_unavailable)?;
    }
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// A handle claim, as posted.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimHandleBody {
    /// The root-namespace name being claimed.
    pub handle: String,
}

/// POST `/v1/handles/claim` — become a seller: claim a root-namespace handle.
///
/// # Screening (D85, AUP §8.1)
///
/// A handle is screened **before** it is claimed, and a non-pass verdict means the name is **not
/// claimed** — it stays available. That is the only reading of "hold" that works here: a handle is
/// an address, and holding it while nobody may use it would take the name out of circulation on a
/// model's say-so. The submission is queued, and an approval lets the claimant retry (the replay
/// path publishes the second attempt without asking the model again).
///
/// 🛑 **The screen is not a confusable defence and must not be mistaken for one.** D97 §4 is
/// explicit that `evern0w` resembling `evernow` is *"invisible to D85's screening, which reads a handle as
/// text"*. Folding confusables is a separate mechanism (D84 flagged it unbuilt), and the
/// `handle.release` capability exists for the cases that get through.
///
/// # Errors
/// `503` without a database; `401` without a session; `422` for an inadmissible, taken, or
/// second handle; `409` when the name is waiting on a review.
pub async fn claim(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: DeferredJson<ClaimHandleBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    // Console-only. A handle is the identity the whole account trades under and it
    // is claimed once, for ever; an agent minting its operator's public name is the widening this
    // rule exists to stop.
    //
    // The body is unwrapped after that decision, never by an extractor before it — see
    // [`DeferredJson`] for the defect that ordering fixes.
    let actor = request_actor(&state, &headers).await?.ok_or((
        StatusCode::UNAUTHORIZED,
        "sign in before claiming a handle".to_owned(),
    ))?;
    if let Some(refusal) = refuse_key(&actor, "claim a handle") {
        return Err(refusal);
    }
    let body = body_after_authority(body)?;
    let account = actor.account;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;

    let wanted = body.handle.trim().to_lowercase();
    // D88, before the moderation call: a retired name cannot be claimed by anyone, so screening it
    // would spend a model call to reach the same refusal. `410 handle_gone` rather than 404 —
    // the name existed, and a reader who followed an old link is owed the difference. Reason-free
    // by policy: no owner, no reason, no eligibility, and the same body whatever ended it.
    if ever_now_auth::handle_retirement(&mut conn, &wanted)
        .await
        .map_err(service_unavailable)?
        .is_some()
    {
        return Err((StatusCode::GONE, "handle_gone".to_owned()));
    }
    let submission = ever_now_plugin_moderation_ai::store::NewSubmission::new(
        ever_now_moderation_api::Surface::Handle,
        "handle",
        &wanted,
        &wanted,
    );
    let decision = crate::moderation::decide(&state, &mut conn, &submission).await?;

    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    crate::moderation::record(&state, &mut tx, &submission, &decision, now).await?;
    if !decision.publishes() {
        // The record and its queue row commit; the claim does not happen. Committing rather than
        // rolling back is deliberate — the review row is the only thing that can ever unblock this
        // name, so losing it would leave the claimant with a refusal and no path.
        tx.commit().await.map_err(service_unavailable)?;
        return Err((
            StatusCode::CONFLICT,
            crate::moderation::held_message(ever_now_moderation_api::Surface::Handle),
        ));
    }
    claim_handle(&mut tx, &account.id, &body.handle)
        .await
        .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok(Json(
        serde_json::json!({ "ok": true, "handle": body.handle }),
    ))
}

/// The dev-mailbox query.
#[derive(Debug, Deserialize)]
pub struct DevMailQuery {
    /// Whose mail to read.
    pub to: String,
}

/// GET `/v1/dev/mail?to=` — the dev-only mailbox window. `404` unless `EVER_NOW_DEV_MAIL=1`.
///
/// # Errors
/// `404` when the door is closed (indistinguishable from the route not existing — a deployment
/// must not advertise it); `503` without a database.
pub async fn dev_mail(
    State(state): State<AppState>,
    Query(query): Query<DevMailQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    if !state.dev_mail {
        return Err((StatusCode::NOT_FOUND, "not found".to_owned()));
    }
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let rows = sqlx::query(
        "SELECT subject, body, created_at FROM mail_outbox WHERE to_email = $1
         ORDER BY id DESC LIMIT 10",
    )
    .bind(query.to.trim().to_lowercase())
    .fetch_all(&mut *conn)
    .await
    .map_err(service_unavailable)?;
    let mail: Vec<serde_json::Value> = rows
        .iter()
        .map(|row| {
            serde_json::json!({
                "subject": row.try_get::<String, _>("subject").unwrap_or_default(),
                "body": row.try_get::<String, _>("body").unwrap_or_default(),
            })
        })
        .collect();
    Ok(Json(serde_json::json!({ "mail": mail })))
}

// SPDX-License-Identifier: Apache-2.0
//! `/v1/my/payouts` — the seller's receiving position (D77, D2).
//!
//! Session-derived like everything under `/v1/my`: whose payouts comes from the session and from
//! nowhere else. A handle is required for the same reason the wallet requires one — earnings are
//! recorded against `seller:{handle}`, so an account without a handle has nothing to be paid.
//!
//! **Ever Now holds no money here.** The rail holds the seller's balance in an account the seller
//! owns; these routes create that account, hand back the rail's own onboarding link, and read the
//! standing back. No bank detail passes through this process, which is why onboarding is a
//! redirect and not a form.

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode},
};
use ever_now_checkout::payouts::{self, OnboardRefusal};
use serde::Deserialize;
use time::OffsetDateTime;

use crate::AppState;
use crate::auth::request_account;

/// Where the seller is, for the rail's payout-region check (D72 §2.3).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OnboardBody {
    /// ISO-3166 alpha-2, e.g. `US`. Refused when outside the entity's payout regions — better a
    /// refusal at onboarding than a seller who earns for a month and then learns they cannot be
    /// paid.
    pub country: String,
}

fn service_unavailable<E: core::fmt::Display>(error: E) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

/// The session's account and handle, or the refusal that explains which is missing.
async fn seller(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(ever_now_auth::Account, String), (StatusCode, String)> {
    let account = request_account(state, headers)
        .await?
        .ok_or((StatusCode::UNAUTHORIZED, "no live session".to_owned()))?;
    let handle = account.handle.clone().ok_or((
        StatusCode::CONFLICT,
        "claim a handle first: payouts follow the seller at now.ever.co/@<handle>".to_owned(),
    ))?;
    Ok((account, handle))
}

/// GET `/v1/my/payouts` — where the session's own receiving position stands.
///
/// # Errors
/// `401` without a live session; `409` before a handle is claimed; `503` without a database or a
/// checkout rail.
pub async fn read(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let (account, _handle) = seller(&state, &headers).await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let Some(deps) = state.checkout.as_ref() else {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "this deployment has no payout rail".to_owned(),
        ));
    };
    let standing = payouts::standing(pool, deps, &account.id, OffsetDateTime::now_utc())
        .await
        .map_err(service_unavailable)?;
    Ok(Json(serde_json::json!({
        "state": standing.state.as_str(),
        "payouts_enabled": standing.can_receive,
        "details_submitted": standing.onboarding_complete,
        "requirements_due": standing.outstanding,
        "disabled_reason": standing.blocked_reason,
        // Tier 0 for everyone at launch (D91); the guard is stated so the page can say when the
        // money is expected rather than leaving the seller to guess.
        "tier": 0,
        "guard_hours": ever_now_plugin_wallet::store::guard_hours(0),
        // D2, in the one place a seller might assume otherwise.
        "held_by": "the payment rail, in an account you own. Ever Now never holds your money",
    })))
}

/// POST `/v1/my/payouts/onboard` — create or resume the receiving position, and hand back the
/// rail's onboarding link.
///
/// Called on every click of "Set up payouts": the link expires in minutes and is single-use, so a
/// fresh one is minted each time while the underlying account is created only once.
///
/// # Errors
/// `401` without a live session; `409` before a handle is claimed; `422` for a country outside
/// the entity's payout regions; `503` without a database, a rail, or when the rail gives no
/// usable answer (unreachable, or an answer that could not be read); `502` when the rail
/// refuses. The last two say so in this product's words: the rail's own text goes to the log
/// ([`onboarding_refused`]).
pub async fn onboard(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: crate::auth::DeferredJson<OnboardBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    // Console-only: this route decides WHERE the money goes. It is the single
    // clearest case for the rule — a credential that could point an account's payouts at a
    // different rail account would not need to widen itself to take everything.
    //
    // `GET /v1/my/payouts` above is deliberately NOT guarded: reading where the money stands is
    // exactly what an agent operator's tooling should be able to do without a person present.
    //
    // The body is unwrapped BELOW this line, never by an extractor above it: on a route that
    // refuses a credential outright, a body-shaped refusal is the wrong answer and tells the
    // wrong caller something. See `crate::auth::DeferredJson`.
    crate::auth::console_account(&state, &headers, "start payout onboarding").await?;
    let body = crate::auth::body_after_authority(body)?;
    let (account, handle) = seller(&state, &headers).await?;
    if body.country.len() != 2 || !body.country.chars().all(|c| c.is_ascii_alphabetic()) {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "country must be a two-letter ISO-3166 code, e.g. US".to_owned(),
        ));
    }
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let Some(deps) = state.checkout.as_ref() else {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "this deployment has no payout rail".to_owned(),
        ));
    };
    // A console account is a person, so it has a mailbox; a seller account a workspace owns
    // is onboarded through its workspace's payee (spec 034 FR-027), never here.
    let Some(email) = account.email.as_deref() else {
        return Err((
            StatusCode::CONFLICT,
            "this seller account belongs to a workspace; its payouts are routed to a payee the \
             workspace owner attaches"
                .to_owned(),
        ));
    };
    let started = payouts::onboard(
        pool,
        deps,
        &account.id,
        &handle,
        email,
        &body.country,
        OffsetDateTime::now_utc(),
    )
    .await
    .map_err(service_unavailable)?;
    match started {
        Ok((url, expires_at)) => Ok(Json(serde_json::json!({
            "url": url,
            "expires_at": expires_at.unix_timestamp(),
        }))),
        Err(refusal) => Err(onboarding_refused(&account.id, &refusal)),
    }
}

/// A refused onboarding, as the seller's console is told it — and as the server's log keeps it.
///
/// The two are different sentences on purpose. The rail's own text is written for an operator: it
/// can quote the provider and, when an account was created before the failure, name that account.
/// That goes to the log, with the account it was for. The response says what happened in this
/// product's words and nothing of the provider's.
///
/// `503` for "no usable answer" (unreachable, or an answer that could not be read): asking again
/// is safe, and the same request is given the same account. `502` only when the provider refused.
pub(crate) fn onboarding_refused(
    account_id: &str,
    refusal: &OnboardRefusal,
) -> (StatusCode, String) {
    let status = match refusal {
        OnboardRefusal::UnsupportedCountry(_) => StatusCode::UNPROCESSABLE_ENTITY,
        OnboardRefusal::RailUnavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
        OnboardRefusal::RailRefused(_) => StatusCode::BAD_GATEWAY,
    };
    if !matches!(refusal, OnboardRefusal::UnsupportedCountry(_)) {
        tracing::warn!(
            account = account_id,
            status = status.as_u16(),
            rail = refusal.for_staff(),
            "payee onboarding did not start"
        );
    }
    (status, refusal.for_the_seller())
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;
    use ever_now_checkout::payouts::OnboardRefusal;

    use super::onboarding_refused;

    /// What both onboarding routes answer a refusal with: the class in the status, and a body
    /// with nothing of the provider's in it — least of all the account a failed call left behind.
    #[test]
    fn a_refused_onboarding_answers_in_this_products_words() {
        let rails = "create account link: account_invalid; the Express account `acct_1AbCdEf` was \
                     created at Stripe by this call and is recorded nowhere here";
        let (status, body) =
            onboarding_refused("01ACCOUNT", &OnboardRefusal::RailRefused(rails.to_owned()));
        assert_eq!(status, StatusCode::BAD_GATEWAY);
        assert!(body.starts_with("payouts could not be set up: "), "{body}");
        assert!(
            !body.contains("acct_") && !body.contains("Stripe"),
            "{body}"
        );

        // No usable answer is not a refusal: 503, and trying again is the advice.
        let (status, body) = onboarding_refused(
            "01ACCOUNT",
            &OnboardRefusal::RailUnavailable(rails.to_owned()),
        );
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(body.contains("trying again is safe"), "{body}");
        assert!(
            !body.contains("acct_") && !body.contains("Stripe"),
            "{body}"
        );

        // A country is the seller's own choice, so that sentence is theirs.
        let country = "`ZZ` is outside the payout regions this rail serves";
        let (status, body) = onboarding_refused(
            "01ACCOUNT",
            &OnboardRefusal::UnsupportedCountry(country.to_owned()),
        );
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body, country);
    }
}

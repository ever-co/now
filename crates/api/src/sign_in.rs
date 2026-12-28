// SPDX-License-Identifier: Apache-2.0
//! Which sign-in doors a deployment offers, and the Ever ID door (spec 044).
//!
//! # The switch: `EVER_NOW_SIGN_IN_PROVIDERS`
//!
//! A comma-separated list, in the order the sign-in page offers them: `ever_id` (Ever ID, an
//! OIDC issuer — `auth.ever.co`, or `auth-stage.ever.co` for dev and stage) and `email`
//! (the magic link, D12). Unset means every door this deployment has configured, Ever ID first —
//! so a deployment with no Ever ID client offers the e-mail link alone and needs no new setting.
//! An unknown name, a repeated name, an empty list, or `ever_id` without its client is a boot
//! failure: a switch that silently hid a door would look like a working deployment.
//!
//! Turning `email` off closes the door that ISSUES links (`POST /v1/auth/login` answers 404);
//! redeeming one (`POST /v1/auth/verify`) stays open, because staff and workspace invitations mint
//! links on their own paths and a link already in an inbox must still work.
//!
//! # The flow, and which half runs where
//!
//! The session cookie belongs to the web origin (`auth.rs` says why), and the client secret belongs
//! to this process, so the flow is split exactly along that line:
//!
//! 1. The web's `/login/ever-id` asks [`start`] for an attempt. This mints the attempt
//!    (`ever_now_auth::begin_oidc_login`) and answers the issuer's authorization URL — code flow,
//!    PKCE S256, the attempt's `state` — plus the attempt's browser `binding`, which the web keeps
//!    in a short-lived `HttpOnly` cookie and nowhere else.
//! 2. The browser signs in at the issuer and comes back to the web's `/login/ever-id/callback`.
//! 3. The web posts the `state` and `code` from the URL, with the `binding` from its cookie, to
//!    [`finish`]. This spends the attempt (all three must match, once, within ten minutes, for this
//!    provider), exchanges the code with the client secret and the PKCE verifier, reads the profile
//!    from userinfo, binds the subject (`ever_now_auth::sign_in_with_identity`), and answers a
//!    session token in the same shape as `POST /v1/auth/verify`. The web sets the cookie.
//!
//! Nothing here logs a code, a state, a binding, a token or the secret.

use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use ever_now_auth::{
    ExternalIdentity, IdentityRefusal, begin_oidc_login, consume_oidc_login, create_session,
    sign_in_with_identity,
};
use ever_now_oidc_client::{Client, Endpoints, Provider, authorize_url};
use serde::Deserialize;
use time::OffsetDateTime;

use crate::AppState;

/// The switch's environment variable.
pub const PROVIDERS_VAR: &str = "EVER_NOW_SIGN_IN_PROVIDERS";
/// Ever ID's issuer. Defaults to production Ever ID; dev and stage name `https://auth-stage.ever.co`.
pub const EVER_ID_ISSUER_VAR: &str = "EVER_NOW_EVER_ID_ISSUER";
/// Ever ID's client id (public).
pub const EVER_ID_CLIENT_ID_VAR: &str = "EVER_NOW_EVER_ID_CLIENT_ID";
/// Ever ID's client secret (a secret: from the deployment's secret store, never a `ConfigMap`).
pub const EVER_ID_CLIENT_SECRET_VAR: &str = "EVER_NOW_EVER_ID_CLIENT_SECRET";
/// Production Ever ID.
pub const DEFAULT_EVER_ID_ISSUER: &str = "https://auth.ever.co";
/// Where the issuer sends the browser back, on the WEB origin. Registered at the issuer as
/// `{EVER_NOW_WEB_URL}/login/ever-id/callback`.
pub const EVER_ID_CALLBACK_PATH: &str = "/login/ever-id/callback";

/// One door a deployment may offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Door {
    /// Ever ID, through OIDC.
    EverId,
    /// The magic link (D12).
    Email,
}

impl Door {
    /// The switch's name for the door, and its id on the wire.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::EverId => "ever_id",
            Self::Email => "email",
        }
    }

    /// The words the sign-in page uses for it.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::EverId => "Ever ID",
            Self::Email => "E-mail link",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        match name {
            "ever_id" => Some(Self::EverId),
            "email" => Some(Self::Email),
            _ => None,
        }
    }
}

/// An OIDC door: the registered client, and the issuer's endpoints once discovered.
pub struct OidcDoor {
    door: Door,
    /// The URL segment (`/v1/auth/oidc/{slug}/…`, `/login/{slug}`).
    slug: &'static str,
    provider: Provider,
    client: Client,
    endpoints: tokio::sync::OnceCell<Endpoints>,
}

impl core::fmt::Debug for OidcDoor {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        // `Provider`'s own Debug redacts the secret; this only chooses what else to show.
        f.debug_struct("OidcDoor")
            .field("door", &self.door)
            .field("provider", &self.provider)
            .finish_non_exhaustive()
    }
}

impl OidcDoor {
    /// The issuer this door sends people to.
    #[must_use]
    pub fn issuer(&self) -> &str {
        self.provider.issuer()
    }

    /// The registered client id.
    #[must_use]
    pub fn client_id(&self) -> &str {
        self.provider.client_id()
    }

    /// The redirect URI the client is registered with.
    #[must_use]
    pub fn redirect_uri(&self) -> &str {
        self.provider.redirect_uri()
    }

    /// The issuer's endpoints, discovered once per process. A failed discovery is not cached, so
    /// the next sign-in tries again.
    ///
    /// # Errors
    /// What discovery refused or could not reach.
    pub async fn endpoints(&self) -> Result<&Endpoints, ever_now_oidc_client::Error> {
        self.endpoints
            .get_or_try_init(|| self.client.discover(&self.provider))
            .await
    }
}

/// The doors this deployment offers, in order, settled once at boot.
#[derive(Debug)]
pub struct SignIn {
    offered: Vec<Door>,
    ever_id: Option<Arc<OidcDoor>>,
}

impl SignIn {
    /// The magic link alone — the state of every deployment before spec 044, and the fallback of
    /// the infallible test constructor.
    #[must_use]
    pub fn email_only() -> Self {
        Self {
            offered: vec![Door::Email],
            ever_id: None,
        }
    }

    /// Reads the switch and Ever ID's client from the environment.
    ///
    /// # Errors
    /// See [`Self::from_config`].
    pub fn from_env(web_origin: &str) -> Result<Self, String> {
        Self::from_config(|name| std::env::var(name).ok(), web_origin)
    }

    /// Reads the switch and Ever ID's client through `lookup` (the environment, or a test's map).
    ///
    /// `web_origin` is the already-validated `EVER_NOW_WEB_URL`: the callback is registered on it.
    ///
    /// # Errors
    /// A sentence naming the variable at fault: half an Ever ID client, an issuer without a client,
    /// an unusable issuer, an unknown or repeated door, an empty list, or `ever_id` listed without
    /// a client.
    pub fn from_config(
        lookup: impl Fn(&str) -> Option<String>,
        web_origin: &str,
    ) -> Result<Self, String> {
        let read = |name: &str| {
            lookup(name)
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        let client_id = read(EVER_ID_CLIENT_ID_VAR);
        let client_secret = read(EVER_ID_CLIENT_SECRET_VAR);
        let issuer = read(EVER_ID_ISSUER_VAR);
        let ever_id = match (client_id, client_secret) {
            (Some(client_id), Some(client_secret)) => {
                let redirect_uri = format!(
                    "{}{EVER_ID_CALLBACK_PATH}",
                    web_origin.trim_end_matches('/')
                );
                let issuer = issuer.as_deref().unwrap_or(DEFAULT_EVER_ID_ISSUER);
                let provider = Provider::new(issuer, &client_id, &client_secret, &redirect_uri)
                    .map_err(|error| format!("{EVER_ID_ISSUER_VAR} / Ever ID client: {error}"))?;
                let client = Client::new().map_err(|error| error.to_string())?;
                Some(Arc::new(OidcDoor {
                    door: Door::EverId,
                    slug: "ever-id",
                    provider,
                    client,
                    endpoints: tokio::sync::OnceCell::new(),
                }))
            }
            (None, None) => {
                if issuer.is_some() {
                    return Err(format!(
                        "{EVER_ID_ISSUER_VAR} is set but the Ever ID client is not: set \
                         {EVER_ID_CLIENT_ID_VAR} and {EVER_ID_CLIENT_SECRET_VAR}, or unset the issuer"
                    ));
                }
                None
            }
            _ => {
                return Err(format!(
                    "{EVER_ID_CLIENT_ID_VAR} and {EVER_ID_CLIENT_SECRET_VAR} must be set together"
                ));
            }
        };

        let offered = match lookup(PROVIDERS_VAR) {
            None => {
                let mut doors = Vec::new();
                if ever_id.is_some() {
                    doors.push(Door::EverId);
                }
                doors.push(Door::Email);
                doors
            }
            Some(list) => {
                let mut doors = Vec::new();
                for name in list.split(',').map(str::trim).filter(|n| !n.is_empty()) {
                    let door = Door::parse(name).ok_or_else(|| {
                        format!(
                            "{PROVIDERS_VAR} names `{name}`, which is not a sign-in door: use \
                             `ever_id` and/or `email`"
                        )
                    })?;
                    if doors.contains(&door) {
                        return Err(format!("{PROVIDERS_VAR} names `{name}` twice"));
                    }
                    if door == Door::EverId && ever_id.is_none() {
                        return Err(format!(
                            "{PROVIDERS_VAR} offers `ever_id`, but {EVER_ID_CLIENT_ID_VAR} and \
                             {EVER_ID_CLIENT_SECRET_VAR} are not set"
                        ));
                    }
                    doors.push(door);
                }
                if doors.is_empty() {
                    return Err(format!(
                        "{PROVIDERS_VAR} is set but names no door: nobody could sign in"
                    ));
                }
                doors
            }
        };
        // A configured client the switch leaves out is inert: its routes answer 404.
        let ever_id = ever_id.filter(|_| offered.contains(&Door::EverId));
        Ok(Self { offered, ever_id })
    }

    /// The doors offered, in the order the sign-in page shows them.
    #[must_use]
    pub fn offered(&self) -> &[Door] {
        &self.offered
    }

    /// Whether the magic link may be requested.
    #[must_use]
    pub fn offers_email(&self) -> bool {
        self.offered.contains(&Door::Email)
    }

    /// The Ever ID door, when offered.
    #[must_use]
    pub fn ever_id(&self) -> Option<&Arc<OidcDoor>> {
        self.ever_id.as_ref()
    }

    /// The offered OIDC door a URL segment names.
    fn oidc(&self, slug: &str) -> Option<&Arc<OidcDoor>> {
        self.ever_id.as_ref().filter(|door| door.slug == slug)
    }
}

fn not_found() -> (StatusCode, String) {
    (StatusCode::NOT_FOUND, "not found".to_owned())
}

fn service_unavailable<E: core::fmt::Display>(error: E) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

/// The issuer could not be used. Logged with the provider and the error class only — the error
/// text carries no token, code or secret (`ever-now-oidc-client` guarantees that).
fn issuer_failed(
    door: &OidcDoor,
    step: &str,
    error: &ever_now_oidc_client::Error,
) -> (StatusCode, String) {
    tracing::warn!(provider = door.door.id(), step, %error, "sign-in through the issuer failed");
    match error {
        ever_now_oidc_client::Error::Refused(_) => (
            StatusCode::UNAUTHORIZED,
            format!(
                "{} did not accept this sign-in. Start again",
                door.door.label()
            ),
        ),
        _ => (
            StatusCode::BAD_GATEWAY,
            format!(
                "{} is not answering right now. Try again shortly, or sign in with an e-mail link",
                door.door.label()
            ),
        ),
    }
}

/// The issuer's identity could not be stored: a subject the schema cannot hold is the issuer's
/// unusable answer (502), anything else is our database (503).
fn identity_unusable(door: &OidcDoor, error: ever_now_core::EverNowError) -> (StatusCode, String) {
    match error {
        ever_now_core::EverNowError::Invalid(message) => {
            tracing::warn!(provider = door.door.id(), %message, "the issuer's identity is unusable");
            (
                StatusCode::BAD_GATEWAY,
                format!(
                    "{} answered with an identity this site cannot use",
                    door.door.label()
                ),
            )
        }
        other => service_unavailable(other),
    }
}

/// An identity that may not sign in, as a status and a sentence for the callback page.
fn identity_refused(door: &OidcDoor, refusal: &IdentityRefusal) -> (StatusCode, String) {
    match refusal {
        IdentityRefusal::UnverifiedEmail => (
            StatusCode::FORBIDDEN,
            format!(
                "{} has no verified e-mail address for you yet, so it cannot sign you in here.                  Verify it at {}, or sign in with an e-mail link",
                door.door.label(),
                door.door.label()
            ),
        ),
        IdentityRefusal::AddressInUse => (
            StatusCode::CONFLICT,
            format!(
                "an Ever Now account already uses this e-mail address and is not connected to                  this {} account. Sign in with an e-mail link instead",
                door.door.label()
            ),
        ),
    }
}

/// GET `/v1/auth/providers` — the doors this deployment offers, in order.
///
/// Public and credential-free: the sign-in page renders from it, and an agent reading it learns
/// which door to send a person through.
pub async fn providers(State(state): State<AppState>) -> Json<serde_json::Value> {
    let doors: Vec<serde_json::Value> = state
        .sign_in
        .offered()
        .iter()
        .map(|door| match door {
            Door::EverId => serde_json::json!({
                "id": door.id(),
                "label": door.label(),
                "kind": "oidc",
                "start": "/login/ever-id",
            }),
            Door::Email => serde_json::json!({
                "id": door.id(),
                "label": door.label(),
                "kind": "magic_link",
                "start": "/login",
            }),
        })
        .collect();
    Json(serde_json::json!({ "providers": doors }))
}

/// POST `/v1/auth/oidc/{provider}/start` — mint an attempt and answer where to send the browser.
///
/// The answer carries the attempt's `binding`, which the caller (the web server) keeps in the
/// starting browser's cookie: [`finish`] will not spend the attempt without it.
///
/// # Errors
/// `404` for a door this deployment does not offer; `502` when the issuer's discovery fails; `503`
/// without a database.
pub async fn start(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let door = state.sign_in.oidc(&slug).cloned().ok_or_else(not_found)?;
    let endpoints = door
        .endpoints()
        .await
        .map_err(|error| issuer_failed(&door, "discovery", &error))?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut tx = pool.begin().await.map_err(service_unavailable)?;
    let attempt = begin_oidc_login(&mut tx, door.door.id(), OffsetDateTime::now_utc())
        .await
        .map_err(service_unavailable)?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok(Json(serde_json::json!({
        "authorize_url": authorize_url(endpoints, &door.provider, &attempt.state, &attempt.code_verifier),
        "binding": attempt.binding,
        "expires_at": attempt
            .expires_at
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default(),
    })))
}

/// A callback, as the web server posts it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FinishBody {
    /// The `state` from the callback URL.
    pub state: String,
    /// The `code` from the callback URL.
    pub code: String,
    /// The binding from the starting browser's cookie.
    pub binding: String,
}

/// The longest value any of the three fields may be. Ours are 64 hex characters; issuers' codes
/// are a few hundred at most. A longer one is not a sign-in, and is refused before any work.
const MAX_FIELD: usize = 2048;

/// POST `/v1/auth/oidc/{provider}/finish` — redeem a callback for a session.
///
/// # Errors
/// `404` for a door this deployment does not offer; `401` for an attempt that is unknown, expired,
/// spent, minted for another door or presented without its binding, and for a code the issuer
/// refuses; `403` when the issuer has not verified an address and the person is new here; `409` when
/// the address already belongs to an account this Ever ID is not bound to (it signs in with its own
/// door), or the account cannot hold a session; `502` when the issuer cannot be used or answers
/// with a client error that is ours to fix (`invalid_client`); `503` without a database.
pub async fn finish(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Json(body): Json<FinishBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let door = state.sign_in.oidc(&slug).cloned().ok_or_else(not_found)?;
    let expired = || {
        (
            StatusCode::UNAUTHORIZED,
            "this sign-in has expired or was already used. Start again".to_owned(),
        )
    };
    if [&body.state, &body.code, &body.binding]
        .iter()
        .any(|field| field.is_empty() || field.len() > MAX_FIELD)
    {
        return Err(expired());
    }
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let now = OffsetDateTime::now_utc();

    // Spent and COMMITTED before the issuer is called: single use has to mean single use even
    // when the exchange below fails, or a failed callback would leave a redeemable attempt behind.
    // Two short transactions, and no pooled connection held across the issuer's three calls (up to
    // ten seconds each): a slow issuer must slow sign-in, not starve every other route of the pool.
    let verifier = {
        let mut tx = pool.begin().await.map_err(service_unavailable)?;
        let verifier = consume_oidc_login(&mut tx, door.door.id(), &body.state, &body.binding, now)
            .await
            .map_err(service_unavailable)?;
        tx.commit().await.map_err(service_unavailable)?;
        verifier.ok_or_else(expired)?
    };

    let endpoints = door
        .endpoints()
        .await
        .map_err(|error| issuer_failed(&door, "discovery", &error))?;
    let tokens = door
        .client
        .exchange_code(endpoints, &door.provider, &body.code, &verifier)
        .await
        .map_err(|error| issuer_failed(&door, "token", &error))?;
    let profile = door
        .client
        .userinfo(endpoints, &tokens)
        .await
        .map_err(|error| issuer_failed(&door, "userinfo", &error))?;

    let mut tx = pool.begin().await.map_err(service_unavailable)?;
    let outcome = sign_in_with_identity(
        &mut tx,
        ExternalIdentity {
            provider: door.door.id(),
            subject: &profile.sub,
            email: profile.email.as_deref(),
            email_verified: profile.email_verified,
        },
        now,
    )
    .await
    .map_err(|error| identity_unusable(&door, error))?;
    let account = outcome.map_err(|refusal| identity_refused(&door, &refusal))?;
    let session = create_session(&mut tx, &account.id, now)
        .await
        .map_err(|error| match error {
            // A workspace-owned seller account (spec 034): it has no login, by design. 409, not
            // 403: the web reads 403 as "verify your address at the issuer", which is not the fix.
            ever_now_core::EverNowError::Invalid(message) => (StatusCode::CONFLICT, message),
            other => service_unavailable(other),
        })?;
    tx.commit().await.map_err(service_unavailable)?;
    tracing::info!(provider = door.door.id(), "signed in through the issuer");
    Ok(Json(serde_json::json!({
        "session_token": session.raw,
        "expires_at": session
            .expires_at
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default(),
        "account": { "id": account.id, "email": account.email, "handle": account.handle },
        "method": door.door.id(),
    })))
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        reason = "assertions in tests are the point"
    )]

    use std::collections::HashMap;

    use super::{Door, SignIn};

    const WEB: &str = "https://now-dev.ever.co";

    fn config(pairs: &[(&str, &str)]) -> Result<SignIn, String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        SignIn::from_config(|name| map.get(name).cloned(), WEB)
    }

    const CLIENT: [(&str, &str); 3] = [
        ("EVER_NOW_EVER_ID_ISSUER", "https://auth-stage.ever.co"),
        ("EVER_NOW_EVER_ID_CLIENT_ID", "402779997120562562"),
        ("EVER_NOW_EVER_ID_CLIENT_SECRET", "not-a-real-secret"),
    ];

    fn with(extra: &[(&'static str, &'static str)]) -> Vec<(&'static str, &'static str)> {
        CLIENT
            .iter()
            .copied()
            .chain(extra.iter().copied())
            .collect()
    }

    #[test]
    fn unset_is_todays_behaviour_the_magic_link_alone() {
        let sign_in = config(&[]).unwrap();
        assert_eq!(sign_in.offered(), &[Door::Email]);
        assert!(sign_in.offers_email());
        assert!(sign_in.ever_id().is_none());
    }

    #[test]
    fn unset_with_a_client_offers_both_ever_id_first() {
        let sign_in = config(&CLIENT).unwrap();
        assert_eq!(sign_in.offered(), &[Door::EverId, Door::Email]);
        let door = sign_in.ever_id().unwrap();
        assert_eq!(door.issuer(), "https://auth-stage.ever.co");
        assert_eq!(door.client_id(), "402779997120562562");
        assert_eq!(
            door.redirect_uri(),
            "https://now-dev.ever.co/login/ever-id/callback"
        );
        assert!(
            !format!("{sign_in:?}").contains("not-a-real-secret"),
            "the secret never prints"
        );
    }

    #[test]
    fn the_switch_orders_and_restricts_the_doors() {
        let both = config(&with(&[(
            "EVER_NOW_SIGN_IN_PROVIDERS",
            " email , ever_id ",
        )]))
        .unwrap();
        assert_eq!(both.offered(), &[Door::Email, Door::EverId]);

        let ever_id_only = config(&with(&[("EVER_NOW_SIGN_IN_PROVIDERS", "ever_id")])).unwrap();
        assert_eq!(ever_id_only.offered(), &[Door::EverId]);
        assert!(!ever_id_only.offers_email());

        let email_only = config(&with(&[("EVER_NOW_SIGN_IN_PROVIDERS", "email")])).unwrap();
        assert_eq!(email_only.offered(), &[Door::Email]);
        assert!(
            email_only.ever_id().is_none(),
            "a configured client the switch leaves out is inert"
        );
    }

    #[test]
    fn a_bad_switch_or_half_a_client_refuses_to_boot() {
        for (pairs, needle) in [
            (
                with(&[("EVER_NOW_SIGN_IN_PROVIDERS", "ever_id,rauthy")]),
                "`rauthy`",
            ),
            (with(&[("EVER_NOW_SIGN_IN_PROVIDERS", "Email")]), "`Email`"),
            (
                with(&[("EVER_NOW_SIGN_IN_PROVIDERS", "email,email")]),
                "twice",
            ),
            (
                with(&[("EVER_NOW_SIGN_IN_PROVIDERS", " , ")]),
                "names no door",
            ),
            (
                vec![("EVER_NOW_SIGN_IN_PROVIDERS", "ever_id,email")],
                "are not set",
            ),
            (
                vec![("EVER_NOW_EVER_ID_CLIENT_ID", "402779997120562562")],
                "must be set together",
            ),
            (
                vec![("EVER_NOW_EVER_ID_CLIENT_SECRET", "s")],
                "must be set together",
            ),
            (
                vec![("EVER_NOW_EVER_ID_ISSUER", "https://auth.ever.co")],
                "is set but the Ever ID client is not",
            ),
            (
                vec![
                    ("EVER_NOW_EVER_ID_ISSUER", "http://auth.ever.co"),
                    ("EVER_NOW_EVER_ID_CLIENT_ID", "c"),
                    ("EVER_NOW_EVER_ID_CLIENT_SECRET", "s"),
                ],
                "https",
            ),
        ] {
            let error = config(&pairs).expect_err(needle);
            assert!(error.contains(needle), "{error} should mention {needle}");
            assert!(!error.contains("not-a-real-secret"), "{error}");
        }
    }

    #[test]
    fn the_issuer_defaults_to_production_ever_id() {
        let sign_in = config(&[
            ("EVER_NOW_EVER_ID_CLIENT_ID", "c"),
            ("EVER_NOW_EVER_ID_CLIENT_SECRET", "s"),
        ])
        .unwrap();
        assert_eq!(sign_in.ever_id().unwrap().issuer(), "https://auth.ever.co");
    }

    #[test]
    fn only_the_offered_slug_resolves() {
        let sign_in = config(&CLIENT).unwrap();
        assert!(sign_in.oidc("ever-id").is_some());
        assert!(sign_in.oidc("ever_id").is_none());
        assert!(sign_in.oidc("rauthy").is_none());
        assert!(SignIn::email_only().oidc("ever-id").is_none());
    }
}

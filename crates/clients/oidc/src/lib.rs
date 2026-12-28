// SPDX-License-Identifier: Apache-2.0
//! The outbound half of an OIDC relying party: discovery, the authorization URL, the
//! code exchange and the userinfo read (OIDC Core 1.0, RFC 6749, RFC 7636).
//!
//! # What the caller owns, and why it is not here
//!
//! This crate holds no state. The `state` value and the PKCE verifier are minted and stored by the
//! caller, because the guarantees that matter are about storage, not about HTTP: a state is
//! single-use, it expires, and it is bound to ONE provider so a code minted by one issuer can never
//! be redeemed at another's callback. Those are rows and an UPDATE in the identity crate, which is
//! where they can be enforced in the same transaction as the session they lead to.
//!
//! # The ID token is not read, and that is deliberate
//!
//! The profile comes from the userinfo endpoint, called with the access token the token endpoint
//! returned. That token reached us over TLS, from the issuer's own endpoint, in answer to a request
//! authenticated with the client secret and bound to this browser's PKCE verifier — which is the
//! back-channel case OIDC Core §3.1.3.7 allows to rely on TLS rather than a signature. Verifying
//! the ID token too would add a JOSE stack (Ever ID signs with ES256, and the algorithm set differs
//! between issuers) for no claim that userinfo does not already answer with the same authority.
//!
//! # Failure has three shapes
//!
//! [`Error::Refused`] is the issuer saying no (an expired or reused code, a revoked token);
//! [`Error::Unavailable`] is the issuer not answering usefully (network, timeout, 5xx, an oversized
//! or unparseable body); [`Error::Untrusted`] is an answer this relying party will not act on (a
//! discovery document for a different issuer, a plain-HTTP endpoint behind an HTTPS issuer, a
//! profile without a subject). None of them carries a token, a code or the secret.

use core::fmt;
use std::time::Duration;

use base64::Engine as _;
use sha2::{Digest as _, Sha256};
use url::Url;

/// The most bytes any issuer answer may carry. Discovery documents are a few kilobytes, token and
/// userinfo replies far less; a reply larger than this is a misbehaving or hostile endpoint, and
/// reading it whole would let it choose how much memory this process spends.
pub const MAX_BODY_BYTES: usize = 64 * 1024;

/// The whole budget for one issuer call. A sign-in waits on it, so it is short.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// The connect budget inside [`REQUEST_TIMEOUT`].
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// The scopes every sign-in asks for: the subject, the address and the name, and nothing that
/// outlives the sign-in (no `offline_access`: there is no refresh token to keep).
pub const SCOPES: &str = "openid email profile";

/// Why an issuer call did not produce what was asked for.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The issuer answered and said no: an expired, reused or foreign code, or a revoked token.
    #[error("the issuer refused: {0}")]
    Refused(String),
    /// The issuer did not answer usefully: unreachable, slow, a 5xx, an oversized or unparseable
    /// body.
    #[error("the issuer is unavailable: {0}")]
    Unavailable(String),
    /// The issuer answered with something this relying party will not act on.
    #[error("the issuer's answer is not acceptable: {0}")]
    Untrusted(String),
    /// The configuration is not a usable relying party.
    #[error("invalid OIDC configuration: {0}")]
    Config(String),
}

/// One registered client at one issuer.
#[derive(Clone)]
pub struct Provider {
    issuer: String,
    client_id: String,
    client_secret: String,
    redirect_uri: String,
}

impl fmt::Debug for Provider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The secret is the one field that must never reach a log line, including a `{:?}` of a
        // whole state struct written in a hurry.
        f.debug_struct("Provider")
            .field("issuer", &self.issuer)
            .field("client_id", &self.client_id)
            .field("client_secret", &"<redacted>")
            .field("redirect_uri", &self.redirect_uri)
            .finish()
    }
}

impl Provider {
    /// A client registration, validated.
    ///
    /// The issuer must be an absolute `https` URL with no query or fragment, or plain `http` on a
    /// loopback host (local development and tests). A trailing slash is dropped, so the value
    /// compares equal to the `issuer` an issuer publishes either way. The redirect URI must be an
    /// absolute `http(s)` URL, and it is sent verbatim on both legs of the flow.
    ///
    /// # Errors
    /// [`Error::Config`] naming the field that is not usable.
    pub fn new(
        issuer: &str,
        client_id: &str,
        client_secret: &str,
        redirect_uri: &str,
    ) -> Result<Self, Error> {
        let issuer = normalise_issuer(issuer)?;
        if client_id.trim().is_empty() {
            return Err(Error::Config("the client id is empty".to_owned()));
        }
        if client_secret.is_empty() {
            return Err(Error::Config("the client secret is empty".to_owned()));
        }
        let redirect = Url::parse(redirect_uri)
            .map_err(|_| Error::Config("the redirect URI is not an absolute URL".to_owned()))?;
        if !matches!(redirect.scheme(), "https" | "http") || redirect.fragment().is_some() {
            return Err(Error::Config(
                "the redirect URI must be http(s) without a fragment".to_owned(),
            ));
        }
        Ok(Self {
            issuer,
            client_id: client_id.trim().to_owned(),
            client_secret: client_secret.to_owned(),
            redirect_uri: redirect_uri.to_owned(),
        })
    }

    /// The issuer, normalised (no trailing slash).
    #[must_use]
    pub fn issuer(&self) -> &str {
        &self.issuer
    }

    /// The client id (public: it is in every authorization URL).
    #[must_use]
    pub fn client_id(&self) -> &str {
        &self.client_id
    }

    /// The registered redirect URI.
    #[must_use]
    pub fn redirect_uri(&self) -> &str {
        &self.redirect_uri
    }
}

/// An issuer URL as a relying party may trust it: `https`, or `http` on loopback only.
fn normalise_issuer(raw: &str) -> Result<String, Error> {
    let trimmed = raw.trim().trim_end_matches('/');
    let url = Url::parse(trimmed)
        .map_err(|_| Error::Config("the issuer is not an absolute URL".to_owned()))?;
    if url.query().is_some() || url.fragment().is_some() || !url.username().is_empty() {
        return Err(Error::Config(
            "the issuer must not carry a query, a fragment or credentials".to_owned(),
        ));
    }
    match url.scheme() {
        "https" => {}
        "http" if is_loopback(&url) => {}
        _ => {
            return Err(Error::Config(
                "the issuer must be https (plain http only on loopback)".to_owned(),
            ));
        }
    }
    // The parsed form, so `https://Auth.ever.co/` and `https://auth.ever.co` are one issuer: the
    // discovery check below compares strings, and a configured spelling that differs only in case
    // would otherwise boot and then refuse every sign-in.
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// The three endpoints a code-flow sign-in uses, from the issuer's discovery document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    /// Where the browser is sent to sign in.
    pub authorization: Url,
    /// Where the code is exchanged, server to server.
    pub token: Url,
    /// Where the profile is read with the access token.
    pub userinfo: Url,
}

/// The token endpoint's answer, as far as a sign-in needs it.
pub struct Tokens {
    access_token: String,
}

impl fmt::Debug for Tokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tokens")
            .field("access_token", &"<redacted>")
            .finish()
    }
}

/// The profile a sign-in binds, as the issuer's userinfo endpoint states it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserInfo {
    /// The issuer's stable identifier for this person. Unique per issuer, never reassigned.
    pub sub: String,
    /// The address, when the issuer released it.
    pub email: Option<String>,
    /// Whether the issuer has proven the address. Absent is `false`: an unproven address must not
    /// be able to reach an account that a proven one owns.
    pub email_verified: bool,
    /// The display name, when released.
    pub name: Option<String>,
}

/// The PKCE S256 challenge for a verifier (RFC 7636 §4.2): `BASE64URL(SHA-256(verifier))`,
/// unpadded.
#[must_use]
pub fn pkce_challenge(verifier: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// The URL that starts a sign-in: authorization code flow, PKCE S256, the caller's `state`.
///
/// Parameters are appended to whatever query the issuer's endpoint already carries, so an issuer
/// that publishes a routed endpoint keeps its own parameters.
#[must_use]
pub fn authorize_url(
    endpoints: &Endpoints,
    provider: &Provider,
    state: &str,
    verifier: &str,
) -> String {
    let mut url = endpoints.authorization.clone();
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &provider.client_id)
        .append_pair("redirect_uri", &provider.redirect_uri)
        .append_pair("scope", SCOPES)
        .append_pair("state", state)
        .append_pair("code_challenge", &pkce_challenge(verifier))
        .append_pair("code_challenge_method", "S256");
    url.into()
}

/// `client_secret_basic` (RFC 6749 §2.3.1): each half is form-urlencoded BEFORE the base64, which
/// is the step most hand-rolled clients skip and the one that breaks on the first secret with a
/// `:` or a `+` in it.
fn basic_credentials(provider: &Provider) -> String {
    let encode =
        |value: &str| url::form_urlencoded::byte_serialize(value.as_bytes()).collect::<String>();
    let pair = format!(
        "{}:{}",
        encode(&provider.client_id),
        encode(&provider.client_secret)
    );
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(pair)
    )
}

/// An HTTP client for issuer calls: no redirects followed, short timeouts, bounded bodies.
#[derive(Debug, Clone)]
pub struct Client {
    http: reqwest::Client,
}

impl Client {
    /// Builds the client.
    ///
    /// Redirects are NOT followed. A token endpoint that answers 3xx is broken or impersonated,
    /// and following it would carry the client secret and the code to wherever it pointed.
    ///
    /// # Errors
    /// [`Error::Config`] when the TLS stack cannot be initialised.
    pub fn new() -> Result<Self, Error> {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(REQUEST_TIMEOUT)
            .connect_timeout(CONNECT_TIMEOUT)
            .build()
            .map_err(|error| Error::Config(error.without_url().to_string()))?;
        Ok(Self { http })
    }

    /// Reads and checks the issuer's discovery document.
    ///
    /// The document's `issuer` must equal the configured issuer exactly (OIDC Discovery §4.3) — a
    /// mismatch is the signature of a proxy, a typo pointing at a different tenant, or a spoof, and
    /// a relying party that carried on would hand codes to the wrong authority. Every endpoint must
    /// be `https` unless the issuer itself is loopback `http`, and an issuer that publishes its
    /// PKCE methods must include `S256`.
    ///
    /// # Errors
    /// [`Error::Unavailable`] when the document cannot be fetched or parsed; [`Error::Untrusted`]
    /// when it describes a different issuer or an endpoint this relying party will not call.
    pub async fn discover(&self, provider: &Provider) -> Result<Endpoints, Error> {
        let url = format!("{}/.well-known/openid-configuration", provider.issuer);
        let response = self
            .http
            .get(&url)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(unavailable)?;
        let status = response.status();
        if !status.is_success() {
            return Err(Error::Unavailable(format!(
                "discovery answered {}",
                status.as_u16()
            )));
        }
        let body = read_capped(response).await?;
        let document: serde_json::Value = serde_json::from_slice(&body)
            .map_err(|_| Error::Unavailable("discovery is not JSON".to_owned()))?;
        endpoints_from_document(provider, &document)
    }

    /// Exchanges an authorization code for tokens: `client_secret_basic`, the PKCE verifier, and
    /// the same redirect URI the authorization request named.
    ///
    /// # Errors
    /// [`Error::Refused`] with the OAuth error code `invalid_grant` when the issuer refuses the code
    /// or its verifier (the person starts again); [`Error::Config`] for any other client error —
    /// `invalid_client` is a wrong or rotated secret, ours to fix, and no amount of starting again
    /// helps; [`Error::Unavailable`] for transport failures and 5xx; [`Error::Untrusted`] for a token
    /// type other than Bearer.
    pub async fn exchange_code(
        &self,
        endpoints: &Endpoints,
        provider: &Provider,
        code: &str,
        verifier: &str,
    ) -> Result<Tokens, Error> {
        let body: String = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("grant_type", "authorization_code")
            .append_pair("code", code)
            .append_pair("redirect_uri", &provider.redirect_uri)
            .append_pair("code_verifier", verifier)
            .finish();
        let response = self
            .http
            .post(endpoints.token.clone())
            .header(reqwest::header::AUTHORIZATION, basic_credentials(provider))
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .header(reqwest::header::ACCEPT, "application/json")
            .body(body)
            .send()
            .await
            .map_err(unavailable)?;
        let status = response.status();
        let bytes = read_capped(response).await?;
        if status.is_client_error() {
            let code = oauth_error_code(&bytes, status);
            return Err(if code == "invalid_grant" {
                Error::Refused(code)
            } else {
                Error::Config(format!("the token endpoint refused this client: {code}"))
            });
        }
        if !status.is_success() {
            return Err(Error::Unavailable(format!(
                "the token endpoint answered {}",
                status.as_u16()
            )));
        }
        let reply: serde_json::Value = serde_json::from_slice(&bytes)
            .map_err(|_| Error::Unavailable("the token reply is not JSON".to_owned()))?;
        let access_token = reply
            .get("access_token")
            .and_then(serde_json::Value::as_str)
            .filter(|token| !token.is_empty())
            .ok_or_else(|| Error::Untrusted("the token reply has no access token".to_owned()))?;
        let token_type = reply
            .get("token_type")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        if !token_type.eq_ignore_ascii_case("bearer") {
            return Err(Error::Untrusted(
                "the token reply is not a Bearer token".to_owned(),
            ));
        }
        Ok(Tokens {
            access_token: access_token.to_owned(),
        })
    }

    /// Reads the signed-in person's profile with the access token.
    ///
    /// # Errors
    /// [`Error::Refused`] when the issuer rejects the token; [`Error::Unavailable`] for transport
    /// failures, 5xx and a body that is not a JSON object; [`Error::Untrusted`] for a profile
    /// without a subject.
    pub async fn userinfo(
        &self,
        endpoints: &Endpoints,
        tokens: &Tokens,
    ) -> Result<UserInfo, Error> {
        let response = self
            .http
            .get(endpoints.userinfo.clone())
            .bearer_auth(&tokens.access_token)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(unavailable)?;
        let status = response.status();
        let bytes = read_capped(response).await?;
        if status.is_client_error() {
            return Err(Error::Refused(format!(
                "userinfo answered {}",
                status.as_u16()
            )));
        }
        if !status.is_success() {
            return Err(Error::Unavailable(format!(
                "userinfo answered {}",
                status.as_u16()
            )));
        }
        let profile: serde_json::Value = serde_json::from_slice(&bytes)
            .map_err(|_| Error::Unavailable("the userinfo reply is not JSON".to_owned()))?;
        userinfo_from_claims(&profile)
    }
}

/// The endpoints a discovery document names, checked against the configured issuer.
///
/// # Errors
/// See [`Client::discover`].
pub fn endpoints_from_document(
    provider: &Provider,
    document: &serde_json::Value,
) -> Result<Endpoints, Error> {
    let published = document
        .get("issuer")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let normalised = Url::parse(published)
        .map(|url| url.as_str().trim_end_matches('/').to_owned())
        .unwrap_or_default();
    if normalised != provider.issuer {
        return Err(Error::Untrusted(format!(
            "discovery names issuer `{published}`, not the configured `{}`",
            provider.issuer
        )));
    }
    if let Some(methods) = document
        .get("code_challenge_methods_supported")
        .and_then(serde_json::Value::as_array)
        && !methods.iter().any(|method| method.as_str() == Some("S256"))
    {
        return Err(Error::Untrusted(
            "the issuer does not support PKCE S256".to_owned(),
        ));
    }
    let plain_http_allowed = provider.issuer.starts_with("http://");
    let endpoint = |name: &str| -> Result<Url, Error> {
        let raw = document
            .get(name)
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| Error::Untrusted(format!("discovery has no `{name}`")))?;
        let url = Url::parse(raw)
            .map_err(|_| Error::Untrusted(format!("`{name}` is not an absolute URL")))?;
        match url.scheme() {
            "https" => Ok(url),
            // A loopback issuer (development, the tests) may name loopback endpoints, never a
            // plain-http host elsewhere.
            "http" if plain_http_allowed && is_loopback(&url) => Ok(url),
            _ => Err(Error::Untrusted(format!("`{name}` is not https"))),
        }
    };
    Ok(Endpoints {
        authorization: endpoint("authorization_endpoint")?,
        token: endpoint("token_endpoint")?,
        userinfo: endpoint("userinfo_endpoint")?,
    })
}

/// The profile a userinfo object states.
///
/// `email_verified` is accepted as a JSON boolean or as the strings `"true"`/`"false"`, which some
/// issuers send; anything else, or nothing, is `false`.
///
/// # Errors
/// [`Error::Unavailable`] for a non-object; [`Error::Untrusted`] for a missing or empty `sub`.
pub fn userinfo_from_claims(profile: &serde_json::Value) -> Result<UserInfo, Error> {
    let object = profile
        .as_object()
        .ok_or_else(|| Error::Unavailable("the userinfo reply is not an object".to_owned()))?;
    let text = |name: &str| {
        object
            .get(name)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    let sub =
        text("sub").ok_or_else(|| Error::Untrusted("the profile has no subject".to_owned()))?;
    let email_verified = match object.get("email_verified") {
        Some(serde_json::Value::Bool(verified)) => *verified,
        Some(serde_json::Value::String(verified)) => verified.eq_ignore_ascii_case("true"),
        _ => false,
    };
    Ok(UserInfo {
        sub,
        email: text("email"),
        email_verified,
        name: text("name"),
    })
}

/// The OAuth `error` code from a refusal body (RFC 6749 §5.2), or the status when there is none.
/// The description is dropped on purpose: it is free text from the issuer and may echo the code.
fn oauth_error_code(body: &[u8], status: reqwest::StatusCode) -> String {
    serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|reply| {
            reply
                .get("error")
                .and_then(serde_json::Value::as_str)
                .filter(|code| {
                    !code.is_empty()
                        && code
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                })
                .map(str::to_owned)
        })
        .unwrap_or_else(|| format!("the token endpoint answered {}", status.as_u16()))
}

fn unavailable(error: reqwest::Error) -> Error {
    // `without_url`: the error must not carry a URL into a log, even though none of the URLs this
    // crate calls holds a secret today.
    Error::Unavailable(error.without_url().to_string())
}

/// The body, refused past [`MAX_BODY_BYTES`] whether or not the issuer declared a length.
async fn read_capped(mut response: reqwest::Response) -> Result<Vec<u8>, Error> {
    let too_big = || Error::Unavailable(format!("the reply is over {MAX_BODY_BYTES} bytes"));
    if response
        .content_length()
        .is_some_and(|length| length > MAX_BODY_BYTES as u64)
    {
        return Err(too_big());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(unavailable)? {
        if body.len() + chunk.len() > MAX_BODY_BYTES {
            return Err(too_big());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        reason = "assertions in tests are the point"
    )]

    use super::{
        Endpoints, Error, Provider, authorize_url, basic_credentials, endpoints_from_document,
        pkce_challenge, userinfo_from_claims,
    };
    use base64::Engine as _;
    use serde_json::json;

    fn provider() -> Provider {
        Provider::new(
            "https://auth-stage.ever.co/",
            "402779997120562562",
            "s3cr:t+/=",
            "https://now-dev.ever.co/login/ever-id/callback",
        )
        .unwrap()
    }

    #[test]
    fn the_pkce_challenge_matches_rfc_7636_appendix_b() {
        assert_eq!(
            pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn the_issuer_is_normalised_and_must_be_https_off_loopback() {
        assert_eq!(provider().issuer(), "https://auth-stage.ever.co");
        assert!(Provider::new("http://127.0.0.1:9000", "c", "s", "http://127.0.0.1/cb").is_ok());
        assert!(Provider::new("http://localhost:9000/", "c", "s", "http://localhost/cb").is_ok());
        for bad in [
            "http://auth.ever.co",
            "auth.ever.co",
            "https://auth.ever.co?tenant=1",
            "https://user@auth.ever.co",
            "ftp://auth.ever.co",
        ] {
            assert!(
                matches!(
                    Provider::new(bad, "c", "s", "https://x.test/cb"),
                    Err(Error::Config(_))
                ),
                "{bad} must be refused"
            );
        }
        assert!(Provider::new("https://auth.ever.co", " ", "s", "https://x.test/cb").is_err());
        assert!(Provider::new("https://auth.ever.co", "c", "", "https://x.test/cb").is_err());
        assert!(Provider::new("https://auth.ever.co", "c", "s", "/relative").is_err());
    }

    #[test]
    fn the_secret_never_reaches_debug_output() {
        let rendered = format!("{:?}", provider());
        assert!(!rendered.contains("s3cr"), "{rendered}");
        assert!(rendered.contains("<redacted>"));
    }

    #[test]
    fn basic_credentials_form_encode_each_half_before_base64() {
        let header = basic_credentials(&provider());
        let encoded = header.strip_prefix("Basic ").unwrap();
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .unwrap();
        assert_eq!(
            String::from_utf8(decoded).unwrap(),
            "402779997120562562:s3cr%3At%2B%2F%3D"
        );
    }

    #[test]
    fn the_authorize_url_asks_for_code_with_pkce_s256_and_the_callers_state() {
        let endpoints = Endpoints {
            authorization: "https://auth-stage.ever.co/oauth/v2/authorize?ui=v2"
                .parse()
                .unwrap(),
            token: "https://auth-stage.ever.co/oauth/v2/token".parse().unwrap(),
            userinfo: "https://auth-stage.ever.co/oidc/v1/userinfo"
                .parse()
                .unwrap(),
        };
        let url: url::Url = authorize_url(&endpoints, &provider(), "st4te", "v3rifier")
            .parse()
            .unwrap();
        let pairs: std::collections::BTreeMap<String, String> =
            url.query_pairs().into_owned().collect();
        assert_eq!(pairs["ui"], "v2", "the issuer's own parameters survive");
        assert_eq!(pairs["response_type"], "code");
        assert_eq!(pairs["client_id"], "402779997120562562");
        assert_eq!(
            pairs["redirect_uri"],
            "https://now-dev.ever.co/login/ever-id/callback"
        );
        assert_eq!(pairs["scope"], "openid email profile");
        assert_eq!(pairs["state"], "st4te");
        assert_eq!(pairs["code_challenge"], pkce_challenge("v3rifier"));
        assert_eq!(pairs["code_challenge_method"], "S256");
        assert!(
            !url.as_str().contains("v3rifier"),
            "the verifier never leaves the server"
        );
        assert!(!url.as_str().contains("s3cr"), "nor does the secret");
    }

    fn document(issuer: &str) -> serde_json::Value {
        json!({
            "issuer": issuer,
            "authorization_endpoint": "https://auth-stage.ever.co/oauth/v2/authorize",
            "token_endpoint": "https://auth-stage.ever.co/oauth/v2/token",
            "userinfo_endpoint": "https://auth-stage.ever.co/oidc/v1/userinfo",
            "code_challenge_methods_supported": ["S256"],
        })
    }

    #[test]
    fn discovery_must_name_the_configured_issuer() {
        assert!(
            endpoints_from_document(&provider(), &document("https://auth-stage.ever.co")).is_ok()
        );
        assert!(
            endpoints_from_document(&provider(), &document("https://auth-stage.ever.co/")).is_ok()
        );
        assert!(matches!(
            endpoints_from_document(&provider(), &document("https://auth.ever.co")),
            Err(Error::Untrusted(_))
        ));
    }

    #[test]
    fn discovery_refuses_plain_http_endpoints_and_a_missing_s256() {
        let mut doc = document("https://auth-stage.ever.co");
        doc["token_endpoint"] = json!("http://auth-stage.ever.co/oauth/v2/token");
        assert!(matches!(
            endpoints_from_document(&provider(), &doc),
            Err(Error::Untrusted(_))
        ));
        let mut doc = document("https://auth-stage.ever.co");
        doc["code_challenge_methods_supported"] = json!(["plain"]);
        assert!(matches!(
            endpoints_from_document(&provider(), &doc),
            Err(Error::Untrusted(_))
        ));
        let mut doc = document("https://auth-stage.ever.co");
        doc.as_object_mut().unwrap().remove("userinfo_endpoint");
        assert!(endpoints_from_document(&provider(), &doc).is_err());
    }

    #[test]
    fn a_profile_needs_a_subject_and_unproven_addresses_read_as_unverified() {
        let full = userinfo_from_claims(&json!({
            "sub": "402782982558975362",
            "email": "e2e@example.com",
            "email_verified": true,
            "name": "E2E",
        }))
        .unwrap();
        assert_eq!(full.sub, "402782982558975362");
        assert!(full.email_verified);
        assert_eq!(full.email.as_deref(), Some("e2e@example.com"));

        let stringly =
            userinfo_from_claims(&json!({"sub": "1", "email_verified": "true"})).unwrap();
        assert!(stringly.email_verified);
        let absent = userinfo_from_claims(&json!({"sub": "1", "email": "a@b.co"})).unwrap();
        assert!(!absent.email_verified, "absent is not verified");
        let odd = userinfo_from_claims(&json!({"sub": "1", "email_verified": 1})).unwrap();
        assert!(!odd.email_verified, "a number is not a verification");

        assert!(matches!(
            userinfo_from_claims(&json!({"email": "a@b.co"})),
            Err(Error::Untrusted(_))
        ));
        assert!(matches!(
            userinfo_from_claims(&json!({"sub": "  "})),
            Err(Error::Untrusted(_))
        ));
        assert!(matches!(
            userinfo_from_claims(&json!(["sub"])),
            Err(Error::Unavailable(_))
        ));
    }
}

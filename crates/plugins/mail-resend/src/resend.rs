// SPDX-License-Identifier: Apache-2.0
//! The provider over Resend's HTTP API — one endpoint, `POST /emails`.
//!
//! # The three things this module is careful about
//!
//! - **The key is never observable.** It lives in a newtype with a redacted `Debug`, goes into
//!   one header, and appears in no error. A `last_error` column that quoted a request would be a
//!   secret in the database.
//! - **A retry cannot become a second mail.** Every request carries an `Idempotency-Key` derived
//!   from the environment's scope and the `mail_outbox` row id, so the drain may re-ask after a
//!   crash between "Resend accepted" and "the row was marked sent", and Resend answers with the
//!   first mail's id instead of sending again. That promise has edges worth knowing: Resend keeps
//!   a key for 24 hours (every retry ladder here is far shorter; a re-arm after a day sends for
//!   real); the replay must be **byte-identical**, so `EVER_NOW_MAIL_FROM` must not change between
//!   two attempts at one row — a changed sender turns the replay into `409
//!   invalid_idempotent_request`, which gives the row up although the mail went out; and whether
//!   an original that failed **after** acceptance consumed the key is not documented. That last
//!   gap is the residual double-send window, and no client-side change closes it.
//! - **Failures are classified, not forwarded.** The drain never sees a status code; it sees
//!   [`DeliveryError::Retry`], [`DeliveryError::Permanent`] or [`DeliveryError::Halt`], and that
//!   classification is a pure function with its own tests, because "which codes are worth
//!   retrying" is exactly the kind of decision that is wrong in a way nobody notices until a
//!   backlog spins — or until a rotated key has quietly given up every queued login link.

use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use ever_now_notifier_api::{DeliveryError, DeliveryReceipt, MailDelivery, OutboundMail};
use ever_now_plugin_api::{PluginError, PluginResult};
use http_body_util::{BodyExt, Full};
use hyper::header::{AUTHORIZATION, CONTENT_TYPE, USER_AGENT};
use hyper_rustls::HttpsConnector;
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;

use crate::MANIFEST;
use crate::config::ResendConfig;

/// Where Resend lives. Not configurable through the environment on purpose: a mistyped endpoint
/// would send every login link, with the API key attached, to whoever answered.
pub const RESEND_ENDPOINT: &str = "https://api.resend.com";

/// Resend's documented default rate limit is two requests per second per team; sending any
/// faster converts a backlog into `429`s and a fifteen-second delay each.
///
/// This is pacing **per process**. `N` worker replicas drain at `N` times this rate against the
/// one team; the resulting `429`s are retried on the ladder rather than lost, but a deployment
/// that scales the worker out should widen this by the replica count.
pub const RESEND_PACING: Duration = Duration::from_millis(500);

/// The header Resend dedupes on.
pub const IDEMPOTENCY_HEADER: &str = "Idempotency-Key";

/// How long one send may take before it is called a failure and retried. Generous against a
/// healthy API (answers arrive in well under a second) because the only thing this distinguishes
/// is "slow" from "never" — and the drain holds a row lock for exactly this long at most.
const SEND_TIMEOUT: Duration = Duration::from_secs(15);

/// The most of a provider's error body that goes into `last_error`. Resend's are one line; a
/// proxy's HTML error page is not, and the column is for operators, not for archiving.
const ERROR_EXCERPT: usize = 300;

/// The API key, which `Debug` must not print and no error may carry.
struct Secret(String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

/// The Resend provider. Built once at the worker's composition root, shared as
/// `Arc<dyn MailDelivery>`.
pub struct ResendDelivery {
    client: Client<HttpsConnector<HttpConnector>, Full<Bytes>>,
    endpoint: String,
    secret: Secret,
    from: String,
    idempotency_scope: String,
    pacing: Duration,
}

impl std::fmt::Debug for ResendDelivery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResendDelivery")
            .field("endpoint", &self.endpoint)
            .field("from", &self.from)
            .field("idempotency_scope", &self.idempotency_scope)
            .field("secret", &self.secret)
            .finish_non_exhaustive()
    }
}

impl ResendDelivery {
    /// Builds the provider against the real Resend, resolving the key through `resolve_secret` —
    /// the variable's name goes in, the key comes out, and the key goes nowhere but the client.
    ///
    /// Injectable so tests can supply a key without touching the process environment.
    ///
    /// # Errors
    /// [`PluginError::Init`] naming the **variable** — never a value — when the key is unset or
    /// blank.
    pub fn from_parts(
        config: &ResendConfig,
        resolve_secret: impl Fn(&str) -> Option<String>,
    ) -> PluginResult<Self> {
        Self::with_endpoint(RESEND_ENDPOINT, config, resolve_secret, RESEND_PACING)
    }

    /// Builds the provider from the process environment — the production path.
    ///
    /// # Errors
    /// As [`ResendDelivery::from_parts`].
    pub fn from_env(config: &ResendConfig) -> PluginResult<Self> {
        Self::from_parts(config, |name| std::env::var(name).ok())
    }

    /// Builds the provider against an arbitrary endpoint — the seam the integration tests use to
    /// stand a fake Resend up on loopback. Plain `http://` is accepted only here, and the client
    /// is built `https_only` for anything else, so the production constructor cannot be talked
    /// into clear text by a URL.
    ///
    /// # Errors
    /// As [`ResendDelivery::from_parts`], plus a TLS configuration that cannot be built.
    pub fn with_endpoint(
        endpoint: &str,
        config: &ResendConfig,
        resolve_secret: impl Fn(&str) -> Option<String>,
        pacing: Duration,
    ) -> PluginResult<Self> {
        let secret = resolve_secret(&config.secret_key_env)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| {
                PluginError::init(
                    MANIFEST.id,
                    format!(
                        "EVER_NOW_MAIL_PROVIDER=resend but environment variable `{}` is not set; \
                         refusing to start a worker that would write login links and never send \
                         them",
                        config.secret_key_env
                    ),
                )
            })?;
        let tls = hyper_rustls::HttpsConnectorBuilder::new()
            .with_provider_and_webpki_roots(rustls::crypto::ring::default_provider())
            .map_err(|error| PluginError::init(MANIFEST.id, format!("tls: {error}")))?;
        let connector = if endpoint.starts_with("http://") {
            tls.https_or_http().enable_http1().build()
        } else {
            tls.https_only().enable_http1().build()
        };
        Ok(Self {
            client: Client::builder(TokioExecutor::new()).build(connector),
            endpoint: endpoint.trim_end_matches('/').to_owned(),
            secret: Secret(secret),
            from: config.from.clone(),
            idempotency_scope: config.idempotency_scope.clone(),
            pacing,
        })
    }

    /// The sender this provider stamps on every mail.
    #[must_use]
    pub fn sender(&self) -> &str {
        &self.from
    }

    async fn post(&self, mail: &OutboundMail) -> Result<DeliveryReceipt, DeliveryError> {
        let body = serde_json::to_vec(&SendRequest::for_mail(&self.from, mail))
            .map_err(|error| DeliveryError::Permanent(format!("cannot encode mail: {error}")))?;
        let request = hyper::Request::builder()
            .method(hyper::Method::POST)
            .uri(format!("{}/emails", self.endpoint))
            .header(AUTHORIZATION, format!("Bearer {}", self.secret.0))
            .header(CONTENT_TYPE, "application/json")
            .header(
                IDEMPOTENCY_HEADER,
                idempotency_key(&self.idempotency_scope, mail.id),
            )
            .header(
                USER_AGENT,
                concat!("ever-now-plugin-mail-resend/", env!("CARGO_PKG_VERSION")),
            )
            .body(Full::new(Bytes::from(body)))
            .map_err(|error| DeliveryError::Permanent(format!("cannot build request: {error}")))?;

        // A timeout is a retry, not a verdict: the request may well have landed, and the
        // idempotency key is what makes asking again safe.
        let response = tokio::time::timeout(SEND_TIMEOUT, self.client.request(request))
            .await
            .map_err(|_| {
                DeliveryError::Retry(format!("resend did not answer within {SEND_TIMEOUT:?}"))
            })?
            .map_err(|error| DeliveryError::Retry(format!("resend unreachable: {error}")))?;
        let status = response.status().as_u16();
        let bytes = response
            .into_body()
            .collect()
            .await
            .map_err(|error| DeliveryError::Retry(format!("resend response cut short: {error}")))?
            .to_bytes();
        classify(status, &bytes)
    }
}

#[async_trait]
impl MailDelivery for ResendDelivery {
    fn provider(&self) -> &'static str {
        "resend"
    }

    fn min_interval(&self) -> Duration {
        self.pacing
    }

    async fn send(&self, mail: &OutboundMail) -> Result<DeliveryReceipt, DeliveryError> {
        self.post(mail).await
    }
}

/// The idempotency key for one row: the environment's scope and the row id.
///
/// The row id alone is unique within one database; the scope is what keeps the three databases
/// sharing one Resend team apart (see [`crate::config::IDEMPOTENCY_SCOPE_ENV`]). There is no
/// unscoped form: a key without a scope is the collision the scope exists to prevent.
#[must_use]
pub fn idempotency_key(scope: &str, id: i64) -> String {
    format!("ever-now-{scope}-mail-outbox-{id}")
}

/// The request body, as Resend documents it. Plain text only: Ever Now's mails are a link and a
/// sentence, and an HTML body is a template system this product has not decided to have.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SendRequest<'a> {
    /// `From:`.
    pub from: &'a str,
    /// `To:` — Resend takes a list; an Ever Now mail has exactly one recipient.
    pub to: [&'a str; 1],
    /// The subject line.
    pub subject: &'a str,
    /// The plain-text body.
    pub text: &'a str,
    /// An HTML alternative. Never set today; the field exists so the shape test can prove that
    /// an absent alternative is absent from the wire rather than sent as `null`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub html: Option<&'a str>,
}

impl<'a> SendRequest<'a> {
    /// Shapes one queued mail for the wire.
    #[must_use]
    pub fn for_mail(from: &'a str, mail: &'a OutboundMail) -> Self {
        Self {
            from,
            to: [&mail.to],
            subject: &mail.subject,
            text: &mail.text,
            html: None,
        }
    }
}

/// Error names Resend answers with that are about the **caller** — the key or the account — and
/// never about the mail. A row that met one of these was not tried, and is not charged.
const CALLER_REFUSED: [&str; 5] = [
    "missing_api_key",
    "invalid_api_key",
    "restricted_api_key",
    "daily_quota_exceeded",
    "monthly_quota_exceeded",
];

/// Folds an HTTP answer into the contract's verdict.
///
/// - `2xx` is acceptance; the id is taken from the body when there is one.
/// - The **caller** being refused is a halt, whatever the status: a key Resend does not know or
///   does not allow (`missing_api_key`, `invalid_api_key`, `restricted_api_key`; any `401`), or
///   a spent daily or monthly quota. Nothing about the row is wrong, so the drain charges it no
///   attempt and holds the queue instead.
/// - `408`, `429` (a rate limit) and every `5xx` are the provider's problem and clear on their
///   own. So is `409 concurrent_idempotent_requests`: Resend still processing this very key from
///   a previous attempt, which is the crash-recovery path the key exists for — retried, the
///   replay answers with the first mail's id.
/// - Every other `4xx` is this request's problem — the address, the payload, or `409
///   invalid_idempotent_request` (this key already spent on a different payload) — and nothing
///   about waiting changes it.
///
/// # Errors
/// [`DeliveryError::Retry`], [`DeliveryError::Permanent`] or [`DeliveryError::Halt`] as
/// classified above.
pub fn classify(status: u16, body: &[u8]) -> Result<DeliveryReceipt, DeliveryError> {
    let name = error_name(body);
    match (status, name.as_deref()) {
        (200..=299, _) => Ok(DeliveryReceipt {
            provider_id: serde_json::from_slice::<serde_json::Value>(body)
                .ok()
                .and_then(|value| value.get("id")?.as_str().map(str::to_owned)),
        }),
        (401, _) => Err(DeliveryError::Halt(describe(status, body))),
        (_, Some(name)) if CALLER_REFUSED.contains(&name) => {
            Err(DeliveryError::Halt(describe(status, body)))
        }
        (409, Some("invalid_idempotent_request")) => {
            Err(DeliveryError::Permanent(describe(status, body)))
        }
        (408 | 409 | 429 | 500..=599, _) => Err(DeliveryError::Retry(describe(status, body))),
        _ => Err(DeliveryError::Permanent(describe(status, body))),
    }
}

/// Resend's error `name` (`invalid_api_key`, `validation_error`, …), when the body carries one.
fn error_name(body: &[u8]) -> Option<String> {
    serde_json::from_slice::<serde_json::Value>(body)
        .ok()?
        .get("name")?
        .as_str()
        .map(str::to_owned)
}

/// `resend answered 422: validation_error: Invalid to field` — the provider's own words, or an
/// excerpt of whatever else came back.
fn describe(status: u16, body: &[u8]) -> String {
    let detail = serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|value| {
            let message = value.get("message")?.as_str()?.to_owned();
            Some(
                match value.get("name").and_then(serde_json::Value::as_str) {
                    Some(name) => format!("{name}: {message}"),
                    None => message,
                },
            )
        })
        .unwrap_or_else(|| {
            let text = String::from_utf8_lossy(body);
            let excerpt: String = text.trim().chars().take(ERROR_EXCERPT).collect();
            if excerpt.is_empty() {
                "(empty body)".to_owned()
            } else {
                excerpt
            }
        });
    format!("resend answered {status}: {detail}")
}

#[cfg(test)]
mod tests {
    use ever_now_notifier_api::{DeliveryError, MailDelivery, OutboundMail};

    use super::{ResendDelivery, SendRequest, classify, idempotency_key};
    use crate::config::{MailConfig, ResendConfig};

    fn mail() -> OutboundMail {
        OutboundMail {
            id: 42,
            to: "buyer@example.test".to_owned(),
            subject: "Your Ever Now sign-in link".to_owned(),
            text: "Sign in: https://now.ever.co/login/verify?token=…\n".to_owned(),
        }
    }

    fn resend_error(status: u16, name: &str) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "statusCode": status, "name": name, "message": "details"
        }))
        .expect("json")
    }

    #[test]
    fn the_request_is_shaped_as_resend_documents_it() {
        let mail = mail();
        let request = SendRequest::for_mail("Ever Now <notify@now.ever.co>", &mail);
        let json = serde_json::to_value(&request).expect("serialisable");
        assert_eq!(
            json,
            serde_json::json!({
                "from": "Ever Now <notify@now.ever.co>",
                "to": ["buyer@example.test"],
                "subject": "Your Ever Now sign-in link",
                "text": "Sign in: https://now.ever.co/login/verify?token=…\n",
            })
        );
        assert!(
            json.get("html").is_none(),
            "an absent alternative must be absent, not null: {json}"
        );
        // Control for the absence above: the same shape WITH an alternative carries the key.
        let with_html = SendRequest {
            html: Some("<p>hi</p>"),
            ..request
        };
        let json = serde_json::to_value(&with_html).expect("serialisable");
        assert_eq!(json["html"], "<p>hi</p>");
    }

    #[test]
    fn the_idempotency_key_is_the_row_id_namespaced_by_scope() {
        assert_eq!(idempotency_key("prod", 42), "ever-now-prod-mail-outbox-42");
        assert_ne!(
            idempotency_key("stage", 42),
            idempotency_key("prod", 42),
            "two environments must never share a key for the same row id"
        );
        // Resend caps keys at 256 characters; the widest scope the config admits stays well under.
        let widest = idempotency_key(&"x".repeat(64), i64::MAX);
        assert!(widest.len() <= 256, "{}", widest.len());
    }

    #[test]
    fn acceptance_carries_the_provider_id_and_survives_an_unparsable_body() {
        let receipt = classify(200, br#"{"id":"49a3999c-0ce1-4ea6-ab68-afcd6dc2e794"}"#)
            .expect("2xx is acceptance");
        assert_eq!(
            receipt.provider_id.as_deref(),
            Some("49a3999c-0ce1-4ea6-ab68-afcd6dc2e794")
        );
        let receipt = classify(200, b"not json").expect("still acceptance");
        assert_eq!(receipt.provider_id, None);
    }

    #[test]
    fn provider_trouble_is_retried_and_request_trouble_is_not() {
        for (status, name) in [
            (500, "internal_server_error"),
            (502, "bad_gateway"),
            (503, "service_unavailable"),
            (429, "rate_limit_exceeded"),
            (408, "request_timeout"),
            // Resend is still working on THIS key from a previous attempt — a timed-out send
            // being re-asked. Resend's own words: "it is safe to retry this request later".
            (409, "concurrent_idempotent_requests"),
        ] {
            let error = classify(status, &resend_error(status, name)).expect_err("a failure");
            assert!(
                matches!(error, DeliveryError::Retry(_)),
                "{status} {name} must be retried, got {error:?}"
            );
            assert!(error.message().contains(name), "{error}");
        }
        for (status, name) in [
            (400, "validation_error"),
            // A `403` about the MAIL (the free tier's "only to your own address") is this row's
            // problem, unlike a `403 invalid_api_key` — see the halt test.
            (403, "validation_error"),
            (404, "not_found"),
            // This key was already spent on a different payload; asking again cannot help.
            (409, "invalid_idempotent_request"),
            (422, "validation_error"),
        ] {
            let error = classify(status, &resend_error(status, name)).expect_err("a failure");
            assert!(
                matches!(error, DeliveryError::Permanent(_)),
                "{status} {name} must NOT be retried, got {error:?}"
            );
            assert!(error.message().contains(name), "{error}");
        }
        // A non-JSON body is excerpted, not dropped: the operator gets the proxy's words.
        let error = classify(502, b"<html>upstream connect error</html>").expect_err("failure");
        assert!(
            error.message().contains("upstream connect error"),
            "{error}"
        );
        let error = classify(502, b"").expect_err("failure");
        assert!(error.message().contains("(empty body)"), "{error}");
        // A `409` whose body says nothing is a proxy's, not a verdict on the key: retried.
        let error = classify(409, b"conflict").expect_err("failure");
        assert!(matches!(error, DeliveryError::Retry(_)), "{error:?}");
    }

    /// A revoked key filed as "permanent" gave up every queued login link in one pass, one
    /// attempt each, with nothing wrong about any of them. The caller being refused is neither
    /// the row's fault nor something a backoff ladder fixes: it halts the pass.
    #[test]
    fn the_caller_being_refused_halts_rather_than_blaming_the_row() {
        for (status, name) in [
            (401, "missing_api_key"),
            (403, "invalid_api_key"),
            (401, "restricted_api_key"),
            (429, "daily_quota_exceeded"),
            (429, "monthly_quota_exceeded"),
        ] {
            let error = classify(status, &resend_error(status, name)).expect_err("a failure");
            assert!(
                matches!(error, DeliveryError::Halt(_)),
                "{status} {name} must halt the pass, got {error:?}"
            );
            assert!(error.message().contains(name), "{error}");
        }
        // A bare `401` — a proxy's, with no Resend body — is still about the credential.
        let error = classify(401, b"Unauthorized").expect_err("failure");
        assert!(matches!(error, DeliveryError::Halt(_)), "{error:?}");
        // Controls: the same statuses with a per-request name keep their per-row verdicts, so
        // the halts above are about the NAME and not the status.
        let error = classify(403, &resend_error(403, "validation_error")).expect_err("failure");
        assert!(matches!(error, DeliveryError::Permanent(_)), "{error:?}");
        let error = classify(429, &resend_error(429, "rate_limit_exceeded")).expect_err("failure");
        assert!(matches!(error, DeliveryError::Retry(_)), "{error:?}");
    }

    fn resend_config() -> ResendConfig {
        match MailConfig::from_parts(
            Some("resend"),
            Some("Ever Now <notify@now.ever.co>"),
            Some("test"),
        )
        .expect("valid")
        {
            MailConfig::Resend(config) => config,
            MailConfig::Off => unreachable!("provider was resend"),
        }
    }

    #[test]
    fn a_missing_key_refuses_to_build_naming_the_variable_and_never_a_value() {
        let error = ResendDelivery::from_parts(&resend_config(), |_| None)
            .expect_err("no key, no provider");
        let message = error.to_string();
        assert!(message.contains("RESEND_API_KEY"), "{message}");
        // Blank is unset: an empty export is the most common way a secret goes missing.
        let error = ResendDelivery::from_parts(&resend_config(), |_| Some("  ".to_owned()))
            .expect_err("blank is unset");
        assert!(error.to_string().contains("RESEND_API_KEY"));
    }

    #[test]
    fn the_key_is_redacted_from_debug_output() {
        let secret = "re_THIS_MUST_NOT_LEAK_anywhere";
        let provider = ResendDelivery::from_parts(&resend_config(), |_| Some(secret.to_owned()))
            .expect("builds with a key");
        let printed = format!("{provider:?}");
        assert!(!printed.contains(secret), "{printed}");
        assert!(printed.contains("<redacted>"), "{printed}");
        assert_eq!(provider.provider(), "resend");
        assert_eq!(provider.min_interval(), super::RESEND_PACING);
        assert_eq!(provider.sender(), "Ever Now <notify@now.ever.co>");
    }
}

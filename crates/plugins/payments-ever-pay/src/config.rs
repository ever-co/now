// SPDX-License-Identifier: Apache-2.0
//! The rail's configuration: where Ever Pay is, the key to call it with, the secret its webhooks
//! are signed with.
//!
//! | Variable | Required | What |
//! |---|---|---|
//! | `EVER_PAY_API_BASE` | yes, or `EVER_PAY_URL` | where THIS server calls Ever Pay — in the cluster, its service address (`http://ever-pay-server.example.svc:8790`), because the public host may sit behind an access gate |
//! | `EVER_PAY_URL` | no | Ever Pay's PUBLIC origin (`https://pay-app-dev.ever.co`), the one a browser may be told; defaults to the API base |
//! | `EVER_PAY_SECRET_KEY` | yes | an `sk_…` or restricted `rk_…` key; `_test_` or `_live_` |
//! | `EVER_PAY_WEBHOOK_SECRET` | for webhooks | the endpoint secret Ever Pay showed once |
//! | `EVER_PAY_LIVE_MODE_ACK` | for a live key | the literal `D81-counsel-signed` |
//!
//! The key is classified test/live by its prefix, and a live key boots only with the same typed
//! acknowledgement the Stripe rail asks for (D81: nothing takes real money until counsel signs). A
//! publishable `pk_…` key is refused by name: it cannot move money and would fail on the first
//! flow, far from the misconfiguration.

use ever_now_payments_api::RailMode;

/// The variable an operator acknowledges live mode in.
pub const LIVE_ACK_ENV: &str = "EVER_PAY_LIVE_MODE_ACK";
/// The one value that acknowledges it — the Stripe rail's literal, because it is the same gate.
pub const LIVE_ACK: &str = "D81-counsel-signed";

/// Why the configuration was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError(pub String);

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ConfigError {}

/// The rail's configuration.
#[derive(Clone)]
pub struct EverPayConfig {
    /// Where this server calls Ever Pay's API, without a trailing slash.
    pub url: String,
    /// Ever Pay's public origin — the only one a browser is ever told. The API base by default.
    pub public_url: String,
    secret_key: String,
    webhook_secret: Option<String>,
    /// Test or live, from the key.
    pub mode: RailMode,
}

impl std::fmt::Debug for EverPayConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EverPayConfig")
            .field("url", &self.url)
            .field("public_url", &self.public_url)
            .field("secret_key", &"<redacted>")
            .field(
                "webhook_secret",
                &self.webhook_secret.as_ref().map(|_| "<redacted>"),
            )
            .field("mode", &self.mode)
            .finish()
    }
}

fn is_http_origin(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

/// Classifies a secret key by its prefix, refusing anything that cannot move money.
///
/// # Errors
/// [`ConfigError`] for a publishable key or an unrecognised prefix — named by its prefix, never by
/// its value.
pub fn classify_key(key: &str) -> Result<RailMode, ConfigError> {
    let prefix: String = key.chars().take(8).collect();
    match prefix.as_str() {
        "sk_test_" | "rk_test_" => Ok(RailMode::Test),
        "sk_live_" | "rk_live_" => Ok(RailMode::Live),
        p if p.starts_with("pk_") => Err(ConfigError(
            "EVER_PAY_SECRET_KEY holds a publishable `pk_…` key, which cannot open a flow; use \
             an `sk_…` or restricted `rk_…` key"
                .to_owned(),
        )),
        _ => Err(ConfigError(
            "EVER_PAY_SECRET_KEY is not an Ever Pay secret key (expected `sk_test_…`, \
             `sk_live_…`, `rk_test_…` or `rk_live_…`)"
                .to_owned(),
        )),
    }
}

impl EverPayConfig {
    /// Builds the configuration from its parts.
    ///
    /// # Errors
    /// [`ConfigError`] for a missing URL, a key that cannot move money, or a live key without the
    /// acknowledgement.
    pub fn from_parts(
        url: Option<&str>,
        secret_key: Option<&str>,
        webhook_secret: Option<&str>,
        live_ack: Option<&str>,
    ) -> Result<Self, ConfigError> {
        let url = url
            .map(str::trim)
            .filter(|u| !u.is_empty())
            .ok_or_else(|| {
                ConfigError(
                    "EVER_NOW_RAIL=ever-pay needs EVER_PAY_API_BASE (or EVER_PAY_URL) — where this \
                     server calls Ever Pay's API"
                        .to_owned(),
                )
            })?;
        if !is_http_origin(url) {
            return Err(ConfigError(
                "EVER_PAY_API_BASE / EVER_PAY_URL must be an http(s) origin".to_owned(),
            ));
        }
        let secret_key = secret_key
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .ok_or_else(|| {
                ConfigError("EVER_NOW_RAIL=ever-pay needs EVER_PAY_SECRET_KEY".to_owned())
            })?;
        let mode = classify_key(secret_key)?;
        if mode == RailMode::Live && live_ack != Some(LIVE_ACK) {
            return Err(ConfigError(format!(
                "EVER_PAY_SECRET_KEY is a LIVE key but D81's counsel gate has not been \
                 acknowledged: set {LIVE_ACK_ENV}={LIVE_ACK} once counsel has signed the legal set"
            )));
        }
        if mode == RailMode::Live && !url.starts_with("https://") {
            return Err(ConfigError(
                "EVER_PAY_API_BASE / EVER_PAY_URL is plain http with a LIVE key: a live secret key \
                 travels only over https"
                    .to_owned(),
            ));
        }
        let url = url.trim_end_matches('/').to_owned();
        Ok(Self {
            public_url: url.clone(),
            url,
            secret_key: secret_key.to_owned(),
            webhook_secret: webhook_secret
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            mode,
        })
    }

    /// States Ever Pay's public origin, when the API base this server calls is not one a browser
    /// can reach (an in-cluster service address).
    ///
    /// # Errors
    /// [`ConfigError`] for a value that is not an http(s) origin.
    pub fn with_public_url(mut self, public_url: Option<&str>) -> Result<Self, ConfigError> {
        if let Some(public) = public_url.map(str::trim).filter(|u| !u.is_empty()) {
            if !is_http_origin(public) {
                return Err(ConfigError(
                    "EVER_PAY_URL must be an http(s) origin".to_owned(),
                ));
            }
            public
                .trim_end_matches('/')
                .clone_into(&mut self.public_url);
        }
        Ok(self)
    }

    /// Reads `EVER_PAY_API_BASE` (else `EVER_PAY_URL`) as the API base, `EVER_PAY_URL` as the
    /// public origin, `EVER_PAY_SECRET_KEY`, `EVER_PAY_WEBHOOK_SECRET` and `EVER_PAY_LIVE_MODE_ACK`.
    ///
    /// # Errors
    /// As [`Self::from_parts`].
    pub fn from_env() -> Result<Self, ConfigError> {
        let var = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
        let public = var("EVER_PAY_URL");
        let base = var("EVER_PAY_API_BASE").or_else(|| public.clone());
        Self::from_parts(
            base.as_deref(),
            var("EVER_PAY_SECRET_KEY").as_deref(),
            var("EVER_PAY_WEBHOOK_SECRET").as_deref(),
            var(LIVE_ACK_ENV).as_deref(),
        )?
        .with_public_url(public.as_deref())
    }

    /// The API key, for the client and nowhere else.
    #[must_use]
    pub fn secret_key(&self) -> &str {
        &self.secret_key
    }

    /// The webhook signing secret, when configured.
    #[must_use]
    pub fn webhook_secret(&self) -> Option<&str> {
        self.webhook_secret.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::{EverPayConfig, LIVE_ACK, classify_key};
    use ever_now_payments_api::RailMode;

    #[test]
    fn keys_are_classified_by_prefix_and_publishable_keys_refused() {
        assert_eq!(classify_key("sk_test_abc").unwrap(), RailMode::Test);
        assert_eq!(classify_key("rk_test_abc").unwrap(), RailMode::Test);
        assert_eq!(classify_key("sk_live_abc").unwrap(), RailMode::Live);
        let refused = classify_key("pk_test_abc").unwrap_err();
        assert!(refused.0.contains("publishable"));
        // The refusal names the prefix, never the value.
        assert!(!refused.0.contains("abc"));
        assert!(classify_key("whatever").is_err());
    }

    #[test]
    fn a_live_key_needs_the_typed_acknowledgement() {
        let url = Some("https://pay.example");
        let refused = EverPayConfig::from_parts(url, Some("sk_live_x"), None, None).unwrap_err();
        assert!(refused.0.contains("D81"));
        // The control: the same key with the literal boots.
        let config =
            EverPayConfig::from_parts(url, Some("sk_live_x"), None, Some(LIVE_ACK)).unwrap();
        assert_eq!(config.mode, RailMode::Live);
        // Never a live key over plain http.
        let refused = EverPayConfig::from_parts(
            Some("http://ever-pay-server.example.svc:8790"),
            Some("sk_live_x"),
            None,
            Some(LIVE_ACK),
        )
        .unwrap_err();
        assert!(refused.0.contains("https"), "{}", refused.0);
        assert!(
            !refused.0.contains("   "),
            "no swallowed line continuation: {}",
            refused.0
        );
    }

    #[test]
    fn the_secrets_never_reach_debug_output() {
        let config = EverPayConfig::from_parts(
            Some("http://127.0.0.1:8890/"),
            Some("sk_test_supersecret"),
            Some("whsec_alsosecret"),
            None,
        )
        .unwrap();
        let debug = format!("{config:?}");
        assert!(!debug.contains("supersecret"));
        assert!(!debug.contains("alsosecret"));
        assert_eq!(config.url, "http://127.0.0.1:8890");
        assert_eq!(config.webhook_secret(), Some("whsec_alsosecret"));
    }

    /// The in-cluster API base is never what a browser is told: the public origin is.
    #[test]
    fn the_api_base_and_the_public_origin_are_separate() {
        let config = EverPayConfig::from_parts(
            Some("http://ever-pay-server.example.svc:8790"),
            Some("sk_test_x"),
            None,
            None,
        )
        .unwrap();
        assert_eq!(
            config.public_url, config.url,
            "the base is the default public origin"
        );
        let config = config
            .with_public_url(Some("https://pay-app-dev.ever.co/"))
            .unwrap();
        assert_eq!(config.url, "http://ever-pay-server.example.svc:8790");
        assert_eq!(config.public_url, "https://pay-app-dev.ever.co");
        assert!(config.with_public_url(Some("pay-app-dev.ever.co")).is_err());
    }

    #[test]
    fn a_missing_url_or_key_refuses_by_name() {
        let error = EverPayConfig::from_parts(None, Some("sk_test_x"), None, None).unwrap_err();
        assert!(error.0.contains("EVER_PAY_API_BASE"));
        let error = EverPayConfig::from_parts(Some("https://p"), None, None, None).unwrap_err();
        assert!(error.0.contains("EVER_PAY_SECRET_KEY"));
    }
}

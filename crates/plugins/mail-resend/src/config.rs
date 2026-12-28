// SPDX-License-Identifier: Apache-2.0
//! Operator configuration, read from the environment at the worker's composition root.
//!
//! Two rules, both inherited from the Stripe plugin's config:
//!
//! - **Configuration carries the NAME of the variable holding the secret, never the secret.** The
//!   API key is read once, at init, through [`ResendConfig::secret_key_env`]; it is never logged,
//!   never in an error, never in a `Debug` impl.
//! - **A provider that is configured but cannot be built refuses to boot.** A worker handed
//!   `EVER_NOW_MAIL_PROVIDER=resend` and no key does not fall back to "write the rows and send
//!   nothing" — that is a deployment that believes it is mailing login links and is not, and no
//!   dashboard would show it. Refusing to start is the only failure an operator cannot miss.

use ever_now_plugin_api::{PluginError, PluginResult};

use crate::MANIFEST;

/// Which provider sends mail: `resend`, or `none` (the default — write rows, send nothing).
pub const PROVIDER_ENV: &str = "EVER_NOW_MAIL_PROVIDER";
/// The sender, e.g. `Ever Now <notify@now.ever.co>`. The domain must be verified at the provider.
pub const FROM_ENV: &str = "EVER_NOW_MAIL_FROM";
/// The variable the Resend API key is read from. The NAME is configuration; the value never is.
pub const SECRET_KEY_ENV: &str = "RESEND_API_KEY";
/// **Required with `resend`.** Namespaces the per-row idempotency key so two environments sharing
/// one Resend team cannot collide on `mail_outbox` id 42.
///
/// Environments such as develop, stage and prod can share ONE Resend key, and every
/// `mail_outbox.id` restarts at 1 in each of them. Without a scope, the second environment to
/// send row 42 within 24 hours carries the first one's key with a different payload; Resend
/// answers `409 invalid_idempotent_request`, the drain files that as permanent, and a login
/// link is lost with a warning line as its only trace. An optional guard against a certain
/// collision is not a guard — so a `resend` worker without a scope refuses to boot, the same
/// posture it already takes for a missing key. There is no default: a default would be the
/// same value in every environment, which is exactly the collision.
pub const IDEMPOTENCY_SCOPE_ENV: &str = "EVER_NOW_MAIL_IDEMPOTENCY_SCOPE";

/// The whole plugin configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MailConfig {
    /// `none`: mail is written to `mail_outbox` and never sent. The local default, where the
    /// dev-mail door reads the table instead.
    Off,
    /// `resend`: drain the outbox through the Resend HTTP API.
    Resend(ResendConfig),
}

/// The Resend provider's settings. Everything here is safe to print.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResendConfig {
    /// The NAME of the environment variable holding the API key.
    pub secret_key_env: String,
    /// The `From:` header, as Resend expects it (`Name <address@domain>` or a bare address).
    pub from: String,
    /// See [`IDEMPOTENCY_SCOPE_ENV`]. Never empty: the config refuses to build without one.
    pub idempotency_scope: String,
}

impl MailConfig {
    /// Builds the configuration from raw values, without touching process-global state.
    ///
    /// Keeping this pure gives the boot refusal executable coverage and keeps tests from racing
    /// each other on the environment (mutating it is `unsafe` in edition 2024, and this workspace
    /// forbids unsafe code). [`MailConfig::from_env`] is the only caller that reads variables.
    ///
    /// # Errors
    /// [`PluginError::Config`] naming the variable that is wrong: an unknown provider, or
    /// `resend` without a usable `From:` address or without an idempotency scope.
    pub fn from_parts(
        provider: Option<&str>,
        from: Option<&str>,
        idempotency_scope: Option<&str>,
    ) -> PluginResult<Self> {
        match provider.map(str::trim) {
            None | Some("" | "none") => Ok(Self::Off),
            Some("resend") => {
                let from = from.map(str::trim).unwrap_or_default();
                validate_from(from)?;
                let idempotency_scope = idempotency_scope.map(str::trim).unwrap_or_default();
                validate_scope(idempotency_scope)?;
                Ok(Self::Resend(ResendConfig {
                    secret_key_env: SECRET_KEY_ENV.to_owned(),
                    from: from.to_owned(),
                    idempotency_scope: idempotency_scope.to_owned(),
                }))
            }
            Some(other) => Err(PluginError::config(
                MANIFEST.id,
                format!(
                    "{PROVIDER_ENV} is `{other}`, and no such mail provider is compiled into this \
                     build. Set it to `resend`, or to `none` to write mail_outbox rows without \
                     sending them."
                ),
            )),
        }
    }

    /// Reads [`PROVIDER_ENV`], [`FROM_ENV`] and [`IDEMPOTENCY_SCOPE_ENV`] — the production path.
    ///
    /// # Errors
    /// As [`MailConfig::from_parts`].
    pub fn from_env() -> PluginResult<Self> {
        let provider = std::env::var(PROVIDER_ENV).ok();
        let from = std::env::var(FROM_ENV).ok();
        let scope = std::env::var(IDEMPOTENCY_SCOPE_ENV).ok();
        Self::from_parts(provider.as_deref(), from.as_deref(), scope.as_deref())
    }
}

/// A `From:` that Resend will accept the shape of. Not a full RFC 5322 parse — the provider is
/// the authority on that and answers `422` — but enough to fail the boot on an empty value or a
/// bare name, which are the two mistakes a deployment actually makes.
fn validate_from(from: &str) -> PluginResult<()> {
    let address = from
        .rsplit_once('<')
        .map_or(from, |(_, rest)| rest.trim_end_matches('>'));
    let well_formed = address.contains('@')
        && !address.starts_with('@')
        && !address.ends_with('@')
        && (!from.contains('<') || from.ends_with('>'));
    if well_formed {
        Ok(())
    } else {
        Err(PluginError::config(
            MANIFEST.id,
            format!(
                "{FROM_ENV} must be a sender address such as `Ever Now <notify@now.ever.co>` when \
                 {PROVIDER_ENV}=resend (got `{from}`)"
            ),
        ))
    }
}

/// The scope is required (see [`IDEMPOTENCY_SCOPE_ENV`] for why there is no default), and it
/// goes on the wire inside a header value; keep it to characters that cannot need quoting, so
/// the key Resend stores is the key this code computed.
fn validate_scope(scope: &str) -> PluginResult<()> {
    if scope.is_empty() {
        return Err(PluginError::config(
            MANIFEST.id,
            format!(
                "{IDEMPOTENCY_SCOPE_ENV} is not set, and {PROVIDER_ENV}=resend requires one: it \
                 keeps this environment's idempotency keys apart from every other environment \
                 sending through the same Resend team, and without it two databases collide on \
                 the same mail_outbox id and one of them loses the mail. Set it to a name unique \
                 to this environment, e.g. `prod`, `stage` or `dev`."
            ),
        ));
    }
    let clean = scope
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if clean && scope.len() <= 64 {
        Ok(())
    } else {
        Err(PluginError::config(
            MANIFEST.id,
            format!(
                "{IDEMPOTENCY_SCOPE_ENV} must be 1–64 characters of [A-Za-z0-9._-] (got `{scope}`)"
            ),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{FROM_ENV, IDEMPOTENCY_SCOPE_ENV, MailConfig, PROVIDER_ENV, SECRET_KEY_ENV};

    #[test]
    fn unset_empty_and_none_all_mean_off() {
        for provider in [None, Some(""), Some("none"), Some(" none ")] {
            assert_eq!(
                MailConfig::from_parts(provider, None, None).expect("off is always valid"),
                MailConfig::Off,
                "provider {provider:?}"
            );
        }
    }

    #[test]
    fn resend_with_a_sender_and_a_scope_builds_and_names_the_secret_variable() {
        let config = MailConfig::from_parts(
            Some("resend"),
            Some("Ever Now <notify@now.ever.co>"),
            Some("prod"),
        )
        .expect("valid");
        let MailConfig::Resend(resend) = config else {
            panic!("expected the resend provider");
        };
        assert_eq!(resend.secret_key_env, SECRET_KEY_ENV);
        assert_eq!(resend.from, "Ever Now <notify@now.ever.co>");
        assert_eq!(resend.idempotency_scope, "prod");
    }

    #[test]
    fn resend_without_a_sender_refuses_to_boot_naming_the_variable() {
        for from in [
            None,
            Some(""),
            Some("Ever Now"),
            Some("@ever_now.com"),
            Some("Ever Now <notify@now.ever.co"),
        ] {
            let error = MailConfig::from_parts(Some("resend"), from, Some("prod"))
                .expect_err("a sender is required");
            let message = error.to_string();
            assert!(message.contains(FROM_ENV), "from {from:?}: {message}");
        }
        // Control: the same call with a well-formed sender passes, so the refusals above are
        // about the value and not about the provider.
        MailConfig::from_parts(Some("resend"), Some("notify@now.ever.co"), Some("prod"))
            .expect("bare address");
    }

    /// Environments can share one Resend key across databases whose `mail_outbox.id` all start
    /// at 1. An unscoped key is then a certain collision, so the scope is required.
    #[test]
    fn resend_without_a_scope_refuses_to_boot_naming_the_variable() {
        // Unset, empty and blank: the three ways a ConfigMap omits a value.
        for scope in [None, Some(""), Some("   ")] {
            let error = MailConfig::from_parts(Some("resend"), Some("notify@now.ever.co"), scope)
                .expect_err("a scope is required with resend");
            let message = error.to_string();
            assert!(
                message.contains(IDEMPOTENCY_SCOPE_ENV),
                "scope {scope:?}: {message}"
            );
            assert!(message.contains("resend"), "{message}");
        }
        // Control: the same call with a scope passes — the refusals are about the scope alone.
        let config =
            MailConfig::from_parts(Some("resend"), Some("notify@now.ever.co"), Some("stage"))
                .expect("scoped");
        assert!(matches!(config, MailConfig::Resend(r) if r.idempotency_scope == "stage"));
        // And `none` never needs one: a local stack has no provider to collide on.
        assert_eq!(
            MailConfig::from_parts(Some("none"), None, None).expect("off"),
            MailConfig::Off
        );
    }

    #[test]
    fn an_unknown_provider_refuses_to_boot_naming_it() {
        let error = MailConfig::from_parts(Some("sendgrid"), Some("a@b.c"), Some("prod"))
            .expect_err("not compiled in");
        let message = error.to_string();
        assert!(message.contains("sendgrid"), "{message}");
        assert!(message.contains(PROVIDER_ENV), "{message}");
    }

    #[test]
    fn a_scope_is_trimmed_when_clean_and_refused_when_it_could_not_travel_in_a_header() {
        let config =
            MailConfig::from_parts(Some("resend"), Some("a@b.c"), Some(" prod ")).expect("valid");
        let MailConfig::Resend(resend) = config else {
            panic!("expected the resend provider");
        };
        assert_eq!(resend.idempotency_scope, "prod");

        let error = MailConfig::from_parts(Some("resend"), Some("a@b.c"), Some("prod env"))
            .expect_err("a space cannot go in a header value unquoted");
        assert!(error.to_string().contains(IDEMPOTENCY_SCOPE_ENV));

        let error = MailConfig::from_parts(Some("resend"), Some("a@b.c"), Some(&"x".repeat(65)))
            .expect_err("Resend caps the whole key at 256 characters; the scope gets 64");
        assert!(error.to_string().contains(IDEMPOTENCY_SCOPE_ENV));
    }
}

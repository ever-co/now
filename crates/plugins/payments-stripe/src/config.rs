// SPDX-License-Identifier: Apache-2.0
//! Operator configuration — per-entity credentials, ruling D66.
//!
//! D66 makes the merchant of record a **variable**: more than one platform entity (each with its
//! own Stripe account) can exist at once, and which one a movement runs under is chosen by the
//! [`ever_now_core::PlatformEntity`] every request carries. So configuration is a *map* of entities,
//! and each entry names its own credentials.
//!
//! Two hard rules shape the types here:
//!
//! - **Configuration carries the NAME of an environment variable, never the secret itself.** A
//!   pasted `sk_…` value in a config file ends up in git; the validator refuses one on sight —
//!   without echoing it anywhere. The same goes for `pk_` and `whsec_` values.
//! - **The statement descriptor is the brand, not the legal entity** (D66 consequence 4): a buyer
//!   who sees `EVER TECHNOLOGIES LTD` for something bought on now.ever.co disputes the charge. It
//!   defaults to `EVER NOW` and an entity must opt *out*, not in.
//!
//! # Where the config comes from
//!
//! `EVER_NOW_PAYMENTS_STRIPE_CONFIG` (inline JSON or a path to a JSON file) when set — the
//! multi-entity shape D66 asks for. Otherwise [`StripeConfig::synthesised`] builds the one-entity
//! config for `EVER_NOW_PLATFORM_ENTITY` from the conventional variable names, so a deployment with
//! one Stripe account needs no config file at all.

use std::collections::BTreeMap;

use ever_now_core::PlatformEntity;
use ever_now_plugin_api::{PluginError, PluginResult};
use serde::Deserialize;

use crate::MANIFEST;

/// Stripe imposes 22 characters on statement descriptors; a longer one is truncated by the
/// network, which is exactly the "unrecognised charge" problem the descriptor exists to prevent.
const MAX_DESCRIPTOR: usize = 22;

/// The whole plugin configuration: one credentials block per platform entity.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StripeConfig {
    /// The entity used when a caller does not say — optional, and must name a configured entity.
    #[serde(default)]
    pub default_entity: Option<String>,
    /// Per-entity credentials and mappings, keyed by the entity key (`ever-technologies-ltd`).
    pub entities: BTreeMap<String, EntityConfig>,
}

/// One platform entity's Stripe account.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntityConfig {
    /// The **name** of the environment variable holding this entity's secret key. The key itself
    /// never appears in configuration.
    pub secret_key_env: String,
    /// The **name** of the variable holding the publishable key the browser initialises Stripe.js
    /// with. Served in the checkout response, never baked into a web build.
    #[serde(default = "default_publishable_key_env")]
    pub publishable_key_env: String,
    /// The **name** of the variable holding the signing secret of the platform-events endpoint.
    #[serde(default = "default_webhook_secret_env")]
    pub webhook_secret_env: String,
    /// The **name** of the variable holding the signing secret of the connected-accounts endpoint.
    /// A second name because Stripe signs the two streams with different secrets, and one route
    /// that tried both would turn "wrong secret" into a silent success path.
    #[serde(default = "default_connect_webhook_secret_env")]
    pub connect_webhook_secret_env: String,
    /// The **name** of the variable holding the pepper that card fingerprints are digested under.
    ///
    /// Spec 019 FR-043 forbids storing a reusable provider identifier, and Stripe's card
    /// fingerprint is one. The pepper turns it into a value that still compares equal for the same
    /// card and is useless for anything else — see `rail::instrument_digest`.
    ///
    /// A deployment without it records NO card identity, which leaves FR-040's shared-instrument
    /// linkage without an input and is the honest state to be in; the alternative, storing the raw
    /// string, is the thing the requirement names.
    #[serde(default = "default_linkage_pepper_env")]
    pub linkage_pepper_env: String,

    /// What the buyer's card statement says. The brand, never the legal entity (D66).
    #[serde(default = "default_statement_descriptor")]
    pub statement_descriptor: String,
    /// Whether a LIVE key may boot for this entity at all. `false` until D81's counsel gate lifts;
    /// even `true` needs the operator's typed acknowledgement (`EVER_NOW_STRIPE_LIVE_MODE_ACK`).
    #[serde(default)]
    pub live_allowed: bool,
    /// The two-letter countries this entity's Stripe account can pay sellers out in through
    /// self-serve Express onboarding (D72 §2.3: seller geography is limited to the gateway's
    /// self-serve payout regions — never promise a payout the rail cannot make). Checked before
    /// an Express account is created; a country outside it is refused with the reason.
    #[serde(default = "default_payout_countries")]
    pub payout_countries: Vec<String>,
    /// Interim payer mapping: Ever Now account id → this entity's Stripe customer / payment method.
    /// **Deprecated by the plugin's own schema** (`p_payments_stripe.customer`): read only when
    /// the schema has no row for the account, and a boot warning names every account still here.
    /// Kept as a field under the no-removal rule.
    #[serde(default)]
    pub payers: BTreeMap<String, PayerMapping>,
    /// Interim payee mapping: Ever Now account id → this entity's connected account. Deprecated the
    /// same way, by `p_payments_stripe.payee`.
    #[serde(default)]
    pub payees: BTreeMap<String, PayeeMapping>,
}

/// How one Ever Now account pays under this entity.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PayerMapping {
    /// The Stripe customer, when one exists. Optional because a bare payment method is enough to
    /// charge in test mode and for one-off instruments.
    #[serde(default)]
    pub customer: Option<String>,
    /// The saved payment method to charge.
    pub payment_method: String,
}

/// How one Ever Now account is paid under this entity.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PayeeMapping {
    /// The connected account that receives transfers and payouts.
    pub account: String,
}

fn default_statement_descriptor() -> String {
    "EVER NOW".to_owned()
}

fn default_publishable_key_env() -> String {
    "STRIPE_PUBLISHABLE_KEY".to_owned()
}

fn default_webhook_secret_env() -> String {
    "STRIPE_WEBHOOK_SECRET".to_owned()
}

fn default_linkage_pepper_env() -> String {
    "EVER_NOW_LINKAGE_PEPPER".to_owned()
}

fn default_connect_webhook_secret_env() -> String {
    "STRIPE_CONNECT_WEBHOOK_SECRET".to_owned()
}

/// The countries a platform in the launch entity's region can pay a seller in through self-serve
/// Connect: the US, the UK, the EEA, Canada and Switzerland.
///
/// Stripe, "Connect cross-border payouts", § Availability
/// (<https://docs.stripe.com/connect/cross-border-payouts#availability>): *"Platforms based in the
/// US, UK, EEA, Canada, or Switzerland can transfer funds to connected accounts in any of those
/// regions"*, and *"Stripe doesn't support self-serve cross-border payouts to countries outside
/// the listed regions."* Both entities D66 names (Bulgaria, Delaware) are inside them, so a seller
/// anywhere else could be onboarded and then never paid — which D72 §2.3 forbids: the country is
/// refused at onboarding, not discovered at the first transfer. That is why Australia, Hong Kong,
/// Japan, Mexico, New Zealand and Singapore are not here although Stripe has Express accounts
/// there.
///
/// Still a default, **overridden per entity in configuration**: an entity in another region, or
/// a corridor Stripe agrees outside self-serve, is configured rather than compiled in.
fn default_payout_countries() -> Vec<String> {
    [
        "AT", "BE", "BG", "CA", "CH", "CY", "CZ", "DE", "DK", "EE", "ES", "FI", "FR", "GB", "GR",
        "HR", "HU", "IE", "IT", "LI", "LT", "LU", "LV", "MT", "NL", "NO", "PL", "PT", "RO", "SE",
        "SI", "SK", "US",
    ]
    .iter()
    .map(|code| (*code).to_owned())
    .collect()
}

impl StripeConfig {
    /// Parses and validates operator configuration.
    ///
    /// Everything wrong is reported at boot with the plugin's name attached — never later, where
    /// it would fail a live money movement instead.
    ///
    /// # Errors
    /// [`PluginError::Config`] naming what is invalid. A pasted secret is refused **without being
    /// echoed** into the error, the log, or anywhere else.
    pub fn parse(config: &serde_json::Value) -> PluginResult<Self> {
        let parsed: Self = serde_json::from_value(config.clone())
            .map_err(|error| PluginError::config(MANIFEST.id, error))?;
        parsed.validate()?;
        Ok(parsed)
    }

    /// The one-entity configuration a deployment gets with no config file: the conventional
    /// variable names, the brand descriptor, live mode not allowed.
    ///
    /// # Errors
    /// [`PluginError::Config`] if `entity` is not a valid entity key.
    pub fn synthesised(entity: &str) -> PluginResult<Self> {
        let config = Self {
            default_entity: Some(entity.to_owned()),
            entities: BTreeMap::from([(
                entity.to_owned(),
                EntityConfig {
                    secret_key_env: "STRIPE_SECRET_KEY".to_owned(),
                    publishable_key_env: default_publishable_key_env(),
                    webhook_secret_env: default_webhook_secret_env(),
                    connect_webhook_secret_env: default_connect_webhook_secret_env(),
                    linkage_pepper_env: default_linkage_pepper_env(),
                    statement_descriptor: default_statement_descriptor(),
                    live_allowed: false,
                    payout_countries: default_payout_countries(),
                    payers: BTreeMap::new(),
                    payees: BTreeMap::new(),
                },
            )]),
        };
        config.validate()?;
        Ok(config)
    }

    /// The configuration a process runs on: `EVER_NOW_PAYMENTS_STRIPE_CONFIG` (inline JSON, or a
    /// path) when set, else the synthesised one-entity config for `entity`.
    ///
    /// # Errors
    /// [`PluginError::Config`] for an unreadable or invalid configuration.
    pub fn from_env_or_synthesised(entity: &str) -> PluginResult<Self> {
        match std::env::var("EVER_NOW_PAYMENTS_STRIPE_CONFIG") {
            Ok(value) if !value.trim().is_empty() => {
                let text = if value.trim_start().starts_with('{') {
                    value
                } else {
                    std::fs::read_to_string(&value).map_err(|error| {
                        PluginError::config(
                            MANIFEST.id,
                            format!("EVER_NOW_PAYMENTS_STRIPE_CONFIG names `{value}`: {error}"),
                        )
                    })?
                };
                let json: serde_json::Value = serde_json::from_str(&text)
                    .map_err(|error| PluginError::config(MANIFEST.id, error))?;
                Self::parse(&json)
            }
            _ => Self::synthesised(entity),
        }
    }

    fn validate(&self) -> PluginResult<()> {
        if self.entities.is_empty() {
            return Err(PluginError::config(
                MANIFEST.id,
                "at least one platform entity must be configured (ruling D66)",
            ));
        }
        for (key, entity) in &self.entities {
            PlatformEntity::new(key.clone())
                .map_err(|error| PluginError::config(MANIFEST.id, error))?;
            entity.validate(key)?;
        }
        if let Some(default) = &self.default_entity
            && !self.entities.contains_key(default)
        {
            return Err(PluginError::config(
                MANIFEST.id,
                format!("default_entity `{default}` is not a configured entity"),
            ));
        }
        Ok(())
    }
}

/// Whether a configuration value LOOKS like a Stripe credential rather than a variable name.
///
/// Deliberately broad: `sk_`, `rk_`, `pk_` and `whsec_` are every shape a Stripe dashboard hands
/// out, and a misplaced one of any of them is a rotation, not a typo.
fn looks_like_a_credential(value: &str) -> bool {
    ["sk_", "rk_", "pk_", "whsec_"]
        .iter()
        .any(|prefix| value.starts_with(prefix))
}

impl EntityConfig {
    fn validate(&self, entity: &str) -> PluginResult<()> {
        for (field, value) in [
            ("secret_key_env", &self.secret_key_env),
            ("publishable_key_env", &self.publishable_key_env),
            ("webhook_secret_env", &self.webhook_secret_env),
            (
                "connect_webhook_secret_env",
                &self.connect_webhook_secret_env,
            ),
            ("linkage_pepper_env", &self.linkage_pepper_env),
        ] {
            if value.trim().is_empty() {
                return Err(PluginError::config(
                    MANIFEST.id,
                    format!("entity `{entity}`: {field} must name an environment variable"),
                ));
            }
            // A value that looks like a Stripe credential IS one, pasted where a variable name
            // belongs. Deliberately not echoed: the mistake is already in a config file; it must
            // not also be in this process's logs.
            if looks_like_a_credential(value) {
                return Err(PluginError::config(
                    MANIFEST.id,
                    format!(
                        "entity `{entity}`: {field} looks like a Stripe credential; it must be \
                         the NAME of an environment variable, and the pasted value should be \
                         rotated"
                    ),
                ));
            }
        }
        let descriptor = self.statement_descriptor.trim();
        if descriptor.is_empty() || descriptor.len() > MAX_DESCRIPTOR {
            return Err(PluginError::config(
                MANIFEST.id,
                format!(
                    "entity `{entity}`: statement_descriptor must be 1–{MAX_DESCRIPTOR} characters \
                     (got {} — and it should be the brand, e.g. `EVER NOW`)",
                    descriptor.len()
                ),
            ));
        }
        for country in &self.payout_countries {
            if country.len() != 2 || !country.bytes().all(|b| b.is_ascii_uppercase()) {
                return Err(PluginError::config(
                    MANIFEST.id,
                    format!(
                        "entity `{entity}`: payout country `{country}` must be a two-letter \
                         upper-case ISO code"
                    ),
                ));
            }
        }
        Ok(())
    }

    /// Whether this entity may onboard a payee in `country` (D72 §2.3).
    #[must_use]
    pub fn pays_out_in(&self, country: &str) -> bool {
        self.payout_countries.iter().any(|code| code == country)
    }
}

/// The JSON Schema surfaced by `ever-now-admin plugins dump` and the admin app.
#[must_use]
pub fn schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "required": ["entities"],
        "additionalProperties": false,
        "properties": {
            "default_entity": { "type": "string" },
            "entities": {
                "type": "object",
                "minProperties": 1,
                "additionalProperties": {
                    "type": "object",
                    "required": ["secret_key_env"],
                    "additionalProperties": false,
                    "properties": {
                        "secret_key_env": {
                            "type": "string",
                            "description": "NAME of the env var holding this entity's secret key — never the key itself."
                        },
                        "publishable_key_env": {
                            "type": "string", "default": "STRIPE_PUBLISHABLE_KEY",
                            "description": "NAME of the env var holding the publishable key served to the browser."
                        },
                        "webhook_secret_env": {
                            "type": "string", "default": "STRIPE_WEBHOOK_SECRET",
                            "description": "NAME of the env var holding the platform-events endpoint secret."
                        },
                        "connect_webhook_secret_env": {
                            "type": "string", "default": "STRIPE_CONNECT_WEBHOOK_SECRET",
                            "description": "NAME of the env var holding the connected-accounts endpoint secret."
                        },
                        "statement_descriptor": {
                            "type": "string", "minLength": 1, "maxLength": MAX_DESCRIPTOR,
                            "default": "EVER NOW",
                            "description": "What the buyer's card statement says. The brand, never the legal entity (D66)."
                        },
                        "live_allowed": {
                            "type": "boolean", "default": false,
                            "description": "Whether a live key may boot for this entity. Also needs EVER_NOW_STRIPE_LIVE_MODE_ACK (D81)."
                        },
                        "payout_countries": {
                            "type": "array", "items": { "type": "string", "pattern": "^[A-Z]{2}$" },
                            "description": "Two-letter countries this entity can pay sellers out in (D72 2.3)."
                        },
                        "payers": {
                            "type": "object",
                            "deprecated": true,
                            "additionalProperties": {
                                "type": "object",
                                "required": ["payment_method"],
                                "additionalProperties": false,
                                "properties": {
                                    "customer": { "type": "string" },
                                    "payment_method": { "type": "string" }
                                }
                            }
                        },
                        "payees": {
                            "type": "object",
                            "deprecated": true,
                            "additionalProperties": {
                                "type": "object",
                                "required": ["account"],
                                "additionalProperties": false,
                                "properties": { "account": { "type": "string" } }
                            }
                        }
                    }
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::StripeConfig;

    fn valid() -> serde_json::Value {
        json!({
            "default_entity": "ever-technologies-ltd",
            "entities": {
                "ever-technologies-ltd": {
                    "secret_key_env": "EVER_NOW_STRIPE_SECRET_KEY_EVER_TECHNOLOGIES_LTD"
                }
            }
        })
    }

    #[test]
    fn a_valid_config_parses_and_the_descriptor_defaults_to_the_brand() {
        let config = StripeConfig::parse(&valid()).expect("valid");
        let entity = &config.entities["ever-technologies-ltd"];
        // D66 consequence 4: the default is the brand, and an entity must opt OUT.
        assert_eq!(entity.statement_descriptor, "EVER NOW");
        assert!(!entity.live_allowed, "live is opt-in (D81)");
        assert_eq!(entity.publishable_key_env, "STRIPE_PUBLISHABLE_KEY");
        assert!(entity.pays_out_in("BG"));
        assert!(!entity.pays_out_in("XX"));
    }

    #[test]
    fn the_synthesised_config_names_the_conventional_variables() {
        let config = StripeConfig::synthesised("ever-technologies-ltd").expect("valid");
        let entity = &config.entities["ever-technologies-ltd"];
        assert_eq!(entity.secret_key_env, "STRIPE_SECRET_KEY");
        assert_eq!(entity.webhook_secret_env, "STRIPE_WEBHOOK_SECRET");
        assert_eq!(
            entity.connect_webhook_secret_env,
            "STRIPE_CONNECT_WEBHOOK_SECRET"
        );
        assert!(StripeConfig::synthesised("Not An Entity").is_err());
    }

    #[test]
    fn a_config_with_no_entities_fails_the_boot() {
        assert!(StripeConfig::parse(&json!({ "entities": {} })).is_err());
        assert!(
            StripeConfig::parse(&json!({})).is_err(),
            "entities is required"
        );
    }

    #[test]
    fn a_default_entity_that_is_not_configured_is_refused() {
        let mut config = valid();
        config["default_entity"] = json!("ever-co-ltd");
        assert!(StripeConfig::parse(&config).is_err());
    }

    #[test]
    fn a_malformed_entity_key_is_refused() {
        let config = json!({
            "entities": { "Ever Technologies LTD": { "secret_key_env": "X" } }
        });
        assert!(StripeConfig::parse(&config).is_err());
    }

    #[test]
    fn a_pasted_secret_is_refused_and_never_echoed() {
        for (field, pasted) in [
            ("secret_key_env", "sk_test_THIS_MUST_NOT_LEAK"),
            ("publishable_key_env", "pk_test_THIS_MUST_NOT_LEAK"),
            ("webhook_secret_env", "whsec_THIS_MUST_NOT_LEAK"),
        ] {
            let config = json!({
                "entities": { "ever-technologies-ltd": {
                    "secret_key_env": "STRIPE_SECRET_KEY", field: pasted } }
            });
            let error =
                StripeConfig::parse(&config).expect_err("a raw credential is not a variable name");
            let message = error.to_string();
            assert!(
                !message.contains(pasted),
                "the error text echoed the pasted credential"
            );
            assert!(
                message.contains(field),
                "the error names the field: {message}"
            );
        }
        // Control: the refusal is about the secret shape, not a coincidence — the same fields
        // with variable names pass.
        StripeConfig::parse(&valid()).expect("control config is valid");
    }

    #[test]
    fn an_over_long_statement_descriptor_is_refused() {
        let config = json!({
            "entities": {
                "ever-technologies-ltd": {
                    "secret_key_env": "X",
                    "statement_descriptor": "EVER NOW THE OPEN MARKET FOR TIME"
                }
            }
        });
        assert!(StripeConfig::parse(&config).is_err());
    }

    #[test]
    fn a_malformed_payout_country_is_refused() {
        let config = json!({
            "entities": {
                "ever-technologies-ltd": {
                    "secret_key_env": "X",
                    "payout_countries": ["us"]
                }
            }
        });
        assert!(StripeConfig::parse(&config).is_err());
    }

    #[test]
    fn unknown_fields_are_refused_not_ignored() {
        // A typo'd field silently ignored is configuration the operator believes is applied.
        let mut config = valid();
        config["entities"]["ever-technologies-ltd"]["secret_key"] = json!("X");
        assert!(StripeConfig::parse(&config).is_err());
    }
}

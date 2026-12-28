// SPDX-License-Identifier: Apache-2.0
//! `ever-now-plugin-payments-stripe` — provider #1 for the payments contract.
//!
//! Implements [`ever_now_payments_api::PaymentRail`] and [`ever_now_payments_api::CheckoutRail`]
//! over **`async-stripe 1.0.0-rc.8`**, pinned exact per ruling D67, and used *only* inside this
//! crate: no stripe type appears in any public signature. Ruling D66 shapes the configuration —
//! the merchant of record is a variable, so credentials are a **map of platform entities**, and
//! every request's entity selects its block.
//!
//! ```text
//! configure → validate the per-entity config (no secrets in it, only env var NAMES)
//! init      → read each entity's secrets, classify test/live, apply D81's gate, one client each
//! calls     → PaymentIntents (adopt / manual capture) / Refunds / Transfers / Payouts
//!             + the checkout half: prepare, inspect, void, verify deliveries, onboard payees
//! schema    → p_payments_stripe: payer/payee mappings, delivery replay guard, hosted sessions
//! ```
//!
//! # What is deliberately not here
//!
//! - **The HTTP route.** The webhook endpoint lives in the API; this crate proves a delivery
//!   ([`CheckoutRail::verify_notification`]) and the API decides what to do with it.
//! - **Off-session charges**: the mandate is captured (`p_payments_stripe.customer`), and
//!   the off-session `authorize`/`capture` paths exist, but nothing schedules one yet.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

pub mod checkout;
pub mod config;
pub mod mode;
pub mod rail;
pub mod store;
pub mod webhook;

use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use ever_now_payments_api::{CheckoutRail, SERVICE_NAME};
use ever_now_plugin_api::{
    Capability, Migration, MigrationSet, Plugin, PluginContext, PluginError, PluginId,
    PluginManifest, PluginResult, Registrar, Registration, ServiceId,
};
use tracing::info;

pub use crate::config::StripeConfig;
pub use crate::rail::StripeRail;

/// This plugin's compile-time identity.
pub static MANIFEST: PluginManifest = PluginManifest {
    id: PluginId::new("payments-stripe"),
    name: "Stripe",
    version: "0.2.0",
    description: "Stripe provider for the payments contract (PaymentIntents, Refunds, Connect, checkout).",
    capabilities: &[
        Capability::MoneyExecute,
        Capability::HttpOutbound,
        Capability::DbOwnSchema,
    ],
};

/// The migration set this plugin owns (D70).
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 20_260_902_130_000,
        name: "stripe_schema",
        sql: include_str!("../migrations/20260902130000_stripe_schema.sql"),
    },
    Migration {
        version: 20_260_914_040_000,
        name: "instrument_fingerprint",
        sql: include_str!("../migrations/20260914040000_instrument_fingerprint.sql"),
    },
    Migration {
        version: 20_260_914_060_000,
        name: "instrument_digest",
        sql: include_str!("../migrations/20260914060000_instrument_digest.sql"),
    },
    Migration {
        version: 20_261_029_120_000,
        name: "payee_routing",
        sql: include_str!("../migrations/20261029120000_payee_routing.sql"),
    },
];

/// The schema this plugin owns.
pub const SCHEMA: &str = "p_payments_stripe";

/// The service this plugin provides — the same name the fake provides; consumers require
/// `payments` and never name a provider.
static PROVIDES: [ServiceId; 1] = [ServiceId::new(SERVICE_NAME)];

/// The plugin wrapper: validates configuration at boot, builds the rail at init.
#[derive(Debug, Default)]
pub struct StripePaymentsPlugin {
    config: Mutex<Option<StripeConfig>>,
    rail: Mutex<Option<Arc<StripeRail>>>,
}

impl StripePaymentsPlugin {
    /// Builds the plugin. Nothing happens until `configure` and `init`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The live rail, once `init` has run — for the composition root to hand to whoever
    /// requires `payments`.
    #[must_use]
    pub fn rail(&self) -> Option<Arc<StripeRail>> {
        self.rail
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The live rail as the checkout surface, once `init` has run.
    #[must_use]
    pub fn checkout(&self) -> Option<Arc<dyn CheckoutRail>> {
        self.rail().map(|rail| rail as Arc<dyn CheckoutRail>)
    }
}

#[async_trait]
impl Plugin for StripePaymentsPlugin {
    fn manifest(&self) -> &'static PluginManifest {
        &MANIFEST
    }

    fn provides(&self) -> &'static [ServiceId] {
        &PROVIDES
    }

    fn migrations(&self) -> Option<MigrationSet> {
        Some(MigrationSet {
            schema: SCHEMA,
            migrations: MIGRATIONS,
        })
    }

    fn configure(&self, config: &serde_json::Value) -> PluginResult<()> {
        let parsed = StripeConfig::parse(config)?;
        *self.config.lock().unwrap_or_else(PoisonError::into_inner) = Some(parsed);
        Ok(())
    }

    fn config_schema(&self) -> Option<serde_json::Value> {
        Some(config::schema())
    }

    async fn init(&self, cx: &PluginContext) -> PluginResult<()> {
        let config = self
            .config
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or_else(|| {
                PluginError::init(MANIFEST.id, "init called before configure — a host bug")
            })?;
        let rail = StripeRail::from_env(&config)?;
        for key in config.entities.keys() {
            let mode = ever_now_core::PlatformEntity::new(key.clone())
                .ok()
                .and_then(|entity| rail.mode(&entity))
                .map_or("?", |mode| mode.as_str());
            info!(
                plugin = cx.plugin().as_str(),
                entity = key.as_str(),
                mode,
                "stripe rail initialised"
            );
        }
        *self.rail.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(rail));
        Ok(())
    }

    fn register(&self, _registrar: &mut Registrar<'_>) -> PluginResult<Vec<Registration>> {
        // Executing money is not a registrar surface; the webhook route is mounted by the API,
        // which asks this plugin to verify each delivery.
        Ok(vec![])
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ever_now_payments_api::{CheckoutRail, PaymentRail};
    use ever_now_plugin_api::{BoxedPlugin, Plugin, PluginContext};
    use serde_json::json;

    use super::{MANIFEST, MIGRATIONS, StripePaymentsPlugin, StripeRail};
    use crate::config::StripeConfig;

    fn valid_config() -> serde_json::Value {
        json!({
            "entities": {
                "ever-technologies-ltd": {
                    "secret_key_env": "EVER_NOW_STRIPE_KEY_THAT_IS_NOT_SET_IN_ANY_ENVIRONMENT"
                }
            }
        })
    }

    /// The contract-shape half of "the seam is not a seam until it is tested", from this side:
    /// the Stripe rail coerces to the same `dyn PaymentRail` AND `dyn CheckoutRail` the fake
    /// does, and the plugin is a well-formed `dyn Plugin` providing the same `payments` service.
    /// Stands in for the environment, answering each variable with a key of the SHAPE that
    /// variable holds.
    ///
    /// One placeholder for every name would be wrong in a way that matters: `from_parts`
    /// classifies the publishable key by prefix and refuses a secret in the browser's slot,
    /// which is exactly the confusion that would leak `sk_` to a browser. A stub that could not
    /// tell them apart could not exercise the check.
    #[expect(
        clippy::unnecessary_wraps,
        reason = "it stands in for the environment lookup, whose signature is fallible because a \
                  real variable can be unset; this stub answers every name it is asked for"
    )]
    fn placeholder_for(variable: &str) -> Option<String> {
        if variable.contains("PUBLISHABLE") {
            Some("pk_test_placeholder".to_owned())
        } else {
            Some("sk_test_placeholder".to_owned())
        }
    }

    #[test]
    fn the_rail_and_the_plugin_both_fit_their_contracts() {
        let config = StripeConfig::parse(&valid_config()).expect("valid");
        let rail = StripeRail::from_parts(&config, placeholder_for).expect("rail builds");
        let rail = Arc::new(rail);
        let payments: Arc<dyn PaymentRail> = Arc::clone(&rail) as Arc<dyn PaymentRail>;
        assert_eq!(payments.rail().as_str(), "stripe");
        let _checkout: Arc<dyn CheckoutRail> = rail as Arc<dyn CheckoutRail>;

        let boxed: BoxedPlugin = Arc::new(StripePaymentsPlugin::new());
        assert_eq!(boxed.manifest().id, MANIFEST.id);
        assert_eq!(
            boxed.provides().first().map(|s| s.as_str()),
            Some(ever_now_payments_api::SERVICE_NAME)
        );
        assert_eq!(
            boxed.migrations().map(|set| set.schema),
            Some(super::SCHEMA),
            "the plugin owns its schema"
        );
    }

    #[test]
    fn the_manifest_owns_up_to_touching_money() {
        // "Which plugins can touch money?" must be answerable from the manifest list alone.
        assert!(
            MANIFEST
                .privileged()
                .any(|c| c == ever_now_plugin_api::Capability::MoneyExecute)
        );
    }

    /// The migration registry and the directory agree — the same guard the core keeps, because
    /// an unregistered `.sql` is a schema that silently never exists.
    #[test]
    fn every_migration_file_is_registered() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/migrations");
        let on_disk: Vec<String> = std::fs::read_dir(dir)
            .expect("migrations directory")
            .filter_map(|entry| {
                let name = entry.ok()?.file_name().to_string_lossy().into_owned();
                std::path::Path::new(&name)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("sql"))
                    .then_some(name)
            })
            .collect();
        assert!(!on_disk.is_empty());
        for file in &on_disk {
            let (version, rest) = file.split_once('_').expect("versioned filename");
            let name = rest.trim_end_matches(".sql");
            assert!(
                MIGRATIONS
                    .iter()
                    .any(|m| m.name == name && m.version.to_string() == version),
                "migration file `{file}` is not in MIGRATIONS"
            );
        }
        assert_eq!(MIGRATIONS.len(), on_disk.len());
    }

    #[tokio::test]
    async fn init_without_the_secret_fails_loudly_naming_the_variable() {
        let plugin = StripePaymentsPlugin::new();
        plugin.configure(&valid_config()).expect("config is valid");
        let error = plugin
            .init(&PluginContext::new(MANIFEST.id, valid_config()))
            .await
            .expect_err("the env var is deliberately unset");
        assert!(
            error
                .to_string()
                .contains("EVER_NOW_STRIPE_KEY_THAT_IS_NOT_SET_IN_ANY_ENVIRONMENT"),
            "the boot error must name the variable, got: {error}"
        );
        assert!(
            plugin.rail().is_none(),
            "no rail may exist after a failed init"
        );
    }

    #[tokio::test]
    async fn init_before_configure_is_a_named_host_bug() {
        let plugin = StripePaymentsPlugin::new();
        assert!(
            plugin
                .init(&PluginContext::new(MANIFEST.id, json!({})))
                .await
                .is_err()
        );
    }
}

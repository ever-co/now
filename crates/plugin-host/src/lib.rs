// SPDX-License-Identifier: Apache-2.0
//! `ever-now-plugin-host` — the registry, lifecycle and activation order.
//!
//! The host owns the set of plugins, drives them through their lifecycle, and resolves the order
//! in which they start. It is the only place that knows a plugin set exists; the composition root
//! decides *which* plugins, and everything else in the system sees only the surfaces they
//! contributed.
//!
//! # Ordering
//!
//! Plugins declare **services**, never each other. The host builds an activation order from those
//! declarations, so `auction` (which requires `payments`) starts after whichever plugin provides
//! `payments` — Stripe in production, the fake in tests, with no code change anywhere else.
//!
//! # Failure posture
//!
//! Boot is all-or-nothing. Configuration is validated for **every** plugin before **any** plugin
//! initialises, a missing service is a boot error naming the service, and a dependency cycle is a
//! boot error printing the cycle. A system that starts half-configured is harder to diagnose than
//! one that refuses to start.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

pub mod apply;
pub mod fees;

use std::collections::{BTreeMap, BTreeSet};

pub use apply::{
    Applied, EARNINGS_SETTLED, EARNINGS_TOPIC, MoneyScope, RAIL_JOB_KIND, apply,
    compensate_terminal_failure, configured_rail, resolve_rail,
};
pub use fees::{SellerLinkage, load_fee_schedule, seller_month_volume};

use ever_now_plugin_api::{
    BoxedPlugin, PluginContext, PluginError, PluginId, PluginResult, PluginState, Registrar,
    Registration, Registry, ServiceId,
};
use tracing::{debug, info, warn};

/// One plugin as the host tracks it.
struct Hosted {
    plugin: BoxedPlugin,
    state: PluginState,
    /// Held for as long as the plugin is active. Dropping these withdraws its surfaces.
    registrations: Vec<Registration>,
}

/// Owns the plugin set and drives it.
pub struct PluginHost {
    hosted: Vec<Hosted>,
    registry: Registry,
    config: BTreeMap<String, serde_json::Value>,
}

impl PluginHost {
    /// An empty host.
    #[must_use]
    pub fn new() -> Self {
        Self {
            hosted: Vec::new(),
            registry: Registry::new(),
            config: BTreeMap::new(),
        }
    }

    /// Adds a plugin. Order of addition does not matter; activation order is computed.
    ///
    /// # Errors
    /// [`PluginError::Config`] if the id is malformed or already present — a duplicate id would
    /// make schema names, route prefixes and topics ambiguous.
    pub fn add(&mut self, plugin: BoxedPlugin) -> PluginResult<()> {
        let id = plugin.manifest().id;
        if !id.is_valid() {
            return Err(PluginError::config(
                id,
                "id must match [a-z][a-z0-9-]* and be ≤ 32 bytes",
            ));
        }
        if self.hosted.iter().any(|h| h.plugin.manifest().id == id) {
            return Err(PluginError::config(
                id,
                "a plugin with this id is already installed",
            ));
        }
        self.hosted.push(Hosted {
            plugin,
            state: PluginState::Installed,
            registrations: Vec::new(),
        });
        Ok(())
    }

    /// Supplies operator configuration for one plugin.
    pub fn configure(&mut self, id: PluginId, config: serde_json::Value) {
        self.config.insert(id.as_str().to_owned(), config);
    }

    /// The hosted plugins, in registration order.
    pub fn plugins(&self) -> impl Iterator<Item = &BoxedPlugin> {
        self.hosted.iter().map(|hosted| &hosted.plugin)
    }

    /// The shared registry of everything plugins have contributed.
    #[must_use]
    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// The current state of a plugin, if it is installed.
    #[must_use]
    pub fn state(&self, id: PluginId) -> Option<PluginState> {
        self.hosted
            .iter()
            .find(|h| h.plugin.manifest().id == id)
            .map(|h| h.state)
    }

    /// The activation order the host will use.
    ///
    /// Exposed so a test — and `ever-now-admin plugins dump` — can assert the order rather than infer it
    /// from behaviour.
    ///
    /// # Errors
    /// [`PluginError::MissingService`] if a required service has no provider, or
    /// [`PluginError::Config`] naming the cycle if the dependency graph has one.
    pub fn activation_order(&self) -> PluginResult<Vec<PluginId>> {
        let mut providers: BTreeMap<ServiceId, PluginId> = BTreeMap::new();
        for hosted in &self.hosted {
            let id = hosted.plugin.manifest().id;
            for service in hosted.plugin.provides() {
                if let Some(existing) = providers.insert(*service, id) {
                    return Err(PluginError::config(
                        id,
                        format!("service `{service}` is already provided by `{existing}`"),
                    ));
                }
            }
        }

        // Edges: dependency → dependant. Kahn's algorithm, iterating in id order so the result is
        // deterministic — a boot order that varies run to run is a debugging nightmare.
        let mut dependencies: BTreeMap<PluginId, BTreeSet<PluginId>> = BTreeMap::new();
        for hosted in &self.hosted {
            let id = hosted.plugin.manifest().id;
            let entry = dependencies.entry(id).or_default();
            for service in hosted.plugin.requires() {
                let provider =
                    providers
                        .get(service)
                        .ok_or_else(|| PluginError::MissingService {
                            plugin: id.to_string(),
                            service: service.to_string(),
                        })?;
                if *provider != id {
                    entry.insert(*provider);
                }
            }
        }

        let mut ordered: Vec<PluginId> = Vec::with_capacity(dependencies.len());
        let mut remaining = dependencies.clone();
        while !remaining.is_empty() {
            let ready: Vec<PluginId> = remaining
                .iter()
                .filter(|(_, deps)| deps.iter().all(|d| ordered.contains(d)))
                .map(|(id, _)| *id)
                .collect();

            if ready.is_empty() {
                let cycle: Vec<String> = remaining
                    .keys()
                    .map(std::string::ToString::to_string)
                    .collect();
                return Err(PluginError::config(
                    "plugin-host",
                    format!("dependency cycle among: {}", cycle.join(" → ")),
                ));
            }

            for id in ready {
                remaining.remove(&id);
                ordered.push(id);
            }
        }

        Ok(ordered)
    }

    /// Starts every plugin: configure all, then initialise and register in dependency order.
    ///
    /// # Errors
    /// The first failure, after which nothing is left running — see [`PluginHost::stop`].
    pub async fn start(&mut self) -> PluginResult<()> {
        // Phase 1 — validate all configuration before anything starts. A misconfiguration must
        // fail the boot, not half of it.
        for hosted in &self.hosted {
            let id = hosted.plugin.manifest().id;
            let config = self
                .config
                .get(id.as_str())
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            hosted.plugin.configure(&config)?;
        }

        let order = self.activation_order()?;
        debug!(order = ?order.iter().copied().map(PluginId::as_str).collect::<Vec<_>>(), "plugin activation order");

        // Phase 2 — initialise and register, in order.
        for id in order {
            let Some(index) = self
                .hosted
                .iter()
                .position(|h| h.plugin.manifest().id == id)
            else {
                continue;
            };
            let config = self
                .config
                .get(id.as_str())
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            let plugin = self.hosted[index].plugin.clone();
            let cx = PluginContext::new(id, config);

            if let Err(error) = plugin.init(&cx).await {
                self.hosted[index].state = PluginState::Errored;
                return Err(error);
            }
            self.hosted[index].state = PluginState::Initialised;

            let registrations = {
                let manifest = plugin.manifest();
                let mut registrar = Registrar::new(
                    manifest.id,
                    manifest.capabilities,
                    &self.registry,
                    PluginState::Initialised,
                );
                match plugin.register(&mut registrar) {
                    Ok(registrations) => registrations,
                    Err(error) => {
                        self.hosted[index].state = PluginState::Errored;
                        return Err(error);
                    }
                }
            };

            self.hosted[index].registrations = registrations;
            self.hosted[index].state = PluginState::Active;
            info!(plugin = id.as_str(), "plugin active");
        }

        Ok(())
    }

    /// Stops every active plugin in reverse activation order.
    ///
    /// Withdraws each plugin's contributions **before** calling `stop`, so nothing can serve a
    /// request against a plugin that is shutting down. A failing `stop` is logged and the shutdown
    /// continues: refusing to stop the rest because one plugin misbehaved is the wrong trade.
    pub async fn stop(&mut self) {
        for hosted in self.hosted.iter_mut().rev() {
            if hosted.state != PluginState::Active {
                continue;
            }
            hosted.registrations.clear(); // drop guards withdraw the surfaces
            if let Err(error) = hosted.plugin.stop().await {
                warn!(plugin = hosted.plugin.manifest().id.as_str(), %error, "plugin failed to stop cleanly");
            }
            hosted.state = PluginState::Stopped;
        }
    }
}

impl Default for PluginHost {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use async_trait::async_trait;
    use ever_now_plugin_api::{
        Capability, Plugin, PluginContext, PluginError, PluginId, PluginManifest, PluginResult,
        PluginState, Registrar, Registration, ServiceId,
    };

    use super::PluginHost;

    const PAYMENTS: ServiceId = ServiceId::new("payments");

    /// A test plugin parameterised by what it provides and requires.
    struct TestPlugin {
        manifest: &'static PluginManifest,
        provides: &'static [ServiceId],
        requires: &'static [ServiceId],
    }

    #[async_trait]
    impl Plugin for TestPlugin {
        fn manifest(&self) -> &'static PluginManifest {
            self.manifest
        }
        fn provides(&self) -> &'static [ServiceId] {
            self.provides
        }
        fn requires(&self) -> &'static [ServiceId] {
            self.requires
        }
        async fn init(&self, _cx: &PluginContext) -> PluginResult<()> {
            Ok(())
        }
        fn register(&self, registrar: &mut Registrar<'_>) -> PluginResult<Vec<Registration>> {
            Ok(vec![registrar.page(format!("/{}", self.manifest.id))?])
        }
    }

    macro_rules! manifest {
        ($konst:ident, $id:literal) => {
            static $konst: PluginManifest = PluginManifest {
                id: PluginId::new($id),
                name: $id,
                version: "0.1.0",
                description: "test plugin",
                capabilities: &[Capability::PublicPage],
            };
        };
    }

    manifest!(AUCTION, "auction");
    manifest!(STRIPE, "payments-stripe");
    manifest!(FAKE, "payments-fake");

    fn auction() -> Arc<dyn Plugin> {
        Arc::new(TestPlugin {
            manifest: &AUCTION,
            provides: &[],
            requires: &[PAYMENTS],
        })
    }
    fn stripe() -> Arc<dyn Plugin> {
        Arc::new(TestPlugin {
            manifest: &STRIPE,
            provides: &[PAYMENTS],
            requires: &[],
        })
    }
    fn fake() -> Arc<dyn Plugin> {
        Arc::new(TestPlugin {
            manifest: &FAKE,
            provides: &[PAYMENTS],
            requires: &[],
        })
    }

    #[tokio::test]
    async fn a_provider_starts_before_its_consumer() {
        let mut host = PluginHost::new();
        host.add(auction()).unwrap(); // added first, must still start second
        host.add(stripe()).unwrap();

        let order = host.activation_order().unwrap();
        assert_eq!(
            order
                .iter()
                .copied()
                .map(PluginId::as_str)
                .collect::<Vec<_>>(),
            vec!["payments-stripe", "auction"],
            "the provider of `payments` must activate before the plugin requiring it"
        );

        host.start().await.unwrap();
        assert_eq!(host.state(AUCTION.id), Some(PluginState::Active));
        assert_eq!(host.registry().len(), 2);
    }

    /// The swap that ruling D21 is about: the consumer does not change, at all.
    #[tokio::test]
    async fn swapping_the_provider_changes_nothing_for_the_consumer() {
        let mut host = PluginHost::new();
        host.add(auction()).unwrap();
        host.add(fake()).unwrap(); // the fake provider, not Stripe

        host.start().await.unwrap();
        assert_eq!(host.state(AUCTION.id), Some(PluginState::Active));
        assert_eq!(host.state(FAKE.id), Some(PluginState::Active));
    }

    #[tokio::test]
    async fn a_missing_provider_fails_the_boot_by_name() {
        let mut host = PluginHost::new();
        host.add(auction()).unwrap(); // nothing provides `payments`

        let error = host.start().await.expect_err("must not boot");
        assert!(
            matches!(&error, PluginError::MissingService { service, .. } if service == "payments"),
            "got {error:?}"
        );
    }

    #[tokio::test]
    async fn two_providers_of_one_service_is_a_boot_error() {
        // Ambiguity must be refused at boot, not resolved by declaration order.
        let mut host = PluginHost::new();
        host.add(stripe()).unwrap();
        host.add(fake()).unwrap();
        let error = host.activation_order().expect_err("ambiguous provider");
        assert!(matches!(error, PluginError::Config { .. }), "got {error:?}");
    }

    #[tokio::test]
    async fn a_duplicate_plugin_id_is_refused() {
        let mut host = PluginHost::new();
        host.add(stripe()).unwrap();
        assert!(
            host.add(stripe()).is_err(),
            "duplicate ids make schemas and routes ambiguous"
        );
    }

    #[tokio::test]
    async fn stopping_withdraws_every_surface() {
        let mut host = PluginHost::new();
        host.add(auction()).unwrap();
        host.add(stripe()).unwrap();
        host.start().await.unwrap();
        assert_eq!(host.registry().len(), 2);

        host.stop().await;
        assert!(
            host.registry().is_empty(),
            "stopped plugins must contribute nothing"
        );
        assert_eq!(host.state(AUCTION.id), Some(PluginState::Stopped));
    }

    /// The standing guarantee behind "everything is a plugin": remove one and the rest still work.
    #[tokio::test]
    async fn removing_a_plugin_leaves_the_others_working() {
        let mut host = PluginHost::new();
        host.add(stripe()).unwrap(); // auction deliberately absent
        host.start().await.unwrap();

        assert_eq!(host.state(STRIPE.id), Some(PluginState::Active));
        assert_eq!(host.state(AUCTION.id), None, "not installed");
        assert_eq!(
            host.registry().len(),
            1,
            "the remaining plugin still contributes"
        );
    }
}

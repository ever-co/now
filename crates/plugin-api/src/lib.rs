// SPDX-License-Identifier: Apache-2.0
//! `ever-now-plugin-api` — the plugin contract.
//!
//! This is the crate every plugin implements and the host consumes, so it is deliberately the
//! smallest and most stable crate in the workspace. It depends on no other Ever Now crate except the
//! foundation (`ever-now-core`), and on no database, HTTP or runtime crate at all — which is what
//! lets a plugin's logic be unit-tested with no I/O in the build graph.
//!
//! # The shape of a plugin
//!
//! ```text
//! configure  → validate operator config      (sync, runs for every plugin before anything starts)
//! migrations → declare owned schema + SQL    (data; the db tier applies it)
//! init       → build clients, resolve deps   (async, fallible — everything risky happens here)
//! register   → contribute routes/pages/jobs  (sync bookkeeping, never I/O)
//! stop       → release                       (async; contributions are revoked by the host)
//! ```
//!
//! Two properties are enforced rather than documented:
//!
//! - **A plugin cannot contribute a surface it did not declare a capability for.** The registrar
//!   checks every contribution against the manifest.
//! - **A contribution disappears when its token is dropped.** That is what makes disabling a
//!   plugin a real operation instead of a restart.
//!
//! # What a plugin cannot do
//!
//! Move money. A plugin may *propose* a [`ever_now_core::MoneyCommand`] if it declares
//! [`Capability::MoneyPropose`]; the core executes it. This is the single most important boundary
//! in the system, and it is why the money vocabulary lives in the foundation tier where the
//! contract can name it without being able to act on it.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

pub mod effect;
pub mod error;
pub mod manifest;
pub mod migration;
pub mod registry;

use std::sync::Arc;

use async_trait::async_trait;

pub use effect::{Effect, Effects};
pub use error::{PluginError, PluginResult};
pub use manifest::{Capability, PluginId, PluginManifest, ServiceId};
pub use migration::{Migration, MigrationSet};
pub use registry::{Contribution, PluginState, Registrar, Registration, Registry};

/// What the host gives a plugin at initialisation.
///
/// Intentionally thin at this stage of the build: it carries identity and configuration. The
/// database handle, the event publisher, the job queue and the HTTP client arrive with the tiers
/// that implement them, each gated on the matching capability.
///
/// Adding a field here is an architectural act — it widens what every plugin can reach — so the
/// type is deliberately awkward to extend casually.
#[derive(Debug, Clone)]
pub struct PluginContext {
    plugin: PluginId,
    config: serde_json::Value,
}

impl PluginContext {
    /// Builds a context for one plugin.
    #[must_use]
    pub fn new(plugin: PluginId, config: serde_json::Value) -> Self {
        Self { plugin, config }
    }

    /// Which plugin this context belongs to.
    #[must_use]
    pub const fn plugin(&self) -> PluginId {
        self.plugin
    }

    /// The operator-supplied configuration for this plugin.
    #[must_use]
    pub const fn config(&self) -> &serde_json::Value {
        &self.config
    }
}

/// An Ever Now plugin.
///
/// Object-safe by construction: the host holds `Arc<dyn Plugin>`, which is what allows the plugin
/// set to be assembled at the composition root and varied by feature flag. A test in this crate
/// pins that property, because losing it would be a compile error a long way from its cause.
#[async_trait]
pub trait Plugin: Send + Sync + 'static {
    /// Compile-time identity and declared capabilities.
    fn manifest(&self) -> &'static PluginManifest;

    /// Services this plugin provides to others, e.g. `payments`.
    fn provides(&self) -> &'static [ServiceId] {
        &[]
    }

    /// Services this plugin needs before it can start.
    ///
    /// The host resolves these into an activation order and fails the boot — naming the missing
    /// service, or printing the cycle — rather than starting a plugin whose dependency is absent.
    /// Note that a plugin never names another *plugin* here: that is what keeps providers
    /// swappable.
    fn requires(&self) -> &'static [ServiceId] {
        &[]
    }

    /// The schema and migrations this plugin owns. `None` means it stores nothing.
    fn migrations(&self) -> Option<MigrationSet> {
        None
    }

    /// Validates operator configuration.
    ///
    /// Runs for **every** plugin before **any** plugin starts, so a misconfiguration fails the
    /// boot before half the system is running.
    ///
    /// # Errors
    /// [`PluginError::Config`] when the configuration is missing or invalid.
    fn configure(&self, config: &serde_json::Value) -> PluginResult<()> {
        let _ = config;
        Ok(())
    }

    /// JSON Schema for [`Plugin::configure`], surfaced by `ever-now-admin plugins dump` and the admin app.
    ///
    /// Optional, but a plugin with configuration and no schema is undocumented configuration —
    /// the operator finds out what is valid by restarting until it boots.
    fn config_schema(&self) -> Option<serde_json::Value> {
        None
    }

    /// One-time asynchronous initialisation: build clients, warm caches, resolve services.
    ///
    /// Everything fallible belongs here rather than in [`Plugin::register`], so that a failure
    /// happens before any surface is exposed.
    ///
    /// # Errors
    /// [`PluginError::Init`] if the plugin cannot start.
    async fn init(&self, cx: &PluginContext) -> PluginResult<()>;

    /// Contributes routes, pages, subscriptions, jobs and gates.
    ///
    /// Synchronous and I/O-free by design: registration is bookkeeping. Each call returns a
    /// [`Registration`] the plugin must hold — dropping it withdraws the contribution.
    ///
    /// # Errors
    /// [`PluginError::Forbidden`] if a contribution exceeds the declared capabilities.
    fn register(&self, registrar: &mut Registrar<'_>) -> PluginResult<Vec<Registration>>;

    /// Releases resources. The host revokes the plugin's registrations separately.
    ///
    /// # Errors
    /// [`PluginError::Init`] if shutdown fails in a way the operator must know about.
    async fn stop(&self) -> PluginResult<()> {
        Ok(())
    }
}

/// A boxed plugin, as the host stores it.
pub type BoxedPlugin = Arc<dyn Plugin>;

#[cfg(test)]
mod tests {
    use async_trait::async_trait;
    use serde_json::json;

    use super::{
        BoxedPlugin, Capability, Plugin, PluginContext, PluginError, PluginId, PluginManifest,
        PluginResult, PluginState, Registrar, Registration, Registry,
    };

    static MANIFEST: PluginManifest = PluginManifest {
        id: PluginId::new("hello"),
        name: "Hello",
        version: "0.1.0",
        description: "The reference plugin.",
        capabilities: &[Capability::PublicPage],
    };

    struct Hello;

    #[async_trait]
    impl Plugin for Hello {
        fn manifest(&self) -> &'static PluginManifest {
            &MANIFEST
        }

        async fn init(&self, _cx: &PluginContext) -> PluginResult<()> {
            Ok(())
        }

        fn register(&self, registrar: &mut Registrar<'_>) -> PluginResult<Vec<Registration>> {
            Ok(vec![registrar.page("/hello")?])
        }
    }

    /// The host stores plugins as trait objects so the composition root can vary the set by
    /// feature flag. If this stops compiling, the failure surfaces far from its cause — hence a
    /// dedicated test.
    #[test]
    fn a_plugin_is_dyn_compatible() {
        let plugin: BoxedPlugin = std::sync::Arc::new(Hello);
        assert_eq!(plugin.manifest().id.as_str(), "hello");
        assert!(
            plugin.migrations().is_none(),
            "the default is to own no storage"
        );
    }

    #[tokio::test]
    async fn a_plugin_registers_what_it_declared_and_withdraws_it_on_drop() {
        let registry = Registry::new();
        let plugin = Hello;
        let cx = PluginContext::new(MANIFEST.id, json!({}));

        plugin
            .configure(cx.config())
            .expect("default configure accepts anything");
        plugin.init(&cx).await.expect("init");

        {
            let mut registrar = Registrar::new(
                MANIFEST.id,
                MANIFEST.capabilities,
                &registry,
                PluginState::Initialised,
            );
            let _tokens = plugin.register(&mut registrar).expect("register");
            assert_eq!(
                registry.len(),
                1,
                "the page is live while the token is held"
            );
        }
        assert!(
            registry.is_empty(),
            "dropping the tokens withdraws the page"
        );

        plugin.stop().await.expect("stop");
    }

    #[test]
    fn a_plugin_cannot_contribute_beyond_its_manifest() {
        // Hello declares PublicPage only. Asking for a Gate must be refused by the registrar,
        // not by review.
        let registry = Registry::new();
        let mut registrar = Registrar::new(
            MANIFEST.id,
            MANIFEST.capabilities,
            &registry,
            PluginState::Initialised,
        );
        let error = registrar
            .add(super::Contribution::Gate {
                action: "time.bid".into(),
            })
            .expect_err("undeclared capability");
        assert!(
            matches!(error, PluginError::Forbidden { .. }),
            "got {error:?}"
        );
    }
}

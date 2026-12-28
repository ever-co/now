// SPDX-License-Identifier: Apache-2.0
//! `ever-now-plugin-hello` — the reference plugin.
//!
//! This plugin does almost nothing on purpose. It exists to be the **executable example of the
//! contract**: the smallest complete implementation, kept forever, exercised by the host's tests,
//! and the thing a plugin author copies.
//!
//! It is also the control for the standing guarantee behind "everything is a plugin": if `hello`
//! can be deleted from the composition root and the build stays green, the seam is real. That is
//! easy to claim and easy to lose, so it is a test rather than a promise.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

use async_trait::async_trait;
use ever_now_plugin_api::{
    Capability, Plugin, PluginContext, PluginError, PluginId, PluginManifest, PluginResult,
    Registrar, Registration,
};
use tracing::info;

/// This plugin's compile-time identity.
///
/// One id, many derivations: the crate `ever-now-plugin-hello`, the schema `p_hello`, the feature
/// `plugin-hello` and the route prefix `/p/hello` all come from `hello`.
pub static MANIFEST: PluginManifest = PluginManifest {
    id: PluginId::new("hello"),
    name: "Hello",
    version: "0.1.0",
    description: "The reference plugin: the smallest complete implementation of the contract.",
    // Declare exactly what is used, and nothing else. The registrar denies the rest.
    capabilities: &[Capability::PublicPage],
};

/// The reference plugin.
#[derive(Debug, Default)]
pub struct HelloPlugin {
    greeting: std::sync::Mutex<String>,
}

impl HelloPlugin {
    /// Builds the plugin with its default greeting.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The greeting resolved at configuration time.
    #[must_use]
    pub fn greeting(&self) -> String {
        self.greeting
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

#[async_trait]
impl Plugin for HelloPlugin {
    fn manifest(&self) -> &'static PluginManifest {
        &MANIFEST
    }

    /// Accepts `{"greeting": "..."}`, or nothing at all.
    ///
    /// Shows the intended shape: validate here, where a bad value fails the boot with a message
    /// naming the plugin — never later, where it fails a request.
    fn configure(&self, config: &serde_json::Value) -> PluginResult<()> {
        let greeting = match config.get("greeting") {
            None | Some(serde_json::Value::Null) => "hello".to_owned(),
            Some(serde_json::Value::String(text)) if !text.trim().is_empty() => text.clone(),
            Some(other) => {
                return Err(PluginError::config(
                    MANIFEST.id,
                    format!("`greeting` must be a non-empty string, got {other}"),
                ));
            }
        };
        *self
            .greeting
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = greeting;
        Ok(())
    }

    fn config_schema(&self) -> Option<serde_json::Value> {
        Some(serde_json::json!({
            "type": "object",
            "properties": { "greeting": { "type": "string", "minLength": 1 } },
            "additionalProperties": false
        }))
    }

    async fn init(&self, cx: &PluginContext) -> PluginResult<()> {
        info!(plugin = cx.plugin().as_str(), "hello plugin initialised");
        Ok(())
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> PluginResult<Vec<Registration>> {
        // A page IS a plugin contribution — this one line is the whole mechanism.
        Ok(vec![registrar.page("/hello")?])
    }
}

#[cfg(test)]
mod tests {
    use ever_now_plugin_api::{Plugin, PluginContext, PluginState, Registrar, Registry};
    use serde_json::json;

    use super::{HelloPlugin, MANIFEST};

    #[test]
    fn default_configuration_is_accepted() {
        let plugin = HelloPlugin::new();
        plugin.configure(&json!({})).expect("empty config is valid");
        assert_eq!(plugin.greeting(), "hello");
    }

    #[test]
    fn a_supplied_greeting_is_used() {
        let plugin = HelloPlugin::new();
        plugin
            .configure(&json!({ "greeting": "bonjour" }))
            .expect("valid");
        assert_eq!(plugin.greeting(), "bonjour");
    }

    #[test]
    fn an_invalid_greeting_fails_configuration_not_a_request() {
        let plugin = HelloPlugin::new();
        assert!(
            plugin.configure(&json!({ "greeting": 42 })).is_err(),
            "wrong type"
        );
        assert!(
            plugin.configure(&json!({ "greeting": "  " })).is_err(),
            "blank"
        );
    }

    #[tokio::test]
    async fn it_contributes_exactly_one_page() {
        let registry = Registry::new();
        let plugin = HelloPlugin::new();
        plugin
            .init(&PluginContext::new(MANIFEST.id, json!({})))
            .await
            .expect("init");

        let mut registrar = Registrar::new(
            MANIFEST.id,
            MANIFEST.capabilities,
            &registry,
            PluginState::Initialised,
        );
        let tokens = plugin.register(&mut registrar).expect("register");
        assert_eq!(tokens.len(), 1);
        assert_eq!(registry.len(), 1);
    }
}

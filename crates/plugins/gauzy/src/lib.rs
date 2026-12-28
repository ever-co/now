// SPDX-License-Identifier: Apache-2.0
//! The Gauzy connector (spec 041, ruling D125): one time feed per seller into the seller's own
//! Gauzy. A plugin, like everything else.
//!
//! # What it does
//!
//! A seller — a workspace, or an account without one — connects its Gauzy organisation with the
//! refresh token of a dedicated connector user (OP-041-1), and maps its accounts, team members and
//! agent instances to Gauzy employees. From then on every sold slot (and, once Feature 039 publishes
//! `usage.accepted`, every accepted usage version) becomes a Gauzy manual time log under this
//! product's source (`ever_now_gauzy_client::TIME_LOG_SOURCE`) — once, and corrected in place when a
//! later version changes it.
//!
//! - [`intake`] reads committed outbox rows and builds **records** ([`record`]).
//! - [`layout`] decides each record's interval so no two logs of one employee overlap — Gauzy
//!   deletes overlapped time on a manual write.
//! - [`writer`] writes them through `ever-now-gauzy-client`, keyed so nothing is created twice.
//! - [`store`] holds the connections, the employee map and the record-key → time-log map.
//! - [`seal`] keeps the connector user's credential encrypted under `EVER_NOW_GAUZY_SECRET_KEY`.
//! - [`connect`] runs the test call a connection must pass before anything is stored.
//! - [`employees`] lists the organisation's employees through a stored connection, for the
//!   console's mapping picker.
//!
//! # What it is not
//!
//! Not a provider-site ↔ Gauzy path (there is none), not Gauzy → Ever Now sync, not invoices
//! (OP-041-5). It writes only the seller's own time; no buyer identity reaches Gauzy (D86).
//!
//! # On, off, and dormant
//!
//! The plugin is OFF unless the deployment sets `EVER_NOW_GAUZY=1` ([`Settings::from_env`]): off, it
//! mounts no route and runs no loop (constitution I — and FR-004's "zero bytes" is the console's
//! half, phase B). On without `EVER_NOW_GAUZY_SECRET_KEY`, it is dormant: its routes answer, connecting
//! is refused with a sentence naming the key, and the worker writes nothing (constitution VIII:
//! an optional service is additive). Connecting a seller's PRODUCTION Gauzy is an operator decision
//! made outside this repository; tests write only to the fake Gauzy in
//! `ever-now-gauzy-client/fake` (FR-013).

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

pub mod connect;
pub mod employees;
pub mod intake;
pub mod layout;
pub mod record;
pub mod seal;
pub mod store;
pub mod writer;

use std::sync::Arc;

use ever_now_core::EverNowError;
use ever_now_plugin_api::{
    Capability, Migration, MigrationSet, Plugin, PluginContext, PluginManifest, PluginResult,
    Registrar, Registration,
};

pub use crate::seal::{CredentialKey, Keys};
pub use ever_now_gauzy_client::{Reach, Transport};

/// This plugin's compile-time identity.
pub static MANIFEST: PluginManifest = PluginManifest {
    id: ever_now_plugin_api::PluginId::new("gauzy"),
    name: "Gauzy connector",
    version: "0.1.0",
    description: "One time feed per seller: sold time becomes logs in the seller's own Gauzy.",
    capabilities: &[
        Capability::DbOwnSchema,
        Capability::DbReadCore,
        Capability::HttpOutbound,
    ],
};

/// Every migration this plugin owns.
pub static MIGRATIONS: &[Migration] = &[
    Migration {
        version: 20_261_031_120_000,
        name: "gauzy_schema",
        sql: include_str!("../migrations/20261031120000_gauzy_schema.sql"),
    },
    Migration {
        version: 20_261_101_090_000,
        name: "gauzy_blocked_by_existing_time",
        sql: include_str!("../migrations/20261101090000_gauzy_blocked_by_existing_time.sql"),
    },
];

/// The variable that switches the plugin on.
pub const ENABLE_ENV: &str = "EVER_NOW_GAUZY";
/// The development door: plain `http` to a Gauzy on loopback (the fake a test or a local stack
/// runs). Off by default; the binaries refuse it on a production posture (the API unless it binds
/// loopback, the worker unless `EVER_NOW_DEMO_MODE=1`). Private ranges stay refused either way.
pub const LOOPBACK_ENV: &str = "EVER_NOW_GAUZY_ALLOW_LOOPBACK";

/// The deployment's Gauzy posture, read ONCE at boot by the API and the worker alike.
#[derive(Debug, Clone)]
pub struct Settings {
    /// The sealing keys, or `None` (dormant: connecting refused, nothing written).
    pub keys: Option<seal::Keys>,
    /// The one HTTP transport every Gauzy call goes through: the reach rules, no redirects, no
    /// proxy, pooled connections, a timeout.
    pub transport: Transport,
    /// The access tokens this process keeps between employee reads ([`employees::list`]), so a
    /// console reloaded often does not rotate the seller's refresh token on every load. Shared by
    /// every clone of these settings.
    pub tokens: Arc<writer::Tokens>,
    /// The employee reads this process may run at once ([`employees::READS_AT_ONCE`]).
    pub employee_reads: Arc<tokio::sync::Semaphore>,
}

impl Settings {
    /// On, with these keys and this reach.
    ///
    /// # Errors
    /// A sentence when the TLS stack cannot be initialised.
    pub fn new(keys: Option<seal::Keys>, reach: Reach) -> Result<Self, String> {
        Ok(Self {
            keys,
            transport: Transport::new(reach).map_err(|error| error.to_string())?,
            tokens: Arc::default(),
            employee_reads: Arc::new(tokio::sync::Semaphore::new(employees::READS_AT_ONCE)),
        })
    }

    /// The key that seals, when there is one.
    #[must_use]
    pub fn sealing_key(&self) -> Option<&CredentialKey> {
        self.keys.as_ref().map(|keys| &*keys.current)
    }

    /// Reads `EVER_NOW_GAUZY`, the two keys and the loopback door. `Ok(None)` when the plugin is off.
    ///
    /// # Errors
    /// A sentence when a value is malformed — a deployment that meant to configure the connector
    /// finds out at boot, not at first connect.
    pub fn from_env() -> Result<Option<Self>, String> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    /// [`Self::from_env`] over a lookup, for the tests and the binaries' boot checks.
    ///
    /// # Errors
    /// As [`Self::from_env`].
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Option<Self>, String> {
        let flag = |name: &str| -> Result<bool, String> {
            match get(name).as_deref().map(str::trim) {
                None | Some("" | "0") => Ok(false),
                Some("1") => Ok(true),
                Some(other) => Err(format!(
                    "{name} must be 1 (on) or unset (off), got `{other}`"
                )),
            }
        };
        if !flag(ENABLE_ENV)? {
            return Ok(None);
        }
        let key = |name: &str| -> Result<Option<CredentialKey>, String> {
            match get(name) {
                Some(value) if !value.trim().is_empty() => {
                    CredentialKey::from_base64_named(&value, name).map(Some)
                }
                _ => Ok(None),
            }
        };
        let keys = match (key(seal::KEY_ENV)?, key(seal::PREVIOUS_KEY_ENV)?) {
            (Some(current), previous) => Some(seal::Keys {
                current: Arc::new(current),
                previous: previous.map(Arc::new),
            }),
            (None, Some(_)) => {
                return Err(format!(
                    "{} is set without {}: the previous key only opens credentials while they are \
                     re-sealed under the current one",
                    seal::PREVIOUS_KEY_ENV,
                    seal::KEY_ENV
                ));
            }
            (None, None) => None,
        };
        let reach = if flag(LOOPBACK_ENV)? {
            Reach::WITH_LOOPBACK
        } else {
            Reach::PUBLIC
        };
        Self::new(keys, reach).map(Some)
    }
}

/// The Gauzy plugin. `enabled` is the deployment's [`Settings`] decision; the schema exists either
/// way (migrations are discovered through the host), and nothing else does unless it is on.
#[derive(Debug, Default)]
pub struct GauzyPlugin {
    enabled: bool,
}

impl GauzyPlugin {
    /// A plugin instance, on or off.
    #[must_use]
    pub fn new(enabled: bool) -> Self {
        Self { enabled }
    }
}

#[async_trait::async_trait]
impl Plugin for GauzyPlugin {
    fn manifest(&self) -> &'static PluginManifest {
        &MANIFEST
    }

    fn migrations(&self) -> Option<MigrationSet> {
        Some(MigrationSet {
            schema: "p_gauzy",
            migrations: MIGRATIONS,
        })
    }

    async fn init(&self, _cx: &PluginContext) -> PluginResult<()> {
        Ok(())
    }

    /// Off: nothing. On: the committed facts it consumes, declared where an operator can read them.
    fn register(&self, registrar: &mut Registrar<'_>) -> PluginResult<Vec<Registration>> {
        if !self.enabled {
            return Ok(vec![]);
        }
        intake::CONSUMED
            .iter()
            .map(|event_type| registrar.subscribe(*event_type))
            .collect()
    }
}

pub(crate) fn upstream(error: impl core::fmt::Display) -> EverNowError {
    EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use ever_now_plugin_api::{Plugin, PluginContext, PluginState, Registrar, Registry};

    use super::{GauzyPlugin, MANIFEST, Settings};

    fn lookup(values: &[(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        let values = values.to_vec();
        move |name| {
            values
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        }
    }

    const KEY: &str = "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=";

    #[test]
    fn the_plugin_is_off_unless_switched_on_and_a_bad_switch_stops_the_boot() {
        assert!(Settings::from_lookup(lookup(&[])).unwrap().is_none());
        assert!(
            Settings::from_lookup(lookup(&[("EVER_NOW_GAUZY", "0")]))
                .unwrap()
                .is_none()
        );
        let on = Settings::from_lookup(lookup(&[("EVER_NOW_GAUZY", "1")])).unwrap();
        assert!(
            on.as_ref().is_some_and(|settings| settings.keys.is_none()),
            "on, dormant without a key"
        );
        assert!(Settings::from_lookup(lookup(&[("EVER_NOW_GAUZY", "yes")])).is_err());
        let bad_key = [
            ("EVER_NOW_GAUZY", "1"),
            ("EVER_NOW_GAUZY_SECRET_KEY", "c2hvcnQ="),
        ];
        assert!(Settings::from_lookup(lookup(&bad_key)).is_err());
        // A previous key with no current one is a rotation with nothing to rotate to.
        let orphan = [
            ("EVER_NOW_GAUZY", "1"),
            ("EVER_NOW_GAUZY_SECRET_KEY_PREVIOUS", KEY),
        ];
        assert!(Settings::from_lookup(lookup(&orphan)).is_err());
    }

    #[test]
    fn loopback_is_closed_unless_the_development_door_is_opened() {
        let off = Settings::from_lookup(lookup(&[("EVER_NOW_GAUZY", "1")]))
            .unwrap()
            .unwrap();
        assert!(!off.transport.reach().allows_loopback());
        // The control: the explicit door opens it, and only the value 1 does.
        let open = [
            ("EVER_NOW_GAUZY", "1"),
            ("EVER_NOW_GAUZY_ALLOW_LOOPBACK", "1"),
        ];
        let on = Settings::from_lookup(lookup(&open)).unwrap().unwrap();
        assert!(on.transport.reach().allows_loopback());
        let typo = [
            ("EVER_NOW_GAUZY", "1"),
            ("EVER_NOW_GAUZY_ALLOW_LOOPBACK", "true"),
        ];
        assert!(Settings::from_lookup(lookup(&typo)).is_err());
    }

    #[tokio::test]
    async fn off_contributes_nothing_and_on_declares_what_it_consumes() {
        for (enabled, expected) in [(false, 0), (true, 4)] {
            let registry = Registry::new();
            let plugin = GauzyPlugin::new(enabled);
            plugin
                .init(&PluginContext::new(MANIFEST.id, serde_json::json!({})))
                .await
                .expect("init");
            let mut registrar = Registrar::new(
                MANIFEST.id,
                MANIFEST.capabilities,
                &registry,
                PluginState::Initialised,
            );
            let tokens = plugin.register(&mut registrar).expect("register");
            assert_eq!(tokens.len(), expected, "enabled = {enabled}");
            assert_eq!(registry.len(), expected);
        }
    }
}

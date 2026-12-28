// SPDX-License-Identifier: Apache-2.0
//! The embedded assistant (spec 021), over the model-gateway contract.
//!
//! # What exists, and what does not yet
//!
//! This crate is the assistant's **schema and its registration**: the `p_assistant` tables, the Rust
//! row types that read them, the configuration that decides whether the assistant exists in a
//! process, and the plugin the composition root adds. It serves no route, runs no job and calls no
//! model. The modules below are the homes of the work that does — conversations, spend, previews,
//! deletion and model attempts — declared with their row types so each can be filled in on its own.
//!
//! # Dark by default
//!
//! [`AssistantPlugin`] always contributes its schema, so a database is the same shape whether or not
//! a deployment has switched the assistant on, and switching it on later is not a migration. Beyond
//! the schema it contributes nothing unless [`Mount::On`]: the switch is exactly `1`, the assistant
//! has a key of its own, and the gateway built from that key exists. Anything else is
//! [`Mount::Off`], with the reason, and [`AssistantPlugin::assistant`] is `None` — which is the only
//! way any later surface can reach the assistant at all.
//!
//! **The switch is the API's, not the web shell's.** A signed-in page keeps the server-rendered
//! assistant shell with its reserved geometry whatever this switch says, because D105 kept D65
//! consequence 1 for every route a signed-in reader loads. AGENTS §2 ("a disabled plugin must ship
//! zero bytes") and draft spec 021 FR122 would take it away when the assistant is off; the filed
//! rulings keep it, and which one governs is an open question, not a default to build.
//! So do not gate the web shell on this switch until that is ruled.
//!
//! # It does not depend on `OpenRouter`
//!
//! `assistant` and `model-openrouter` are both T4 plugins, and `tools/check-crate-tiers.mjs` fails
//! the build on an edge between them. The composition root builds the gateway and hands it in as
//! `Arc<dyn ModelGateway>`, the same way it hands the moderation screen its gateway.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

use std::sync::Arc;

use ever_now_core::EverNowError;
use ever_now_model_gateway_api::ModelGateway;
use ever_now_plugin_api::{
    Capability, Migration, MigrationSet, Plugin, PluginContext, PluginId, PluginManifest,
    PluginResult, Registrar, Registration,
};

use crate::config::{AssistantConfig, KeyCheck, Switch};

/// A closed set of values stored as `TEXT` under a `CHECK (… IN (…))`.
///
/// One definition of the spelling, so the Rust side and the database cannot disagree about a value
/// without `tests/schema.rs` — which compares every `ALL` with the literals Postgres reports for
/// that column's CHECK — going red.
macro_rules! stored_enum {
    (
        $(#[$meta:meta])*
        $name:ident {
            $( $(#[$variant_meta:meta])* $variant:ident => $text:literal ),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name {
            $( $(#[$variant_meta])* $variant ),+
        }

        impl $name {
            /// Every value, in declaration order.
            pub const ALL: &'static [Self] = &[$( Self::$variant ),+];

            /// The stored spelling.
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self {
                    $( Self::$variant => $text ),+
                }
            }

            /// Parses the stored spelling. No fallback: an unknown value is refused, not guessed.
            #[must_use]
            pub fn parse(value: &str) -> Option<Self> {
                match value {
                    $( $text => Some(Self::$variant), )+
                    _ => None,
                }
            }
        }
    };
}

pub mod attempts;
pub mod budget;
pub mod checks;
pub mod config;
pub mod conversations;
pub mod deletion;
pub mod previews;

pub use checks::Refusal;

/// The schema every table in this crate lives in (D70, proposal P-021-04).
pub const SCHEMA: &str = "p_assistant";

/// The pattern every opaque id in the schema is checked against: a ULID.
pub const OPAQUE_ID_PATTERN: &str = "^[0-9A-HJKMNP-TV-Z]{26}$";

/// This plugin's compile-time identity.
pub static MANIFEST: PluginManifest = PluginManifest {
    id: PluginId::new("assistant"),
    name: "Assistant",
    version: "0.1.0",
    description: "The embedded assistant for signed-in accounts (spec 021).",
    capabilities: &[Capability::DbOwnSchema],
};

/// Every migration this plugin owns.
pub static MIGRATIONS: &[Migration] = &[Migration {
    version: 20_260_917_180_000,
    name: "assistant_schema",
    sql: include_str!("../migrations/20260917180000_assistant_schema.sql"),
}];

/// Why the assistant is not serving in this process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OffReason {
    /// [`config::ENABLED_ENV`] is not `1`. The default.
    SwitchedOff,
    /// Switched on, but [`config::API_KEY_ENV`] is unset.
    NoKey,
    /// Switched on, but its key is the moderation screen's (D104 binding constraint 4).
    SharesModerationKey,
    /// Switched on with a key of its own, but no gateway could be built from it.
    NoGateway,
}

impl OffReason {
    /// A stable identifier for the boot log.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SwitchedOff => "switched_off",
            Self::NoKey => "no_key",
            Self::SharesModerationKey => "shares_moderation_key",
            Self::NoGateway => "no_gateway",
        }
    }
}

/// Whether the assistant serves in this process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mount {
    /// It does not, and why.
    Off(OffReason),
    /// It does.
    On,
}

/// The assistant, as the surfaces that serve it will hold it. Exists only when [`Mount::On`].
#[derive(Debug, Clone)]
pub struct Assistant {
    gateway: Arc<dyn ModelGateway>,
    site_cap_micros: i64,
}

impl Assistant {
    /// The gateway built from the assistant's own key.
    #[must_use]
    pub fn gateway(&self) -> &Arc<dyn ModelGateway> {
        &self.gateway
    }

    /// This environment's site-wide daily spend cap, in USD micros (D106).
    #[must_use]
    pub const fn site_cap_micros(&self) -> i64 {
        self.site_cap_micros
    }
}

/// The assistant plugin.
#[derive(Debug)]
pub struct AssistantPlugin {
    config: AssistantConfig,
    mount: Mount,
    assistant: Option<Assistant>,
}

impl AssistantPlugin {
    /// Composes the plugin from its configuration, the key situation and the gateway the root built.
    ///
    /// The root builds a gateway only for a switched-on assistant with a key of its own; this
    /// decides again from all three rather than trusting that, so a gateway handed in by mistake
    /// to a switched-off process still mounts nothing.
    #[must_use]
    pub fn compose(
        config: AssistantConfig,
        key: KeyCheck,
        gateway: Option<Arc<dyn ModelGateway>>,
    ) -> Self {
        let mount = match (config.switch(), key, gateway.is_some()) {
            (Switch::Off, _, _) => Mount::Off(OffReason::SwitchedOff),
            (Switch::On, KeyCheck::Missing, _) => Mount::Off(OffReason::NoKey),
            (Switch::On, KeyCheck::SharesModerationKey, _) => {
                Mount::Off(OffReason::SharesModerationKey)
            }
            (Switch::On, KeyCheck::Dedicated, false) => Mount::Off(OffReason::NoGateway),
            (Switch::On, KeyCheck::Dedicated, true) => Mount::On,
        };
        let assistant = match (mount, gateway) {
            (Mount::On, Some(gateway)) => Some(Assistant {
                gateway,
                site_cap_micros: config.site_cap_micros(),
            }),
            _ => None,
        };
        Self {
            config,
            mount,
            assistant,
        }
    }

    /// A plugin that is off: the schema and nothing else.
    #[must_use]
    pub fn off(config: AssistantConfig) -> Self {
        Self::compose(config, KeyCheck::Missing, None)
    }

    /// Whether the assistant serves in this process.
    #[must_use]
    pub const fn mount(&self) -> Mount {
        self.mount
    }

    /// The configuration it was composed from.
    #[must_use]
    pub const fn config(&self) -> &AssistantConfig {
        &self.config
    }

    /// The assistant, or `None` when it is off — the one handle a serving surface can hold.
    #[must_use]
    pub fn assistant(&self) -> Option<Assistant> {
        self.assistant.clone()
    }
}

#[async_trait::async_trait]
impl Plugin for AssistantPlugin {
    fn manifest(&self) -> &'static PluginManifest {
        &MANIFEST
    }

    /// Always contributed, on or off: the database is one shape whatever the switch says.
    fn migrations(&self) -> Option<MigrationSet> {
        Some(MigrationSet {
            schema: SCHEMA,
            migrations: MIGRATIONS,
        })
    }

    async fn init(&self, _cx: &PluginContext) -> PluginResult<()> {
        Ok(())
    }

    /// No surface. Off, there is never one; on, the surfaces are mounted by the HTTP layer from
    /// [`AssistantPlugin::assistant`], which is `None` whenever this plugin is off.
    fn register(&self, _registrar: &mut Registrar<'_>) -> PluginResult<Vec<Registration>> {
        Ok(vec![])
    }
}

/// A database failure, as the rest of the workspace reports one.
pub(crate) fn upstream(error: impl core::fmt::Display) -> EverNowError {
    EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}

/// A stored value outside its closed set: the schema's CHECK and this crate disagree.
pub(crate) fn unknown(column: &str, value: &str) -> EverNowError {
    EverNowError::Internal(format!(
        "{SCHEMA}.{column} holds {value:?}, which this build does not know"
    ))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use async_trait::async_trait;
    use ever_now_model_gateway_api::{ChatRequest, ChatResponse, GatewayError, ModelGateway};
    use ever_now_plugin_api::Plugin;

    use super::{AssistantPlugin, MIGRATIONS, Mount, OffReason, SCHEMA};
    use crate::config::{AssistantConfig, KeyCheck};

    #[derive(Debug)]
    struct NeverCalled;

    #[async_trait]
    impl ModelGateway for NeverCalled {
        async fn chat(&self, _request: &ChatRequest) -> Result<ChatResponse, GatewayError> {
            panic!("composition must never call the gateway");
        }
    }

    fn config(switch: Option<&str>) -> AssistantConfig {
        let switch = switch.map(str::to_owned);
        AssistantConfig::from_lookup(move |name| {
            (name == crate::config::ENABLED_ENV)
                .then(|| switch.clone())
                .flatten()
        })
        .unwrap()
    }

    fn gateway() -> Arc<dyn ModelGateway> {
        Arc::new(NeverCalled)
    }

    #[test]
    fn it_mounts_only_when_switched_on_with_a_key_and_a_gateway_of_its_own() {
        let on = AssistantPlugin::compose(config(Some("1")), KeyCheck::Dedicated, Some(gateway()));
        assert_eq!(on.mount(), Mount::On);
        assert!(on.assistant().is_some());
        assert_eq!(on.assistant().unwrap().site_cap_micros(), 50_000_000);

        let cases = [
            (None, KeyCheck::Dedicated, true, OffReason::SwitchedOff),
            (
                Some("true"),
                KeyCheck::Dedicated,
                true,
                OffReason::SwitchedOff,
            ),
            (Some("1"), KeyCheck::Missing, true, OffReason::NoKey),
            (
                Some("1"),
                KeyCheck::SharesModerationKey,
                true,
                OffReason::SharesModerationKey,
            ),
            (Some("1"), KeyCheck::Dedicated, false, OffReason::NoGateway),
        ];
        for (switch, key, with_gateway, reason) in cases {
            let plugin = AssistantPlugin::compose(config(switch), key, with_gateway.then(gateway));
            assert_eq!(plugin.mount(), Mount::Off(reason), "{switch:?} {key:?}");
            assert!(
                plugin.assistant().is_none(),
                "an assistant that is off must hand out no handle: {reason:?}"
            );
        }
    }

    #[test]
    fn the_schema_is_contributed_whether_or_not_it_is_switched_on() {
        for plugin in [
            AssistantPlugin::off(config(None)),
            AssistantPlugin::compose(config(Some("1")), KeyCheck::Dedicated, Some(gateway())),
        ] {
            let set = plugin.migrations().expect("a migration set");
            assert_eq!(set.schema, SCHEMA);
            assert_eq!(set.schema, "p_assistant");
            assert_eq!(set.migrations.len(), MIGRATIONS.len());
            assert!(set.is_well_ordered());
        }
    }

    #[test]
    fn the_migration_is_the_file_it_names() {
        let [migration] = MIGRATIONS else {
            panic!("one migration defines every p_assistant table");
        };
        assert_eq!(migration.version, 20_260_917_180_000);
        assert!(
            migration
                .sql
                .contains("CREATE SCHEMA IF NOT EXISTS p_assistant;")
        );
    }
}

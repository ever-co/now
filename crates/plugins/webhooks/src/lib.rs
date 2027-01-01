// SPDX-License-Identifier: Apache-2.0
//! Outbound webhooks (spec 020 US3). A plugin, like everything else.
//!
//! # What this crate is and is not
//!
//! It is the **fan-out and the signature**: committed outbox rows become delivery rows addressed to
//! the endpoints that asked for that event type, each signed so the receiver can verify it with a
//! library that is not ours. It is deliberately NOT the HTTP client — the sender lives in the
//! worker, where every other outbound call already lives, so this crate stays testable without a
//! socket and a receiver's outage cannot stall a database transaction.
//!
//! # The claim, and why the fan-out is idempotent
//!
//! `p_webhooks.delivery` is unique on `(endpoint_id, outbox_id)`. The pass INSERTs that pair and
//! treats a conflict as "somebody else owns this" — exactly the discipline `p_notify.done` uses
//! one lane over. Three worker replicas running the same pass produce one delivery per endpoint
//! per event, and a pass that crashes mid-way leaves the rows it claimed, which the sender then
//! picks up.
//!
//! # The filter, and the default that is not "nothing"
//!
//! An endpoint's `event_types` is empty by default and empty means ALL. The alternative — an empty
//! filter meaning no events — makes a freshly registered endpoint silently receive nothing, which
//! is indistinguishable from a broken integration and is the first thing an operator would open a
//! ticket about.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

pub mod catalogue;
pub mod ladder;
pub mod pins;
pub mod sign;
pub mod store;

use ever_now_core::EverNowError;
use ever_now_plugin_api::{
    Capability, Migration, MigrationSet, Plugin, PluginContext, PluginManifest, PluginResult,
    Registrar, Registration,
};

/// This plugin's compile-time identity.
pub static MANIFEST: PluginManifest = PluginManifest {
    id: ever_now_plugin_api::PluginId::new("webhooks"),
    name: "Webhooks",
    version: "0.1.0",
    description: "Signed outbound deliveries: committed events reach an operator's own server.",
    capabilities: &[Capability::Storage],
};

/// Every migration this plugin owns.
pub static MIGRATIONS: &[Migration] = &[
    Migration {
        version: 20_260_913_160_000,
        name: "webhooks_schema",
        sql: include_str!("../migrations/20260913160000_webhooks_schema.sql"),
    },
    Migration {
        version: 20_261_025_130_000,
        name: "workspace_endpoints",
        sql: include_str!("../migrations/20261025130000_workspace_endpoints.sql"),
    },
    Migration {
        version: 20_261_031_150_000,
        name: "endpoint_event_versions",
        sql: include_str!("../migrations/20261031150000_endpoint_event_versions.sql"),
    },
    Migration {
        version: 20_261_031_170_000,
        name: "delivery_schema_version",
        sql: include_str!("../migrations/20261031170000_delivery_schema_version.sql"),
    },
    Migration {
        version: 20_261_209_100_000,
        name: "endpoint_seen",
        sql: include_str!("../migrations/20261209100000_endpoint_seen.sql"),
    },
];

/// The webhooks plugin.
#[derive(Debug, Default)]
pub struct WebhooksPlugin;

impl WebhooksPlugin {
    /// A new plugin instance.
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

#[async_trait::async_trait]
impl Plugin for WebhooksPlugin {
    fn manifest(&self) -> &'static PluginManifest {
        &MANIFEST
    }

    fn migrations(&self) -> Option<MigrationSet> {
        Some(MigrationSet {
            schema: "p_webhooks",
            migrations: MIGRATIONS,
        })
    }

    async fn init(&self, _cx: &PluginContext) -> PluginResult<()> {
        Ok(())
    }

    fn register(&self, _registrar: &mut Registrar<'_>) -> PluginResult<Vec<Registration>> {
        Ok(vec![])
    }
}

pub(crate) fn upstream(error: impl core::fmt::Display) -> EverNowError {
    EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}

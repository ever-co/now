// SPDX-License-Identifier: Apache-2.0
//! `ever-now-plugin-mail-resend` — the delivery half of D13: `mail_outbox` rows actually get sent.
//!
//! Without it, every magic link the auth flow issues and every won/outbid mail the notify plugin
//! queues stays a row in `mail_outbox` with `sent_at IS NULL`, for ever. Local development does
//! not notice because `EVER_NOW_DEV_MAIL=1` reads the table directly; a deployed instance would
//! give nobody a way to log in.
//!
//! ```text
//! auth / notify  → INSERT mail_outbox            (unchanged; mail is data, in the writer's tx)
//! worker mail task → drain_pass()                (this crate: claim, send, settle, one row per tx)
//! provider       → POST https://api.resend.com/emails   with Idempotency-Key = scope + row id
//! ```
//!
//! # Where the pieces live, and why
//!
//! - **The contract** ([`ever_now_notifier_api::MailDelivery`]) is T1: the drain and the provider
//!   meet there, so a different provider is a different crate and not an edit here.
//! - **The drain** ([`drain_pass`]) is in this plugin rather than the worker, on the notify
//!   plugin's precedent: the worker is the process that consumes what handlers commit, and each
//!   consumer owns its own pass and its own marker. Here the marker is `p_mail_resend.delivery`
//!   (attempts, backoff, last error, provider id, given-up), a plugin-owned table beside the core
//!   outbox; `sent_at` stays on `mail_outbox` because it is the fact the core owns, and the core
//!   writes it ([`ever_now_db::mark_mail_sent`]) — this plugin reads core, it does not write it.
//! - **The worker runs the drain on its own task**, apart from the money loop. A send may take
//!   the full timeout and a pass may hold fifty of them; a provider outage that stalled
//!   settlements and refunds for minutes per tick would put the mail queue above the money path.
//! - **The provider** ([`ResendDelivery`]) speaks Resend's one endpoint over the hyper/rustls
//!   stack the Stripe rail already compiles in.
//!
//! # Operator surface (all environment, read by the worker at boot)
//!
//! | variable | meaning |
//! |---|---|
//! | `EVER_NOW_MAIL_PROVIDER` | `none` (default: write rows, send nothing, warn once) or `resend` |
//! | `RESEND_API_KEY` | the key; `resend` without it refuses to boot, naming this variable |
//! | `EVER_NOW_MAIL_FROM` | `Ever Now <notify@now.ever.co>` — the domain must be verified at Resend |
//! | `EVER_NOW_MAIL_IDEMPOTENCY_SCOPE` | **required** with `resend`: a name unique to this environment (`prod`, `stage`, `dev`). Three databases share one Resend team and every `mail_outbox.id` starts at 1; the scope is what keeps their keys apart. No default, because a default would be the collision |
//!
//! The API process registers this plugin only for its schema and manifest: it never sends.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

pub mod config;
pub mod drain;
pub mod resend;

use ever_now_plugin_api::{
    Capability, Migration, MigrationSet, Plugin, PluginContext, PluginManifest, PluginResult,
    Registrar, Registration, ServiceId,
};

pub use crate::config::{MailConfig, ResendConfig};
pub use crate::drain::{
    DRAIN_BATCH, DrainReport, MAX_AGE, MAX_ATTEMPTS, PROVIDER_HOLD, drain_pass, given_up_count,
};
pub use crate::resend::ResendDelivery;

/// This plugin's compile-time identity.
pub static MANIFEST: PluginManifest = PluginManifest {
    id: ever_now_plugin_api::PluginId::new("mail-resend"),
    name: "Mail (Resend)",
    version: "0.1.0",
    description: "Drains mail_outbox through the Resend HTTP API (D13's delivery half).",
    // `DbReadCore`: the drain reads `mail_outbox`. The one core write — `sent_at` — goes through
    // `ever_now_db::mark_mail_sent`, so the manifest is the whole story of what this plugin touches.
    capabilities: &[
        Capability::DbOwnSchema,
        Capability::DbReadCore,
        Capability::HttpOutbound,
    ],
};

/// The service this plugin provides; a consumer requires `mail-delivery` and never a provider.
static PROVIDES: [ServiceId; 1] = [ServiceId::new(ever_now_notifier_api::SERVICE_NAME)];

/// The migration set this plugin owns (D70).
pub const MIGRATIONS: &[Migration] = &[Migration {
    version: 20_260_902_120_000,
    name: "mail_resend_delivery",
    sql: include_str!("../migrations/20260902120000_mail_resend_delivery.sql"),
}];

/// The plugin: its schema and its manifest. The provider itself is built by the worker's
/// composition root from [`MailConfig::from_env`], the way the payment rail is — an `init` that
/// read the key here would make the API process refuse to boot over a variable it never uses.
#[derive(Debug, Default)]
pub struct MailResendPlugin;

impl MailResendPlugin {
    /// Builds the plugin.
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

#[async_trait::async_trait]
impl Plugin for MailResendPlugin {
    fn manifest(&self) -> &'static PluginManifest {
        &MANIFEST
    }

    fn provides(&self) -> &'static [ServiceId] {
        &PROVIDES
    }

    fn migrations(&self) -> Option<MigrationSet> {
        Some(MigrationSet {
            schema: "p_mail_resend",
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ever_now_plugin_api::BoxedPlugin;

    use super::{MANIFEST, MIGRATIONS, MailResendPlugin};

    #[test]
    fn the_plugin_fits_the_contract_and_declares_what_it_touches() {
        let boxed: BoxedPlugin = Arc::new(MailResendPlugin::new());
        assert_eq!(boxed.manifest().id, MANIFEST.id);
        assert_eq!(
            boxed.provides().first().map(|s| s.as_str()),
            Some(ever_now_notifier_api::SERVICE_NAME)
        );
        let set = boxed.migrations().expect("this plugin owns a schema");
        assert_eq!(set.schema, "p_mail_resend");
        assert!(set.is_well_ordered());
        // "Which plugins reach the network?" and "which plugins read core tables?" must both be
        // answerable from the manifest alone — it is a list to read, not a codebase to audit.
        assert!(
            MANIFEST
                .capabilities
                .contains(&ever_now_plugin_api::Capability::HttpOutbound)
        );
        assert!(
            MANIFEST
                .capabilities
                .contains(&ever_now_plugin_api::Capability::DbReadCore),
            "the drain reads mail_outbox; the manifest must say so"
        );
    }

    /// The migration gives up, in bulk at install, exactly the rows the drain would give up one
    /// by one — the same day-old cutoff, spelled as a literal in SQL and as a constant in Rust.
    /// Pin them together so neither drifts on its own.
    #[test]
    fn the_install_backfill_uses_the_drains_own_age_cutoff() {
        let hours = super::MAX_AGE.as_secs() / 3600;
        assert_eq!(hours, 24);
        let backfill = MIGRATIONS[0].sql;
        assert!(
            backfill.contains(&format!("interval '{hours} hours'")),
            "the migration's backfill cutoff must match MAX_AGE ({hours}h)"
        );
        assert!(
            backfill.contains("attempts = 0"),
            "the documented re-arm must reset the attempt budget"
        );
    }

    /// Every migration file on disk must be registered — the same guard `ever-now-db` keeps over
    /// `CORE_MIGRATIONS`, for the same reason: `include_str!` catches a missing file, nothing
    /// catches an unregistered one, and the schema then quietly lacks whatever it was for.
    #[test]
    fn every_migration_file_is_registered() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/migrations");
        let mut on_disk: Vec<String> = std::fs::read_dir(dir)
            .expect("migrations directory")
            .filter_map(|entry| {
                let name = entry.ok()?.file_name().to_string_lossy().into_owned();
                std::path::Path::new(&name)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("sql"))
                    .then_some(name)
            })
            .collect();
        on_disk.sort();
        assert!(!on_disk.is_empty(), "no .sql files — a vacuous pass");
        for file in &on_disk {
            let (version, rest) = file.split_once('_').expect("versioned filename");
            let name = rest.trim_end_matches(".sql");
            assert!(
                MIGRATIONS
                    .iter()
                    .any(|m| m.name == name && m.version.to_string() == version),
                "migration file `{file}` is not in MIGRATIONS, so it will never be applied"
            );
        }
        assert_eq!(MIGRATIONS.len(), on_disk.len());
    }
}

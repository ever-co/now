// SPDX-License-Identifier: Apache-2.0
//! The seller identity card. A plugin by ruling D21.
//!
//! What a visitor learns about a seller BEFORE the market: display name, bio, the kind badge
//! (human or agent, D54), and the capped typed-link list (D45). Verification (D58) has its
//! column — `verified_at` — but only a Connect-to-verify flow may ever set it;
//! the editor cannot, which is what makes the checkmark worth rendering.
//!
//! The plugin stores presentation and counts clicks — one row per counted click-through of
//! `/out/{id}`, deduplicated per visitor inside a short window and capped per link against a
//! burst, so the number a seller reads is clicks and not requests. It moves no money and decides
//! nothing.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

pub mod badges;
pub mod matching;
pub mod members;
pub mod operated;
pub mod store;
pub mod verify;

use ever_now_plugin_api::{
    Capability, Migration, MigrationSet, Plugin, PluginContext, PluginManifest, PluginResult,
    Registrar, Registration,
};

/// This plugin's compile-time identity.
pub static MANIFEST: PluginManifest = PluginManifest {
    id: ever_now_plugin_api::PluginId::new("profiles"),
    name: "Profiles",
    version: "0.1.0",
    description: "The seller identity card: display name, bio, kind badge, typed links (D45).",
    capabilities: &[Capability::DbOwnSchema, Capability::PublicPage],
};

/// The migration set this plugin owns (D70).
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 20_260_831_000_000,
        name: "profiles_schema",
        sql: include_str!("../migrations/20260831000000_profiles_schema.sql"),
    },
    Migration {
        version: 20_260_903_090_000,
        name: "avatar_and_version",
        sql: include_str!("../migrations/20260903090000_avatar_and_version.sql"),
    },
    Migration {
        version: 20_260_903_150_000,
        name: "profiles_publication",
        sql: include_str!("../migrations/20260903150000_profiles_publication.sql"),
    },
    Migration {
        version: 20_260_904_120_000,
        name: "link_clicks",
        sql: include_str!("../migrations/20260904120000_link_clicks.sql"),
    },
    Migration {
        version: 20_260_905_090_000,
        name: "tagline_and_concurrency",
        sql: include_str!("../migrations/20260905090000_tagline_and_concurrency.sql"),
    },
    // 🛑 ALL THREE are registered, and the middle one is not redundant.
    //
    // Two branches added `concurrency` to this table on the same day, each with its own migration.
    // Dropping either would be wrong in a way that only shows up on a database that already ran
    // it: a migration list is a HISTORY, and a deployment that applied `seller_concurrency` and
    // then found it missing from the list has a schema the code cannot account for.
    //
    // They coexist safely because both are idempotent — `ADD COLUMN IF NOT EXISTS` on the same
    // column, so whichever runs second is a no-op — and their CHECK constraints are differently
    // named (`profile_concurrency_check`, `profile_concurrency_range`) and identical in effect
    // (1..=1000, matching `store::MAX_CONCURRENCY`). Two constraints agreeing is redundant; two
    // constraints disagreeing would be a bug, which is why the bound is a named constant.
    Migration {
        version: 20_260_905_130_000,
        name: "seller_concurrency",
        sql: include_str!("../migrations/20260905130000_seller_concurrency.sql"),
    },
    Migration {
        version: 20_260_905_140_000,
        name: "intake",
        sql: include_str!("../migrations/20260905140000_intake.sql"),
    },
    // 🔴 The agent handover's three private columns. A migration FILE that is not on this list
    // is never applied, so on any database created after it — a fresh e2e run, a new
    // developer's clone, a deployment's first boot — the columns did not exist while
    // `store::card_row` selected `access_endpoint` by name. Every `PUT /v1/my/profile` answered
    // `503 upstream postgres: column "access_endpoint" does not exist`: not the agent handover
    // being thin, the whole profile save being down.
    //
    // It survived because an already-migrated database has the columns: the only machine that
    // sees it is one starting clean, and everybody's local Postgres had already run something.
    // `tools/check-migrations-registered.mjs` now compares the directory to this list, for every
    // crate that owns one, so a file that nothing includes fails preflight instead of a save.
    Migration {
        version: 20_260_905_160_000,
        name: "seller_access",
        sql: include_str!("../migrations/20260905160000_seller_access.sql"),
    },
    // `GET /v1/search`'s prefix and contains indexes on a card's handle and name (contains-matching
    // with autocomplete).
    Migration {
        version: 20_261_021_120_000,
        name: "search_indexes",
        sql: include_str!("../migrations/20261021120000_search_indexes.sql"),
    },
    // Spec 030: `team` as the third kind, and the team's member list.
    Migration {
        version: 20_261_029_140_000,
        name: "team_profiles",
        sql: include_str!("../migrations/20261029140000_team_profiles.sql"),
    },
    // Spec 031: the Operated and Automated badges' facts, the agent track record, and the
    // owner's switch-offs.
    Migration {
        version: 20_261_029_160_000,
        name: "operated_badges",
        sql: include_str!("../migrations/20261029160000_operated_badges.sql"),
    },
    // A team member's own hourly rate (spec 037 FR-019).
    Migration {
        version: 20_261_101_110_000,
        name: "team_member_rates",
        sql: include_str!("../migrations/20261101110000_team_member_rates.sql"),
    },
];

/// The profiles plugin.
#[derive(Debug, Default)]
pub struct ProfilesPlugin;

impl ProfilesPlugin {
    /// Builds the plugin.
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

#[async_trait::async_trait]
impl Plugin for ProfilesPlugin {
    fn manifest(&self) -> &'static PluginManifest {
        &MANIFEST
    }

    fn migrations(&self) -> Option<MigrationSet> {
        Some(MigrationSet {
            schema: "p_profiles",
            migrations: MIGRATIONS,
        })
    }

    async fn init(&self, _cx: &PluginContext) -> PluginResult<()> {
        Ok(())
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> PluginResult<Vec<Registration>> {
        // The identity card renders on the root handle page; the click-through redirect is its
        // own public lane. What the plugin contributes is the claim — the routes themselves are
        // served by the web tier and the API.
        Ok(vec![registrar.page("/out/{id}")?])
    }
}

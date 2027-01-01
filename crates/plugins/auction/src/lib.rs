// SPDX-License-Identifier: Apache-2.0
//! The auction engine. A plugin by ruling D21.1.
//!
//! The plugin that decides **who wins a seller's next slot and at what price** (spec 003). It
//! decides and never performs: the pure core in [`engine`] returns effects, the host applies
//! them, and [`store`]/[`service`] keep the mechanism state in this plugin's own schema.
//!
//! The rules it implements are spec 003's table — each parameter traced to a ruling, none of
//! them a preference.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

pub mod engine;
pub mod fixed;
pub mod floor;
pub mod listing;
pub mod matching;
pub mod operator;
pub mod pool;
pub mod service;
pub mod settings;
pub mod settlement;
pub mod store;
pub mod trial;

use ever_now_plugin_api::{
    Capability, Migration, MigrationSet, Plugin, PluginContext, PluginManifest, PluginResult,
    Registrar, Registration,
};

/// This plugin's compile-time identity.
pub static MANIFEST: PluginManifest = PluginManifest {
    id: ever_now_plugin_api::PluginId::new("auction"),
    name: "Auction",
    version: "0.1.0",
    description: "Decides who wins a seller's next slot and at what price (spec 003).",
    capabilities: &[
        Capability::DbOwnSchema,
        Capability::MoneyPropose,
        Capability::JobsEnqueue,
        Capability::PublicPage,
    ],
};

/// The migration set this plugin owns (D70).
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 20_260_830_160_000,
        name: "auction_schema",
        sql: include_str!("../migrations/20260830160000_auction_schema.sql"),
    },
    Migration {
        version: 20_260_830_180_000,
        name: "escrow",
        sql: include_str!("../migrations/20260830180000_escrow.sql"),
    },
    Migration {
        version: 20_260_831_060_000,
        name: "bid_claim_fingerprint",
        sql: include_str!("../migrations/20260831060000_bid_claim_fingerprint.sql"),
    },
    Migration {
        version: 20_260_831_090_000,
        name: "round_freezes_its_terms",
        sql: include_str!("../migrations/20260831090000_round_freezes_its_terms.sql"),
    },
    Migration {
        version: 20_260_831_100_000,
        name: "round_terms_survive_an_old_writer",
        sql: include_str!("../migrations/20260831100000_round_terms_survive_an_old_writer.sql"),
    },
    Migration {
        version: 20_260_831_130_000,
        name: "slot_recent",
        sql: include_str!("../migrations/20260831130000_slot_recent.sql"),
    },
    Migration {
        version: 20_260_902_140_000,
        name: "slot_transfer",
        sql: include_str!("../migrations/20260902140000_slot_transfer.sql"),
    },
    Migration {
        version: 20_260_903_140_000,
        name: "bid_money_and_settlement",
        sql: include_str!("../migrations/20260903140000_bid_money_and_settlement.sql"),
    },
    Migration {
        version: 20_260_905_120_000,
        name: "slot_settled_at",
        sql: include_str!("../migrations/20260905120000_slot_settled_at.sql"),
    },
    // `GET /v1/search`'s prefix and contains indexes on the listing's handle.
    Migration {
        version: 20_261_021_120_000,
        name: "listing_search_indexes",
        sql: include_str!("../migrations/20261021120000_listing_search_indexes.sql"),
    },
    Migration {
        version: 20_261_021_130_000,
        name: "slot_buyer_volume",
        sql: include_str!("../migrations/20261021130000_slot_buyer_volume.sql"),
    },
    Migration {
        version: 20_261_029_110_000,
        name: "slot_capture_ref_index",
        sql: include_str!("../migrations/20261029110000_slot_capture_ref_index.sql"),
    },
    Migration {
        version: 20_261_029_130_000,
        name: "operator_slots",
        sql: include_str!("../migrations/20261029130000_operator_slots.sql"),
    },
    // `void`: the gate of a block whose capture was declined (spec 033).
    Migration {
        version: 20_261_031_140_000,
        name: "slot_release_state_void",
        sql: include_str!("../migrations/20261031140000_slot_release_state_void.sql"),
    },
    // Fixed-price listings, hour-block offers and parallel lanes (spec 037; D122).
    Migration {
        version: 20_261_101_100_000,
        name: "fixed_price_listings",
        sql: include_str!("../migrations/20261101100000_fixed_price_listings.sql"),
    },
    // The trial offer and the window an approved application holds (spec 040; D124).
    Migration {
        version: 20_261_210_100_000,
        name: "trial_offer",
        sql: include_str!("../migrations/20261210100000_trial_offer.sql"),
    },
    // The sale a paid trial is, and the queue an open round keeps beside it (spec 040; D124).
    Migration {
        version: 20_261_211_100_000,
        name: "trial_sale",
        sql: include_str!("../migrations/20261211100000_trial_sale.sql"),
    },
    // Hours paid out to the seller as they are used (spec 039; D123).
    Migration {
        version: 20_270_101_100_000,
        name: "minute_pools",
        sql: include_str!("../migrations/20270101100000_minute_pools.sql"),
    },
    // What goes back to a pool's buyer: the 30-day money-back and an upheld refusal (spec 039).
    Migration {
        version: 20_270_101_110_000,
        name: "pool_money_back",
        sql: include_str!("../migrations/20270101110000_pool_money_back.sql"),
    },
];

/// The auction plugin.
#[derive(Debug, Default)]
pub struct AuctionPlugin;

impl AuctionPlugin {
    /// Builds the plugin.
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

#[async_trait::async_trait]
impl Plugin for AuctionPlugin {
    fn manifest(&self) -> &'static PluginManifest {
        &MANIFEST
    }

    fn migrations(&self) -> Option<MigrationSet> {
        Some(MigrationSet {
            schema: "p_auction",
            migrations: MIGRATIONS,
        })
    }

    async fn init(&self, _cx: &PluginContext) -> PluginResult<()> {
        Ok(())
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> PluginResult<Vec<Registration>> {
        // The auction page mounts on the seller profile; the route itself is served by the web
        // tier. What the plugin contributes here is the public-page claim, so a build without
        // the auction ships no auction surface at all.
        Ok(vec![registrar.page("/t/{handle}")?])
    }
}

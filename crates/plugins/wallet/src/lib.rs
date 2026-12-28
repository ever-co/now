// SPDX-License-Identifier: Apache-2.0
//! Seller earnings and the withdrawal surface (D2), over the D3 payout trust ladder.
//!
//! **Ever Now holds no stored value (D2).** This plugin stores no money and moves none. A wallet is a
//! VIEW: earnings live in the ledger as the liability account `seller:{handle}`, and — once the
//! rail exists — in the seller's own connected account. Nothing here may present Ever Now as holding a
//! seller's funds, and the withdraw control must not imply money can leave today: the payout rail
//! is not built.
//!
//! What the plugin does own is the seller's **D3 tier**, which is not money: tier 0 "New seller"
//! (Stripe Express KYC, the mandatory baseline), tier 1 "ID verified" (a Stripe Identity check),
//! tier 2 "Proven" (clean sales, no disputes, minimum account age). The tier picks the guard the
//! wallet measures its held balance against — 72 h, 24 h, or none.
//!
//! The guard attaches to the SETTLEMENT BATCH, never to a slot (D50). It is also why tier 2's
//! transfer-at-win is unavailable to very-short-block sellers: transferring per six-minute block
//! is a rate-limit and per-transfer-cost problem at the rail, **not** a judgement about the
//! seller — and any surface that mentions it must say so in those terms.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

pub mod store;

use ever_now_plugin_api::{
    Capability, Migration, MigrationSet, Plugin, PluginContext, PluginManifest, PluginResult,
    Registrar, Registration,
};

/// This plugin's compile-time identity.
pub static MANIFEST: PluginManifest = PluginManifest {
    id: ever_now_plugin_api::PluginId::new("wallet"),
    name: "Wallet",
    version: "0.1.0",
    description: "Seller earnings as a view over the ledger, and the D3 payout trust ladder.",
    capabilities: &[
        Capability::DbOwnSchema,
        // Reads ledger views to derive the balance. It never proposes or executes a movement —
        // the wallet is a window onto the money, not a lever on it (D2).
        Capability::MoneyRead,
    ],
};

/// The migration set this plugin owns (D70).
pub const MIGRATIONS: &[Migration] = &[Migration {
    version: 20_260_831_040_000,
    name: "wallet_schema",
    sql: include_str!("../migrations/20260831040000_wallet_schema.sql"),
}];

/// The wallet plugin.
#[derive(Debug, Default)]
pub struct WalletPlugin;

impl WalletPlugin {
    /// Builds the plugin.
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

#[async_trait::async_trait]
impl Plugin for WalletPlugin {
    fn manifest(&self) -> &'static PluginManifest {
        &MANIFEST
    }

    fn migrations(&self) -> Option<MigrationSet> {
        Some(MigrationSet {
            schema: "p_wallet",
            migrations: MIGRATIONS,
        })
    }

    async fn init(&self, _cx: &PluginContext) -> PluginResult<()> {
        Ok(())
    }

    fn register(&self, _registrar: &mut Registrar<'_>) -> PluginResult<Vec<Registration>> {
        // Nothing public: a wallet is only ever the session's own, so its one lane is
        // `/v1/my/wallet` on the API and the dashboard page the web tier renders from it.
        Ok(vec![])
    }
}

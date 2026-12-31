// SPDX-License-Identifier: Apache-2.0
//! Sharing surfaces. A plugin by ruling D21.
//!
//! What a link to Ever Now looks like everywhere links are unfurled: the OG cards behind
//! `/og/{handle}.png` and `/og/tag/{slug}.png`. The renderer ([`card`]) is a pure function —
//! data in, PNG bytes out — with the two `DejaVu` faces vendored beside it (licence in
//! `assets/LICENSE-DejaVu.txt`), so the card renders identically on every host with no font
//! lookup at all.
//!
//! The plugin stores nothing and moves no money; the API assembles the card's lines from the
//! surfaces that already exist (market state, profile, board) and this crate draws them.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

pub mod badge;
pub mod card;
pub mod kit;
mod lockup;
pub mod moment;
pub mod qr;
pub mod thumbnail;

use ever_now_plugin_api::{
    Capability, Plugin, PluginContext, PluginManifest, PluginResult, Registrar, Registration,
};

/// This plugin's compile-time identity.
pub static MANIFEST: PluginManifest = PluginManifest {
    id: ever_now_plugin_api::PluginId::new("share"),
    name: "Share",
    version: "0.1.0",
    description: "OG cards and the no-JS Ever Now badge: what an Ever Now link looks like elsewhere.",
    capabilities: &[Capability::PublicPage],
};

/// The share plugin.
#[derive(Debug, Default)]
pub struct SharePlugin;

impl SharePlugin {
    /// Builds the plugin.
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

#[async_trait::async_trait]
impl Plugin for SharePlugin {
    fn manifest(&self) -> &'static PluginManifest {
        &MANIFEST
    }

    async fn init(&self, _cx: &PluginContext) -> PluginResult<()> {
        Ok(())
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> PluginResult<Vec<Registration>> {
        Ok(vec![
            registrar.page("/og/{name}")?,
            registrar.page("/badge/{name}")?,
        ])
    }
}

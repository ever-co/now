// SPDX-License-Identifier: Apache-2.0
//! Plugin identity and declared capabilities.
//!
//! A manifest is `&'static` data compiled into the plugin. It is the plugin's identity, its
//! version, and — the part that matters — the exhaustive list of what it is *allowed* to do.
//! The host denies anything not declared here, so a capability is a promise the plugin makes in
//! public rather than a permission it discovers at runtime.

use core::fmt;

use serde::{Deserialize, Serialize};

/// A plugin's stable identifier: the routing key, the schema name, the feature flag.
///
/// Lowercase ASCII letters, digits and hyphens. One id, many derivations — the crate
/// `ever-now-plugin-auction`, the schema `p_auction`, the feature `plugin-auction`, the route prefix
/// `/p/auction` and the topic namespace `auction:` all come from `auction`, so a partial rename
/// cannot half-succeed silently.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct PluginId(&'static str);

impl PluginId {
    /// Wraps a static string as an id.
    ///
    /// `const` so it can be used in a `static` manifest. Validity is asserted by
    /// [`PluginId::is_valid`], which the host checks at registration — a `const fn` cannot return
    /// a useful error, and panicking in a constant is a worse failure than a clear boot error.
    #[must_use]
    pub const fn new(id: &'static str) -> Self {
        Self(id)
    }

    /// The raw identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.0
    }

    /// Whether the id obeys the naming rule: non-empty, ≤ 32 bytes, `[a-z0-9-]`, starting with a
    /// letter and not ending with a hyphen.
    #[must_use]
    pub fn is_valid(self) -> bool {
        let bytes = self.0.as_bytes();
        let Some(&first) = bytes.first() else {
            return false;
        };
        bytes.len() <= 32
            && first.is_ascii_lowercase()
            && bytes.last() != Some(&b'-')
            && bytes
                .iter()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
    }

    /// The Postgres schema this plugin owns: `p_{id}` with hyphens as underscores.
    #[must_use]
    pub fn schema_name(self) -> String {
        format!("p_{}", self.0.replace('-', "_"))
    }
}

impl fmt::Display for PluginId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

/// A capability-shaped service one plugin provides and others consume.
///
/// Plugins depend on **services, never on each other**. `auction` requires `payments`; whether
/// that is provided by `payments-stripe` or `payments-fake` is a composition decision made at
/// the root. This indirection is what makes the gateway swappable in the sense ruling D21 means,
/// and it is why the tier rule can forbid sibling dependencies outright.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct ServiceId(&'static str);

impl ServiceId {
    /// Names a service.
    #[must_use]
    pub const fn new(id: &'static str) -> Self {
        Self(id)
    }

    /// The raw name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

impl fmt::Display for ServiceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

/// What a plugin is permitted to do.
///
/// Declaring a capability is necessary but not sufficient: the host still gates each use. The
/// money capabilities are split three ways deliberately — proposing a movement, executing one and
/// reading the ledger are different levels of trust, and almost every plugin needs none of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Capability {
    /// Owns a Postgres schema: may ship migrations and write inside `p_{id}`.
    DbOwnSchema,
    /// May read core's published read views. Never another plugin's tables.
    DbReadCore,
    /// May make outbound HTTP calls.
    HttpOutbound,
    /// May read and write object storage.
    Storage,
    /// May enqueue background jobs.
    JobsEnqueue,
    /// May send notifications.
    NotifySend,
    /// May *propose* a money movement. The core executes it; the plugin never does.
    MoneyPropose,
    /// May register a payment gateway. Allow-listed plugin ids only.
    MoneyExecute,
    /// May read ledger views.
    MoneyRead,
    /// May mount routes under its own prefix `/p/{id}`.
    PluginRoute,
    /// May mount an unprefixed public page — a page *is* a plugin.
    PublicPage,
    /// May contribute admin surfaces.
    AdminUi,
    /// May expose its actions as MCP tools.
    McpTool,
    /// May register a gate that can veto an action.
    Gate,
    /// May register scheduled work.
    ScheduleCron,
}

impl Capability {
    /// Whether this capability touches money and therefore demands review.
    #[must_use]
    pub const fn is_privileged(self) -> bool {
        matches!(
            self,
            Self::MoneyPropose | Self::MoneyExecute | Self::MoneyRead
        )
    }
}

/// Compile-time plugin identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PluginManifest {
    /// Stable identifier.
    pub id: PluginId,
    /// Human-readable name for the admin surface.
    pub name: &'static str,
    /// Semantic version.
    pub version: &'static str,
    /// One line: what this plugin owns.
    pub description: &'static str,
    /// Everything the plugin is permitted to do. The host denies the rest.
    pub capabilities: &'static [Capability],
}

impl PluginManifest {
    /// Whether the plugin declared this capability.
    #[must_use]
    pub fn grants(&self, capability: Capability) -> bool {
        self.capabilities.contains(&capability)
    }

    /// The privileged capabilities this plugin declares, for the boot log and admin surface.
    ///
    /// Making these visible is the point: a reviewer should be able to answer "which plugins can
    /// touch money?" by reading a list, not by reading every plugin.
    pub fn privileged(&self) -> impl Iterator<Item = Capability> + '_ {
        self.capabilities
            .iter()
            .copied()
            .filter(|c| c.is_privileged())
    }
}

#[cfg(test)]
mod tests {
    use super::{Capability, PluginId, PluginManifest};

    #[test]
    fn ids_follow_the_naming_rule() {
        assert!(PluginId::new("auction").is_valid());
        assert!(PluginId::new("payments-stripe").is_valid());
        assert!(!PluginId::new("").is_valid(), "empty");
        assert!(!PluginId::new("Auction").is_valid(), "uppercase");
        assert!(
            !PluginId::new("1auction").is_valid(),
            "must start with a letter"
        );
        assert!(!PluginId::new("auction-").is_valid(), "trailing hyphen");
        assert!(!PluginId::new("auction_engine").is_valid(), "underscore");
    }

    #[test]
    fn schema_name_is_derived_from_the_id() {
        assert_eq!(PluginId::new("auction").schema_name(), "p_auction");
        // Hyphens are legal in ids and illegal in unquoted Postgres identifiers.
        assert_eq!(
            PluginId::new("payments-stripe").schema_name(),
            "p_payments_stripe"
        );
    }

    #[test]
    fn privileged_capabilities_are_the_money_ones() {
        assert!(Capability::MoneyPropose.is_privileged());
        assert!(Capability::MoneyExecute.is_privileged());
        assert!(Capability::MoneyRead.is_privileged());
        assert!(!Capability::PublicPage.is_privileged());
        assert!(!Capability::HttpOutbound.is_privileged());
    }

    #[test]
    fn a_manifest_reports_what_it_grants() {
        static MANIFEST: PluginManifest = PluginManifest {
            id: PluginId::new("auction"),
            name: "Auctions",
            version: "0.1.0",
            description: "The auction engine.",
            capabilities: &[
                Capability::DbOwnSchema,
                Capability::MoneyPropose,
                Capability::PublicPage,
            ],
        };
        assert!(MANIFEST.grants(Capability::MoneyPropose));
        assert!(
            !MANIFEST.grants(Capability::MoneyExecute),
            "proposing is not executing"
        );
        assert_eq!(
            MANIFEST.privileged().collect::<Vec<_>>(),
            vec![Capability::MoneyPropose]
        );
    }
}

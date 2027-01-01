// SPDX-License-Identifier: Apache-2.0
//! The composition root: which plugins this build contains.
//!
//! One function, one list. Adding a plugin is a line here plus its crate; removing one is deleting
//! a line. Nothing else in the workspace changes, which is the practical meaning of "everything is
//! a plugin" — and the standing test in this module is what stops that claim from quietly becoming
//! false.

use std::sync::Arc;

use ever_now_moderation_api::{ModerationScreen, PolicySource};
use ever_now_plugin_api::{PluginError, PluginResult};
use ever_now_plugin_host::PluginHost;

/// The assistant as [`Composition`] carries it.
///
/// In a build with the plugin, the handle a serving surface holds. In a build without it, a type
/// with no values at all — so `Composition::assistant` is `None` by construction, and no code path
/// in that build can hold an assistant even by mistake.
#[cfg(feature = "assistant")]
pub type AssistantHandle = ever_now_plugin_assistant::Assistant;
/// The assistant as [`Composition`] carries it: compiled out, a type with no values.
#[cfg(not(feature = "assistant"))]
pub type AssistantHandle = core::convert::Infallible;

/// Everything the composition root assembles: the host, and the handles the HTTP layer needs.
///
/// A struct rather than a bare host because the moderation screen has to reach [`crate::AppState`],
/// and the only alternatives were worse: fishing it back out of the registry by string, or having
/// `AppState` construct its own — which would mean the plugin the host reports and the object that
/// actually makes the call were two different things.
pub struct Composition {
    /// The plugin host, ready to start.
    pub host: PluginHost,
    /// The moderation screen, or `None` when this deployment has no gateway or no policy — in
    /// which case every submission holds (D85 fail-closed).
    pub screen: Option<Arc<dyn ModerationScreen>>,
    /// The rendered policy version stamped on every screen row.
    pub policy_version: Option<String>,
    /// The assistant (spec 021), carrying the gateway built from its own key — or `None`, which is
    /// the default: compiled out, switched off, or switched on without a key of its own. Anything
    /// that serves the assistant is mounted from this and from nothing else.
    pub assistant: Option<AssistantHandle>,
    /// The Gauzy connector's posture (spec 041), or `None` when `EVER_NOW_GAUZY` leaves it off. Carried
    /// out of the composition for the reason the screen is: the plugin the host registered and the
    /// routes the server mounts must be one decision, not two reads of the environment.
    pub gauzy: Option<ever_now_plugin_gauzy::Settings>,
}

/// Builds the host with every plugin this build includes, and the wiring between them.
///
/// # The moderation wiring, and the tier rule it obeys
///
/// `moderation-ai`, `model-openrouter` and `moderation-policy` are all T4 plugins, and
/// `tools/check-crate-tiers.mjs` fails the build on an edge between any two of them. So neither the
/// gateway nor the policy is a dependency of the screen — **this function** hands both in, which is
/// the same pattern `payments-stripe` established with `rail()`.
///
/// # Errors
/// [`ever_now_plugin_api::PluginError`] if two plugins collide on an id, if the embargo list is
/// malformed (a sanctions list nobody validated is a compliance defect, so it stops the boot), or
/// if a configured gateway cannot build its HTTP client.
pub fn build() -> PluginResult<Composition> {
    let mut host = PluginHost::new();

    // ── plugins ───────────────────────────────────────────────────────────────
    host.add(Arc::new(ever_now_plugin_hello::HelloPlugin::new()))?;
    host.add(Arc::new(ever_now_plugin_auction::AuctionPlugin::new()))?;
    host.add(Arc::new(ever_now_plugin_ranks::RanksPlugin::new()))?;
    host.add(Arc::new(ever_now_plugin_profiles::ProfilesPlugin::new()))?;
    host.add(Arc::new(ever_now_plugin_wallet::WalletPlugin::new()))?;
    host.add(Arc::new(ever_now_plugin_share::SharePlugin::new()))?;
    host.add(Arc::new(ever_now_plugin_notify::NotifyPlugin::new()))?;
    // Outbound webhooks (spec 020 US3). Registered here is what runs its schema — migrations
    // are discovered through the host, so an unregistered plugin has no tables and the fan-out
    // would fail on a fresh database with a message about a missing relation rather than about a
    // plugin nobody added.
    host.add(Arc::new(ever_now_plugin_webhooks::WebhooksPlugin::new()))?;
    // Two-sided post-slot feedback (D5, D50). Registered here is what makes it REAL: a crate
    // compiled as a member with no manifest and no caller exists only to keep `cargo build`
    // honest. Activation is also what runs its schema —
    // migrations are discovered through the host, so an unregistered plugin has no tables.
    host.add(Arc::new(ever_now_plugin_feedback::FeedbackPlugin::new()))?;
    // Trial applications (spec 040, D124).
    host.add(Arc::new(ever_now_plugin_trials::TrialsPlugin::new()))?;
    // Registered for its schema and manifest only: the API never sends mail. The worker builds the
    // provider itself from the environment, the way it builds the payment rail.
    host.add(Arc::new(
        ever_now_plugin_mail_resend::MailResendPlugin::new(),
    ))?;
    // The Gauzy connector (spec 041). Registered either way, so its schema exists; switched on by
    // `EVER_NOW_GAUZY=1`, and a malformed switch or key stops the boot rather than the first connect.
    let gauzy = ever_now_plugin_gauzy::Settings::from_env()
        .map_err(|error| PluginError::init(ever_now_plugin_gauzy::MANIFEST.id, error))?;
    host.add(Arc::new(ever_now_plugin_gauzy::GauzyPlugin::new(
        gauzy.is_some(),
    )))?;

    // ── the moderation gate (D85) ─────────────────────────────────────────────
    let gateway = ever_now_plugin_model_openrouter::OpenRouterGateway::from_env()
        .map_err(|error| PluginError::init(ever_now_plugin_model_openrouter::MANIFEST.id, error))?
        .map(Arc::new);
    host.add(Arc::new(
        ever_now_plugin_model_openrouter::OpenRouterPlugin::with_gateway(gateway.clone()),
    ))?;

    // A malformed embargo list stops the boot rather than falling back. The published default
    // would be a *different* sanctions posture from the one the deployment meant to configure, and
    // silently screening against the wrong one is the failure this validation exists to prevent.
    let policy = ever_now_plugin_moderation_policy::EverNowPolicy::from_env().map_err(|error| {
        PluginError::init(ever_now_plugin_moderation_policy::MANIFEST.id, error)
    })?;
    let policy = Arc::new(policy);
    host.add(Arc::new(
        ever_now_plugin_moderation_policy::ModerationPolicyPlugin::new((*policy).clone()),
    ))?;

    let moderation = Arc::new(
        ever_now_plugin_moderation_ai::ModerationPlugin::with_gateway_and_policy(
            gateway.map(|gateway| gateway as Arc<dyn ever_now_model_gateway_api::ModelGateway>),
            Some(Arc::clone(&policy) as Arc<dyn PolicySource>),
        ),
    );
    let screen = moderation.screen();
    let policy_version = moderation.policy_version();
    host.add(Arc::clone(&moderation) as Arc<dyn ever_now_plugin_api::Plugin>)?;

    // ── the assistant (spec 021), dark by default ────────────────────────────
    #[cfg(feature = "assistant")]
    let assistant = {
        let plugin = Arc::new(compose_assistant(&|name| std::env::var(name).ok())?);
        let assistant = plugin.assistant();
        host.add(plugin as Arc<dyn ever_now_plugin_api::Plugin>)?;
        assistant
    };
    #[cfg(not(feature = "assistant"))]
    let assistant: Option<AssistantHandle> = None;

    Ok(Composition {
        host,
        screen,
        policy_version,
        assistant,
        gauzy,
    })
}

/// Composes the assistant plugin from an environment `lookup`.
///
/// # What it builds, and what it never builds
///
/// The schema is always contributed. A gateway is built only for an assistant that is switched on
/// (`EVER_NOW_ASSISTANT_ENABLED=1`) AND has a key of its own in `OPENROUTER_ASSISTANT_API_KEY` that is
/// not the moderation screen's `OPENROUTER_API_KEY` — the assistant never borrows the screen's key
/// (D104 binding constraint 4). Every other case composes an assistant that is off, says why in one
/// boot line, and hands out no handle. So a deployment with no key — the self-host `docker compose`
/// among them — boots exactly as before, with the assistant cleanly absent.
///
/// A gateway that cannot be built leaves the assistant off rather than stopping the boot: the
/// assistant is optional, and the moderation screen, the market and the health endpoint must not go
/// down with it. A site cap above D106's ceiling DOES stop the boot, switched on or not, because it
/// is a configuration that means something no ruling allows.
///
/// # Errors
/// [`PluginError`] when the assistant's configuration is malformed.
#[cfg(feature = "assistant")]
pub fn compose_assistant(
    lookup: &dyn Fn(&str) -> Option<String>,
) -> PluginResult<ever_now_plugin_assistant::AssistantPlugin> {
    use ever_now_plugin_assistant::config::{API_KEY_ENV, AssistantConfig, KeyCheck, Switch};
    use ever_now_plugin_assistant::{AssistantPlugin, MANIFEST, Mount};
    use ever_now_plugin_model_openrouter::{
        BASE_URL_ENV, DEFAULT_BASE_URL, OpenRouterGateway, REFERER_ENV, TITLE_ENV,
    };

    let config = AssistantConfig::from_lookup(lookup)
        .map_err(|error| PluginError::init(MANIFEST.id, error))?;
    if let Some(value) = config.ignored_switch_value() {
        tracing::warn!(
            value,
            "EVER_NOW_ASSISTANT_ENABLED is not `1`, so the assistant is off; only `1` switches it on"
        );
    }
    let assistant_key = lookup(API_KEY_ENV);
    let key = KeyCheck::of(
        assistant_key.as_deref(),
        lookup(ever_now_plugin_model_openrouter::API_KEY_ENV).as_deref(),
    );
    let gateway = match (config.switch(), key, assistant_key) {
        (Switch::On, KeyCheck::Dedicated, Some(api_key)) => {
            let base = lookup(BASE_URL_ENV)
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| DEFAULT_BASE_URL.to_owned());
            match OpenRouterGateway::new(base, api_key.trim()) {
                Ok(gateway) => Some(Arc::new(
                    gateway.with_attribution(lookup(REFERER_ENV), lookup(TITLE_ENV)),
                )
                    as Arc<dyn ever_now_model_gateway_api::ModelGateway>),
                Err(error) => {
                    tracing::warn!(%error, "the assistant's gateway could not be built; it stays off");
                    None
                }
            }
        }
        _ => None,
    };
    let plugin = AssistantPlugin::compose(config, key, gateway);
    match plugin.mount() {
        Mount::On => tracing::info!(
            site_cap_micros = plugin.config().site_cap_micros(),
            "assistant: on"
        ),
        Mount::Off(reason) => tracing::info!(reason = reason.as_str(), "assistant: off"),
    }
    Ok(plugin)
}

/// Builds just the host.
///
/// Kept because several callers (the CLI's plugin dump, the tests' migration runner) want the host
/// and nothing else. It discards the moderation wiring, so **a server must use [`build`]** — one
/// that used this would run with `state.screen == None` and hold every submission.
///
/// # Errors
/// As [`build`].
pub fn build_host() -> PluginResult<PluginHost> {
    Ok(build()?.host)
}

/// Every migration set this build applies, in order: the core first, then each plugin that
/// stores anything. Hand-maintained like `CORE_MIGRATIONS`, and guarded the same way: the test
/// below fails if a registered plugin declares migrations this list forgot.
#[must_use]
pub fn migration_sets() -> Vec<ever_now_plugin_api::MigrationSet> {
    let mut sets = vec![
        ever_now_db::core_migration_set(),
        ever_now_plugin_api::MigrationSet {
            schema: "p_auction",
            migrations: ever_now_plugin_auction::MIGRATIONS,
        },
        ever_now_plugin_api::MigrationSet {
            schema: "p_ranks",
            migrations: ever_now_plugin_ranks::MIGRATIONS,
        },
        ever_now_plugin_api::MigrationSet {
            schema: "p_profiles",
            migrations: ever_now_plugin_profiles::MIGRATIONS,
        },
        ever_now_plugin_api::MigrationSet {
            schema: "p_wallet",
            migrations: ever_now_plugin_wallet::MIGRATIONS,
        },
        ever_now_plugin_api::MigrationSet {
            schema: "p_feedback",
            migrations: ever_now_plugin_feedback::MIGRATIONS,
        },
        ever_now_plugin_api::MigrationSet {
            schema: "p_trials",
            migrations: ever_now_plugin_trials::MIGRATIONS,
        },
        ever_now_plugin_api::MigrationSet {
            schema: "p_webhooks",
            migrations: ever_now_plugin_webhooks::MIGRATIONS,
        },
        ever_now_plugin_api::MigrationSet {
            schema: "p_notify",
            migrations: ever_now_plugin_notify::MIGRATIONS,
        },
        ever_now_plugin_api::MigrationSet {
            schema: "p_moderation",
            migrations: ever_now_plugin_moderation_ai::MIGRATIONS,
        },
        ever_now_plugin_api::MigrationSet {
            schema: "p_mail_resend",
            migrations: ever_now_plugin_mail_resend::MIGRATIONS,
        },
        ever_now_plugin_api::MigrationSet {
            schema: "p_gauzy",
            migrations: ever_now_plugin_gauzy::MIGRATIONS,
        },
    ];
    // Applied whether or not the assistant is switched on, so switching it on is never a
    // migration; absent from a build that compiles the plugin out.
    #[cfg(feature = "assistant")]
    sets.push(ever_now_plugin_api::MigrationSet {
        schema: ever_now_plugin_assistant::SCHEMA,
        migrations: ever_now_plugin_assistant::MIGRATIONS,
    });
    // The payment rails' own schemas. They are NOT in the list above because a rail is not a
    // host plugin — `ever_now_checkout::compose::build` constructs it — so `build_host()` never
    // sees one and the guard below cannot notice a missing set. See
    // `ever_now_checkout::rail_migration_sets` for what that absence produced.
    sets.extend(ever_now_checkout::rail_migration_sets());
    sets
}

#[cfg(test)]
mod tests {
    use super::{build_host, migration_sets};

    #[tokio::test]
    async fn the_configured_plugin_set_starts_and_contributes() {
        let mut host = build_host().expect("the plugin set must not collide");
        host.start().await.expect("every plugin must start");
        assert!(
            !host.registry().is_empty(),
            "a build with plugins must contribute at least one surface"
        );
        host.stop().await;
        assert!(
            host.registry().is_empty(),
            "stopping must withdraw every surface"
        );
    }

    /// Every plugin that declares migrations must be in `migration_sets` — an unregistered set
    /// is a schema that silently never exists, which this workspace has already been burned by
    /// (the ledger idempotency index sat unapplied on disk).
    #[test]
    fn every_plugin_migration_set_is_registered() {
        let host = build_host().expect("host");
        let registered: Vec<&str> = migration_sets().iter().map(|set| set.schema).collect();
        for plugin in host.plugins() {
            if let Some(set) = plugin.migrations() {
                assert!(
                    registered.contains(&set.schema),
                    "plugin `{}` declares migrations for schema `{}` but migration_sets() does not apply them",
                    plugin.manifest().id.as_str(),
                    set.schema
                );
            }
        }
    }

    /// The rail's schema is applied at boot, named literally.
    ///
    /// The guard above cannot cover this and never could: it walks the plugins the HOST holds, and
    /// a payment provider is composed by `ever_now_checkout::compose::build` instead of registered
    /// with the host — so `payments-stripe` was invisible to it and the guard passed while
    /// `p_payments_stripe` was never created. A deployment on `EVER_NOW_RAIL=stripe` therefore booted
    /// clean and answered every checkout `503 relation … does not exist`.
    ///
    /// The schema is spelled out here rather than compared against `rail_migration_sets()`,
    /// because a test that asks the same function the code asks agrees with it by construction.
    /// This one goes red if the `extend` is ever dropped.
    #[cfg(feature = "stripe")]
    #[test]
    fn the_stripe_rails_schema_is_applied_at_boot() {
        let applied: Vec<&str> = migration_sets().iter().map(|set| set.schema).collect();
        assert!(
            applied.contains(&"p_payments_stripe"),
            "a build that can compose the Stripe rail must create its schema at boot; applied: {applied:?}"
        );
        // The control: the same list does NOT contain a schema nothing owns, so `contains` is
        // answering the question rather than being true of everything.
        assert!(
            !applied.contains(&"p_payments_invented"),
            "applied: {applied:?}"
        );
    }

    /// The assistant's schema is applied at boot and its plugin is registered, named literally for
    /// the reason the Stripe test above gives: asking `migration_sets()` whether it agrees with
    /// itself proves nothing.
    #[cfg(feature = "assistant")]
    #[test]
    fn the_assistant_schema_is_applied_and_its_plugin_registered() {
        let applied: Vec<&str> = migration_sets().iter().map(|set| set.schema).collect();
        assert!(applied.contains(&"p_assistant"), "applied: {applied:?}");
        assert!(!applied.contains(&"p_invented"), "applied: {applied:?}");
        let host = build_host().expect("host");
        let ids: Vec<&str> = host
            .plugins()
            .map(|plugin| plugin.manifest().id.as_str())
            .collect();
        assert!(ids.contains(&"assistant"), "registered: {ids:?}");
    }

    /// Dark by default in the API (spec 021 FR126, and the API half of FR122): off unless switched
    /// on with a key of its own, and never on the moderation screen's key.
    #[cfg(feature = "assistant")]
    #[test]
    fn the_assistant_is_dark_unless_switched_on_with_a_key_of_its_own() {
        use ever_now_plugin_assistant::{Mount, OffReason};

        use super::compose_assistant;

        let compose = |pairs: &[(&str, &str)]| {
            let owned: Vec<(String, String)> = pairs
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect();
            compose_assistant(&move |name: &str| {
                owned
                    .iter()
                    .find(|(key, _)| key == name)
                    .map(|(_, value)| value.clone())
            })
        };
        // A base URL nothing listens on: composing must never call it, and this makes sure a
        // regression that did would fail rather than reach a real provider.
        let base = ("OPENROUTER_BASE_URL", "http://127.0.0.1:9");

        let cases: [(&[(&str, &str)], OffReason); 5] = [
            // The self-host posture: nothing configured.
            (&[], OffReason::SwitchedOff),
            // Keys present, switch absent: still off.
            (
                &[("OPENROUTER_ASSISTANT_API_KEY", "sk-assistant"), base],
                OffReason::SwitchedOff,
            ),
            (
                &[
                    ("EVER_NOW_ASSISTANT_ENABLED", "true"),
                    ("OPENROUTER_ASSISTANT_API_KEY", "sk-assistant"),
                    base,
                ],
                OffReason::SwitchedOff,
            ),
            // Switched on, but no key of its own — including the moderation key alone.
            (
                &[
                    ("EVER_NOW_ASSISTANT_ENABLED", "1"),
                    ("OPENROUTER_API_KEY", "sk-mod"),
                    base,
                ],
                OffReason::NoKey,
            ),
            (
                &[
                    ("EVER_NOW_ASSISTANT_ENABLED", "1"),
                    ("OPENROUTER_API_KEY", "sk-mod"),
                    ("OPENROUTER_ASSISTANT_API_KEY", "sk-mod"),
                    base,
                ],
                OffReason::SharesModerationKey,
            ),
        ];
        for (pairs, reason) in cases {
            let plugin = compose(pairs).expect("an off assistant still composes");
            assert_eq!(plugin.mount(), Mount::Off(reason), "{pairs:?}");
            assert!(plugin.assistant().is_none(), "{pairs:?}");
        }

        // The control: switched on with a key of its own, it mounts and carries a gateway.
        let on = compose(&[
            ("EVER_NOW_ASSISTANT_ENABLED", "1"),
            ("OPENROUTER_API_KEY", "sk-mod"),
            ("OPENROUTER_ASSISTANT_API_KEY", "sk-assistant"),
            base,
        ])
        .expect("composes");
        assert_eq!(on.mount(), Mount::On);
        assert_eq!(
            on.assistant().expect("a handle").site_cap_micros(),
            50_000_000
        );

        // D106: a cap above the ceiling stops the boot, switched on or not.
        assert!(compose(&[("EVER_NOW_ASSISTANT_SITE_CAP_MICROS", "50000001")]).is_err());
        assert!(compose(&[("EVER_NOW_ASSISTANT_SITE_CAP_MICROS", "5000000")]).is_ok());
    }

    /// The plugin compiled out: no schema, no plugin, no handle — and the host still starts. Run by
    /// `tools/preflight.sh` in a build without the `assistant` feature.
    #[cfg(not(feature = "assistant"))]
    #[tokio::test]
    async fn a_build_without_the_assistant_boots_with_no_trace_of_it() {
        let applied: Vec<&str> = migration_sets().iter().map(|set| set.schema).collect();
        assert!(!applied.contains(&"p_assistant"), "applied: {applied:?}");
        // The control: the same list is the real one, carrying a plugin schema that is compiled in.
        assert!(applied.contains(&"p_webhooks"), "applied: {applied:?}");

        let composition = super::build().expect("a build without the assistant composes");
        assert!(composition.assistant.is_none());
        let mut host = composition.host;
        let ids: Vec<String> = host
            .plugins()
            .map(|plugin| plugin.manifest().id.as_str().to_owned())
            .collect();
        assert!(
            !ids.iter().any(|id| id == "assistant"),
            "registered: {ids:?}"
        );
        assert!(ids.iter().any(|id| id == "webhooks"), "registered: {ids:?}");
        host.start()
            .await
            .expect("the host starts without the assistant");
        host.stop().await;
    }

    /// The same guarantee for the Ever Pay rail: `EVER_NOW_RAIL=ever-pay` with no
    /// `p_payments_ever_pay` would open flows nobody could find again.
    #[cfg(feature = "ever-pay")]
    #[test]
    fn the_ever_pay_rails_schema_is_applied_at_boot() {
        let applied: Vec<&str> = migration_sets().iter().map(|set| set.schema).collect();
        assert!(
            applied.contains(&"p_payments_ever_pay"),
            "a build that can compose the Ever Pay rail must create its schema at boot; applied: {applied:?}"
        );
    }

    /// The standing guarantee, tested rather than asserted in prose: a build with NO plugins is
    /// still a valid, running system. If this ever fails, something has quietly moved into the
    /// core that was supposed to be optional.
    #[tokio::test]
    async fn a_build_with_no_plugins_still_starts() {
        let mut host = ever_now_plugin_host::PluginHost::new();
        host.start()
            .await
            .expect("an empty plugin set is a legitimate build");
        assert!(host.registry().is_empty());
    }
}

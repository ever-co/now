// SPDX-License-Identifier: Apache-2.0
//! The rail decision, made ONCE for both binaries.
//!
//! The API and the worker must agree about which rail is in force, because they write to the same
//! ledger and the rail is stamped on every entry. Reading `EVER_NOW_RAIL` separately would let them
//! disagree — the bug `MoneyScope::from_parts` exists to prevent — and this module does the same for
//! the checkout: one function decides, both composition roots call it, and a disagreement is not
//! something a deployment can express.
//!
//! # The fake is demo-only, and says so
//!
//! `EVER_NOW_RAIL=fake` alone is refused. Only `fake` **plus** `EVER_NOW_DEMO_MODE=1` gives the in-memory
//! rail, and it warns loudly when it does. A build that quietly fell back to the fake when handed
//! `EVER_NOW_RAIL=stripe` would be a deployment that believes it is moving money and is not — which
//! is worse than not booting, because nobody finds out until a seller asks where their money is.
//!
//! # A provider not compiled in is a refusal, not a fallback
//!
//! `EVER_NOW_RAIL=stripe` in a build without the `stripe` feature refuses by name. The feature exists
//! so a self-host build can physically not reach Stripe; it does not exist so that a misconfigured
//! production deployment can silently become a demo.

use std::sync::Arc;

use ever_now_payments_api::{PaymentRail, RailOutcomes};
use ever_now_plugin_host::MoneyScope;
use sqlx::PgPool;
use tracing::warn;

use crate::backend::{CheckoutBackend, FakeBackend, NoDirectory, RailDirectory};
use crate::{CheckoutDeps, PgRailOutcomes};

/// Everything the two composition roots need, built from one decision.
pub struct Composed {
    /// The checkout surface and its persistence — what the API mounts routes onto.
    pub deps: CheckoutDeps,
    /// The payment rail — what the worker's dispatcher calls.
    pub rail: Arc<dyn PaymentRail>,
    /// Every source of rail facts the worker should drain, in order.
    ///
    /// A `Vec` rather than an `Option` because a real deployment has two: the durable inbox the
    /// API writes verified notifications into, and (under the fake) the in-process queue. Draining
    /// both from one list is what lets the demo and the deployment run the same resolver.
    pub outcomes: Vec<Arc<dyn RailOutcomes>>,
    /// How the worker resolves an account to a rail object, in its first transaction.
    pub directory: Arc<dyn RailDirectory>,
    /// Whether the rail built here is the IN-MEMORY FAKE.
    ///
    /// # Why the composition roots need this and not `demo_mode`
    ///
    /// The API shuts the direct money lanes (`402`) under a real rail, because a direct lane books
    /// a `Hold` with no payment behind it. Deciding that with `!demo_mode` would be wrong:
    /// `EVER_NOW_DEMO_MODE=1` is IGNORED for a compiled provider, so `EVER_NOW_RAIL=stripe` plus that one
    /// stray variable would give a process wired to live Stripe with `POST /v1/sellers/{s}/bids`
    /// answering `200`. The question is not "is this demo?" but "is this rail the fake?", and this
    /// field is that question answered by the function that knows.
    pub fake: bool,
}

impl std::fmt::Debug for Composed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Composed")
            .field("rail", &self.rail.rail().as_str())
            .field("outcome_sources", &self.outcomes.len())
            .field("fake", &self.fake)
            .finish_non_exhaustive()
    }
}

/// Builds the rail named by `configured`, or refuses with the reason.
///
/// Pure in its inputs — the environment is read by the caller — so the refusals have executable
/// coverage and two tests cannot race on a process-global variable.
///
/// # Errors
/// The refusal text, when the rail is absent, demo-only without the demo flag, or not compiled in.
pub fn build(
    configured: Option<&str>,
    demo_mode: bool,
    scope: &MoneyScope,
    web_url: &str,
    pool: Option<&PgPool>,
) -> Result<Composed, String> {
    match (configured, demo_mode) {
        (Some("fake"), true) => Ok(fake(scope, web_url, pool)),
        #[cfg(feature = "stripe")]
        (Some("stripe"), _) => stripe(scope, web_url, pool),
        #[cfg(feature = "ever-pay")]
        (Some("ever-pay"), _) => ever_pay(scope, web_url, pool),
        (None | Some("fake"), _) => Err(
            "the in-memory payment rail is demo-only and never an implicit money provider. Set \
             BOTH EVER_NOW_RAIL=fake and EVER_NOW_DEMO_MODE=1 for local/test/demo use; configure a \
             provider compiled into this build for real money."
                .to_owned(),
        ),
        (Some(other), _) => Err(format!(
            "EVER_NOW_RAIL is `{other}`, and no such payment provider is compiled into this build. \
             Refusing to start: booting on the fake rail while configured for `{other}` would \
             mean a deployment that believes it is moving money and is not. The fake is available \
             only with EVER_NOW_RAIL=fake plus EVER_NOW_DEMO_MODE=1."
        )),
    }
}

/// The in-memory rail, for the demo and the tests.
fn fake(scope: &MoneyScope, web_url: &str, pool: Option<&PgPool>) -> Composed {
    warn!(
        "MONEY IS NOT REAL: this process is wired to the in-memory `fake` payment rail. State \
         lives in process memory, so run exactly ONE worker and expect a restart to forget every \
         capture. Set EVER_NOW_RAIL to a real provider to change this."
    );
    let rail = Arc::new(ever_now_plugin_payments_fake::FakeRail::new());
    let backend = Arc::new(FakeBackend::new(Arc::clone(&rail)));
    let mut outcomes: Vec<Arc<dyn RailOutcomes>> = vec![Arc::clone(&rail) as Arc<dyn RailOutcomes>];
    // Even on the fake, the durable inbox is drained when there is a database: a test that writes
    // a refund fact through the API path must see the worker resolve it, or the inbox is only
    // ever exercised in production.
    if let Some(pool) = pool {
        outcomes.push(Arc::new(PgRailOutcomes::new(
            pool.clone(),
            scope.rail.clone(),
        )));
    }
    Composed {
        deps: CheckoutDeps {
            backend: Arc::clone(&backend) as Arc<dyn CheckoutBackend>,
            // Settlement prices the seller fee from the seller's COUNTED month (D115, FR-007), and
            // the linkage that partition needs is this rail's: attached here, where both exist.
            scope: scope
                .clone()
                .with_linkage(Arc::new(crate::backend::BackendLinkage::new(
                    Arc::clone(&backend) as Arc<dyn CheckoutBackend>,
                    scope.platform_entity.clone(),
                ))),
            web_url: web_url.to_owned(),
        },
        rail: rail as Arc<dyn PaymentRail>,
        outcomes,
        directory: Arc::new(NoDirectory),
        fake: true,
    }
}

/// The one live rail (D77, D30).
#[cfg(feature = "stripe")]
fn stripe(scope: &MoneyScope, web_url: &str, pool: Option<&PgPool>) -> Result<Composed, String> {
    use ever_now_plugin_payments_stripe::{StripeConfig, StripeRail};

    use crate::backend::{StripeBackend, StripeDirectory};

    let config = StripeConfig::from_env_or_synthesised(scope.platform_entity.as_str())
        .map_err(|error| error.to_string())?;
    // `from_env` reads the SECRET named by the config and classifies it test/live by prefix. A
    // live key without the entity's `live_allowed` and the acknowledgement literal refuses here,
    // at boot, by name and never by value (D81's counsel gate).
    let rail = Arc::new(StripeRail::from_env(&config).map_err(|error| error.to_string())?);
    let backend = Arc::new(StripeBackend::new(Arc::clone(&rail)));
    // The durable inbox is the ONLY source here: the API verifies a notification and writes the
    // fact, the worker drains it. There is no in-process queue to fall back on, which is the
    // point — two processes cannot share a Vec.
    let pool = pool.ok_or_else(|| {
        "the Stripe rail needs a database: verified rail facts are drained from the durable \
         inbox, and without one a refund would be recorded nowhere"
            .to_owned()
    })?;
    Ok(Composed {
        deps: CheckoutDeps {
            backend: Arc::clone(&backend) as Arc<dyn CheckoutBackend>,
            // Settlement prices the seller fee from the seller's COUNTED month (D115, FR-007), and
            // the linkage that partition needs is this rail's: attached here, where both exist.
            scope: scope
                .clone()
                .with_linkage(Arc::new(crate::backend::BackendLinkage::new(
                    Arc::clone(&backend) as Arc<dyn CheckoutBackend>,
                    scope.platform_entity.clone(),
                ))),
            web_url: web_url.to_owned(),
        },
        rail: Arc::clone(&rail) as Arc<dyn PaymentRail>,
        outcomes: vec![Arc::new(PgRailOutcomes::new(
            pool.clone(),
            scope.rail.clone(),
        ))],
        directory: Arc::new(StripeDirectory::new(rail)),
        fake: false,
    })
}

/// Ever Pay as the payment processing provider (Ever Pay spec 008, ruling Q-14: its public API).
///
/// A sold slot becomes a flow on the seller's own connected account; the rail is configured from
/// `EVER_PAY_API_BASE` (or `EVER_PAY_URL`), `EVER_PAY_SECRET_KEY` and `EVER_PAY_WEBHOOK_SECRET`
/// (`ever_now_plugin_payments_ever_pay::config`), and the sale each capture pays for is read by
/// [`crate::ever_pay::PgSaleDirectory`].
#[cfg(feature = "ever-pay")]
fn ever_pay(scope: &MoneyScope, web_url: &str, pool: Option<&PgPool>) -> Result<Composed, String> {
    use ever_now_plugin_payments_ever_pay::{EverPayConfig, EverPayRail};

    use crate::ever_pay::{EverPayBackend, EverPayDirectory, PgSaleDirectory};

    let config = EverPayConfig::from_env().map_err(|error| error.to_string())?;
    // Like Stripe, verified facts are drained from the durable inbox; and here the rail's own
    // tables hold the flows its captures opened, so there is nothing to run without a database.
    let pool = pool.ok_or_else(|| {
        "the Ever Pay rail needs a database: the flows its captures open are recorded there, and \
         verified rail facts are drained from the durable inbox"
            .to_owned()
    })?;
    // The sale directory prices the seller fee as `map_settle` does. It is given the scope
    // WITHOUT this rail's linkage, and that is exact rather than approximate: this rail cannot
    // decide linkage (`linkage_ready() == false`), so the linkage below answers "nobody" and the
    // seller's counted month is the same with it or without it.
    let sales = Arc::new(PgSaleDirectory::new(pool.clone(), scope.clone()));
    let rail =
        Arc::new(EverPayRail::new(config, pool.clone(), sales).map_err(|error| error.to_string())?);
    let backend = Arc::new(EverPayBackend::new(Arc::clone(&rail)));
    tracing::info!(
        url = %rail.client().base_url(),
        mode = rail.mode().as_str(),
        "ever pay rail composed: sold slots become flows on the seller's own account"
    );
    Ok(Composed {
        deps: CheckoutDeps {
            backend: Arc::clone(&backend) as Arc<dyn CheckoutBackend>,
            scope: scope
                .clone()
                .with_linkage(Arc::new(crate::backend::BackendLinkage::new(
                    Arc::clone(&backend) as Arc<dyn CheckoutBackend>,
                    scope.platform_entity.clone(),
                ))),
            web_url: web_url.to_owned(),
        },
        rail: Arc::clone(&rail) as Arc<dyn PaymentRail>,
        outcomes: vec![Arc::new(PgRailOutcomes::new(
            pool.clone(),
            scope.rail.clone(),
        ))],
        directory: Arc::new(EverPayDirectory::new(rail)),
        fake: false,
    })
}

#[cfg(test)]
mod tests {
    use super::build;
    use ever_now_plugin_host::MoneyScope;

    fn scope(rail: &str) -> MoneyScope {
        MoneyScope::from_parts(Some("ever-technologies-ltd"), Some(rail)).expect("valid scope")
    }

    #[test]
    fn the_fake_rail_is_demo_only_and_never_implicit() {
        for (configured, demo) in [(None, false), (None, true), (Some("fake"), false)] {
            let error = build(configured, demo, &scope("fake"), "http://web", None)
                .expect_err("the fake must not be an implicit money provider");
            assert!(error.contains("demo-only"), "got: {error}");
            assert!(error.contains("EVER_NOW_DEMO_MODE=1"), "got: {error}");
        }
    }

    /// The control for the refusal above: the SAME function, with both flags, does build a rail.
    /// Without this, "it refuses" would be indistinguishable from "it never builds anything".
    #[test]
    fn the_fake_rail_builds_when_both_flags_are_set() {
        let composed =
            build(Some("fake"), true, &scope("fake"), "http://web", None).expect("demo rail");
        assert_eq!(composed.rail.rail().as_str(), "fake");
        assert_eq!(
            composed.outcomes.len(),
            1,
            "with no pool the fake drains only its own in-process queue"
        );
        assert!(
            composed.fake,
            "the demo rail must SAY it is the fake: the API reads this to decide whether the              direct money lanes stay open, and every other arm of this function sets it false"
        );
    }

    #[test]
    fn a_provider_not_compiled_into_this_build_refuses_to_boot() {
        let error = build(Some("unknown"), false, &scope("fake"), "http://web", None)
            .expect_err("an uncompiled provider must refuse");
        assert!(error.contains("no such payment provider"), "got: {error}");
        assert!(
            error.contains("believes it is moving money"),
            "got: {error}"
        );
    }

    /// `ever-pay` is compiled in, so a missing configuration refuses by NAME — never a fallback to
    /// the fake, and never a boot that believes it is moving money.
    #[cfg(feature = "ever-pay")]
    #[test]
    fn ever_pay_without_its_configuration_refuses_naming_what_is_missing() {
        // The variable is read from the environment; this test only runs its refusal when the
        // runner has not configured a real Ever Pay.
        if std::env::var("EVER_PAY_URL").is_ok() || std::env::var("EVER_PAY_API_BASE").is_ok() {
            return;
        }
        let error = build(
            Some("ever-pay"),
            false,
            &scope("ever-pay"),
            "http://web",
            None,
        )
        .expect_err("no EVER_PAY_URL");
        assert!(error.contains("EVER_PAY_URL"), "got: {error}");
        assert!(!error.contains("no such payment provider"), "got: {error}");
    }

    /// Under a build WITHOUT the feature, `stripe` must refuse exactly as `unknown` does — the
    /// self-host build cannot reach Stripe, and must say so rather than falling back.
    #[cfg(not(feature = "stripe"))]
    #[test]
    fn stripe_refuses_when_it_is_not_compiled_in() {
        let error = build(Some("stripe"), false, &scope("fake"), "http://web", None)
            .expect_err("stripe is not in this build");
        assert!(error.contains("no such payment provider"), "got: {error}");
    }
}

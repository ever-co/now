// SPDX-License-Identifier: Apache-2.0
//! `ever-now-checkout` — the checkout action layer (D83, payment-creates-the-account).
//!
//! The one place a buyer's payment becomes a purchase. The API mounts the routes and the worker
//! runs the reconciler and the jobs; both call into here, so the rules live in one crate and
//! cannot drift between the two processes that apply them.
//!
//! ```text
//! prepare  ── quote the way the engine will, prepare the payment at the rail, write the row
//! book     ── a verified notification (or the sweep's own read-back) mints the account, books
//!             the purchase through the SAME engine path as the direct lanes, and records it
//! sessions ── the hosted fallback (D83): replace the element payment under one checkout
//! sweep    ── the pull reconciler: open checkouts are inspected at the rail and acted on
//! ```
//!
//! Three properties hold everywhere in this crate:
//!
//! 1. **The browser never states a money fact.** Only a verified notification, the sweep's
//!    inspection at the rail, or the worker's own rail call moves a checkout or the ledger.
//! 2. **One payment is adopted, never duplicated.** The checkout prepares the payment; the
//!    worker's `authorize`/`capture` adopts it by reference.
//! 3. **Copy never says money MOVED unless a rail fact says it did.**

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

pub mod backend;
pub mod booking;
pub mod compose;
pub mod disclosures;
#[cfg(feature = "ever-pay")]
pub mod ever_pay;
pub mod notifications;
pub mod outcomes;
pub mod payouts;
pub mod prepare;
pub mod quote;
pub mod sale_facts;
pub mod saved;
pub mod seller_kind;
pub mod sessions;
pub mod store;
pub mod sweep;
pub mod transfers;
pub mod usage;
pub mod voids;

use std::sync::Arc;

use ever_now_plugin_host::MoneyScope;

pub use backend::{CheckoutBackend, FakeBackend, RailDirectory};
pub use outcomes::PgRailOutcomes;

/// The legal texts a checkout page must display, by version (D81). The API refuses a checkout
/// whose page claims any other version, so a stale page cannot bind a buyer to texts nobody
/// showed them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LegalVersions {
    /// Terms of Service.
    pub tos: &'static str,
    /// Privacy Policy.
    pub privacy: &'static str,
    /// The checkout disclosures (D79 window, D86 contact, D89 block, D93 non-refundable).
    pub disclosures: &'static str,
}

/// The versions in force.
pub const LEGAL_VERSIONS: LegalVersions = LegalVersions {
    // Each value is the date of the text it names, and it moves whenever that text's words move,
    // even when the meaning does not: a version that did not move would mean a stored row
    // claiming acceptance of text nobody was shown. The Terms page is dated with its value, and
    // `e2e/legal.spec.ts` holds the two equal.
    //
    // The Terms state D115's monthly fee tiers (buyers 5%/3%, sellers 10%/5% around $1,000 a
    // month), carry no fee on a rank claim (D115), charge no instant-payout fee (D91 (c)), and say
    // what a refusal produces and who settles it rather than promising a staff review and an
    // automatic refund that are not built (D112 binding constraint 5). Sections 8 and 9 state that
    // there is no warranty and what the limit of liability is. Sections 2 and 3 state what a trial
    // costs and that its fee is not refundable (spec 040 FR-021). Section 3 states hours that are used
    // over weeks: how they are paid out, and the 30 days in which unused ones go back (D123), and how
    // long a trial of such hours can be used.
    tos: "2027-01-03",
    // The privacy policy says what the OTHER PARTY to a sale is given (D86: the buyer email, at
    // settlement), as the checkout disclosure beside it does; it lists the published profile and
    // its picture, says the moderation screen reads text and never the picture (D109; D112
    // binding constraint 5), names every provider that can answer that screen (D85 §1), and says
    // what a seller sees of somebody who asks for a trial.
    privacy: "2027-01-03",
    // The disclosures carry the off-session mandate sentence (D93 / AUP 7.3), the refusal
    // sentence, and D35's no-quality-warranty sentence on the time-purchase SKU — the one thing the
    // ruling's own copy says must be shown "every time, not once", so it is on the surface a buyer
    // passes through on the way to paying, not only on `/pricing` and the manifesto. A trial has its
    // own set (`for_trial`, `for_trial_hours`), and so has a purchase of hours that expire
    // (`for_pool`).
    disclosures: "2027-01-03",
};

/// The job kind that releases a refused or abandoned hold at the rail.
pub const VOID_JOB: &str = "checkout.void";

/// Every schema the rails this build can compose need, for the composition root to apply (D70).
///
/// # Why this exists
///
/// A rail is composed by [`compose::build`], **not** by the plugin host: the host's list is the
/// set of plugins that contribute surfaces, and a payment provider contributes a rail instead. The
/// consequence is easy to miss because it is an absence — `payments-stripe` declares migrations
/// through `Plugin::migrations()`, but the API's `every_plugin_migration_set_is_registered` guard
/// walks the plugins the host holds, and a plugin nobody registered is a plugin that guard cannot
/// see. It passes, vacuously, while the schema is never created.
///
/// What that produces is worth stating exactly, because nothing shouts: a deployment configured
/// with `EVER_NOW_RAIL=stripe` boots cleanly, logs "checkout rail ready", serves every page, and
/// then answers **every single checkout** with `503 … relation "p_payments_stripe.customer_pending"
/// does not exist`. Not a page of the site is broken; only buying anything is. An e2e run against
/// a fresh database is what shows it.
///
/// So the rail's schemas are named here, by the crate that decides which rails exist, and the
/// composition root applies them alongside the core and the plugins'.
#[must_use]
#[allow(
    clippy::vec_init_then_push,
    reason = "each push is behind its own feature, which `vec![…]` cannot express"
)]
pub fn rail_migration_sets() -> Vec<ever_now_plugin_api::MigrationSet> {
    // A build without a rail's feature physically cannot reach that rail, so it owns no schema
    // for it.
    #[allow(
        unused_mut,
        reason = "with neither rail feature on, the list is built empty and never pushed to"
    )]
    let mut sets = Vec::new();
    #[cfg(feature = "stripe")]
    sets.push(ever_now_plugin_api::MigrationSet {
        schema: ever_now_plugin_payments_stripe::SCHEMA,
        migrations: ever_now_plugin_payments_stripe::MIGRATIONS,
    });
    #[cfg(feature = "ever-pay")]
    sets.push(ever_now_plugin_api::MigrationSet {
        schema: ever_now_plugin_payments_ever_pay::SCHEMA,
        migrations: ever_now_plugin_payments_ever_pay::MIGRATIONS,
    });
    sets
}

/// Everything the checkout paths need that the composition root owns.
#[derive(Clone)]
pub struct CheckoutDeps {
    /// The rail's checkout surface and the persistence behind it.
    pub backend: Arc<dyn CheckoutBackend>,
    /// The money context in force (fee policy, entity, rail) — stamped on every row and entry.
    pub scope: MoneyScope,
    /// The web origin sign-in links and return URLs land on.
    pub web_url: String,
}

impl std::fmt::Debug for CheckoutDeps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CheckoutDeps")
            .field("rail", &self.scope.rail.as_str())
            .field("entity", &self.scope.platform_entity.as_str())
            .finish_non_exhaustive()
    }
}

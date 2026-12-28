// SPDX-License-Identifier: Apache-2.0
//! `ever-now-plugin-payments-ever-pay` — Ever Pay as Ever Now's payment processing provider.
//!
//! Implements [`ever_now_payments_api::PaymentRail`] and [`ever_now_payments_api::CheckoutRail`] by
//! calling **Ever Pay's public HTTP API** (no embedded engine, no private
//! seam; Ever Pay spec 008, FR-080..084). Selected with `EVER_NOW_RAIL=ever-pay` (or its alias
//! `EVER_NOW_PAYMENTS_PROVIDER=ever-pay`); `payments-stripe` and `payments-fake` stay and stay
//! selectable.
//!
//! # The model: a sold slot is a flow on the seller's own account
//!
//! Ever Pay's MVP pipe is `stripe_direct`. The **seller connects their own Stripe account** through
//! Ever Pay ([`CheckoutRail::onboard_payee`] → a connect session); the **buyer saves a card once**
//! ([`CheckoutRail::prepare_hosted`] → a save-card session); a **sold slot becomes a flow** (payer =
//! buyer, payee = seller, `starts_at`/`ends_at` = the slot, `cap` = the price). Ever Pay authorizes
//! the slot's block on the seller's account when the slot starts, accrues while it runs, and at
//! `ends_at` captures **exactly what accrued**, with Ever Now's fees collected as Stripe
//! application fees. The seller is the merchant of record; Ever Pay's own fee is zero for Ever Now
//! products (Q-05).
//!
//! # The mapping (spec 008 FR-083)
//!
//! | Ever Now `MoneyCommand` | rail call | Ever Pay |
//! |---|---|---|
//! | `Hold` (a bid, hour/day lane) | [`PaymentRail::authorize`] | a **commitment** (`hold_…`): the payer must have an active saved method (`GET /v1/payers/{id}/payment_methods`), else `Declined(payer_has_no_payment_method)`. An `existing_hold` naming an Ever Pay reservation (`rsv_…`) is verified (`GET /v1/reservations/{id}`: this payer, `authorized`, ≥ amount) and adopted; one naming a completed save-card session (`cs_…`) is the checkout's own commitment. No card authorization yet — see *Open questions* |
//! | `ReleaseHold` (outbid) | [`PaymentRail::release`] | the commitment ends; an adopted reservation is released (`POST /v1/reservations/{id}/release`) |
//! | `Capture` (auction close, buy-now) | [`PaymentRail::capture`] | **opens the flow** (`POST /v1/flows`): rate = price **per the slot's own length** (`$120.00 per PT1H`), `starts_at`/`ends_at` = the slot, `cap` = the price (Ever Pay authorizes what the cap leaves plus the surcharge on it), `fees.application` = the seller fee per the slot's length, `fees.surcharge` = the buyer fee per the slot's length (both `to: ever-now`), `reference` = `ever-now:slot:<id>`, `funding.reservation` = the adopted reservation. The body is stored (`p_payments_ever_pay.opening`) before it is sent. A retry first looks for the flow by `GET /v1/flows?reference=` (this payer, this movement in `metadata.ever_now_movement`) and adopts it; when none is there the sale is priced again and the new body stored before it is sent — under the same key while the first send may still be running at Ever Pay, under `<key>#<attempt>` once it cannot be: six minutes after the LAST send that may have run (`opening.last_sent_at`, recorded before every send; a send Ever Pay refused as `idempotency_key_reused` never ran and does not count), past Ever Pay's own five-minute takeover of an unanswered key. Every open also sends `unique_reference: true`, so Ever Pay itself refuses a second open flow for the slot (`409 flow_reference_in_use`, naming it): that flow is adopted when it is this movement's, refused when it is another's. A retry never opens the slot's flow twice nor at a stale rate. The reference is the flow (`flow_…`) and the answer is a **commitment**: the money is authorized when the slot starts. A slot already running opens at once, priced over the time left so the price is collected in full, and a decline comes back as `Declined(<code>)` |
//! | decline at a scheduled slot's start | (webhook) | `charge.failed` → `Capture(CaptureFailed)`; the API reads the flow back (failed, nothing taken) and records the fact; the worker marks the capture `declined`, reverses its entries (the settle and Ever Now's fees with it) and voids the block; the flow is closed at zero. The decline holds the capture's rail call FOR UPDATE and a refund's first phase reads it FOR SHARE, so a decline and a refund of one capture are decided one after the other: a refund that returned the money makes the decline move nothing, one still undecided makes it wait, and a decline committed first leaves the refund unsent |
//! | `Settle` | — | none: the fee legs ride the flow as rates, so the split is Ever Pay's checkpoint |
//! | slot end | — | Ever Pay closes the flow itself at `ends_at` (or at `cap`), capturing exactly what accrued with the application fee; nothing for Ever Now to call |
//! | slot cancelled before start (`Refund` in full) | [`PaymentRail::refund`] | closes the flow at zero (nothing accrued, the authorization released); the refund is `Settled` — it was never taken |
//! | `Refund` | [`PaymentRail::refund`] | a refund completing the sale's refunds closes a running flow first and waits (retry) until its final capture is decided; then `POST /v1/charges/{id}/refund` across the flow's succeeded captures, newest first (Ever Pay lists them oldest first, so the plan walks the list from the end); only what the sale charged beyond what was captured counts as never taken; every refund of the flow, under any key, shares one total that may not exceed the sale's charge, CLAIMED before any money moves (`p_payments_ever_pay.refund_claim`); a flow's refunds run one at a time end to end — claim, plan and Ever Pay calls — under a transaction-scoped advisory lock, so none plans from what another is still refunding; `409 refund_in_progress` (one refund per charge at Ever Pay) and `409 refund_pending` (its outcome not known yet) are retries, always under the SAME `Idempotency-Key` (`<movement>:<charge>`), which resumes Ever Pay's saved plan and never makes a second refund; a refund call waits up to 90 s (Ever Pay bounds its own at 60 s) so the per-flow lock is held until Ever Pay has answered; a PARTIAL refund of a closed flow that captured nothing is refused until a ledger adjustment for the remainder exists; a leg sent with its outcome unknown is marked pending BEFORE it goes out (`p_payments_ever_pay.refund_pending`): its retry sends exactly that leg again (charge, amount, key), and every other refund of the flow waits until the mark clears; a refund completes the sale only by recorded refunds plus itself, never by another refund's claim; a claim is given back only when nothing moved under its key; once money moved under the key NO answer is permanent — a leg refused for good (`409 refund_stuck`, a decline, any permanent answer) or answered `failed`, a planning refusal, a refused or unreadable read of the flow, its reservations or its charges — so the job parks at its cap for an operator with the key, what moved and what could not go on, and the optimistic refund entry is never reversed (the ledger adjustment for a partial refund is BQ-81); a pending leg is never sent again once older than 23 h (Ever Pay replays a key's answer for 24 h) and parks for reconciliation instead; a RESENT leg keeps its mark on any refusal but a payer-side decline or `refund_stuck`; a refund whose first leg is answered `failed` sends no further leg |
//! | `RefundSettled` / `RefundFailed` | — | answered in the refund call itself: Ever Pay records a refund `succeeded` at once |
//! | `Transfer` | [`PaymentRail::transfer`] | **no-op, recorded** (`direct:<flow>`) — answered only once the flow is closed and its capture landed (retry until then, including a flow that captured nothing: its decline is what reverses the sale) |
//! | `Payout` | [`PaymentRail::payout`] | no money moves: the seller's own provider pays out on its own schedule, mirrored at `GET /v1/payees/{id}/payouts` (read to prove the payee is reachable) |
//!
//! | `CheckoutRail` | Ever Pay |
//! |---|---|
//! | `prepare_intent` / `prepare_hosted` | a payer (the one named, or a new one for the address typed) and `POST /v1/payers/{id}/payment_methods/setup_session`; the session URL is the browser credential / hosted URL |
//! | `inspect` | a session: `open` → awaiting payer, `complete` → **held** (a saved card is a commitment, never money taken), `expired`/voided → cancelled; a flow: running → held, closed with a charge → captured, paused by `charge_failed` or closed at zero with a failed authorization or capture among its charges → failed, closed with its final capture still being decided → processing, closed at zero with nothing refused, or refunded IN FULL by this rail (recorded refunds only, never claims) → cancelled; an amount the rail cannot read is a retry, never a guess |
//! | `void` | a session holds no money: voided locally; a hold or a flow that has not accrued: released / closed at zero; anything with money: refused |
//! | `verify_notification` | `Ever-Pay-Signature` (HMAC-SHA256 over `<t>.<body>`, five-minute window, constant-time); events mapped in [`notify::notification`] |
//! | `onboard_payee` | a payee (`external_id` = the account) and `POST /v1/payees/{id}/connect/sessions` |
//! | `payee_standing` | `GET /v1/payees/{id}/standing` |
//!
//! Fees are **rates, never percentages**: the 10% seller fee on a $120/h slot is sent as `$12.00
//! per PT1H`, the 5% buyer fee as `$6.00 per PT1H`; the seller fee's band (D115) is the one the
//! composition root's [`SaleDirectory`] computes for the sale.
//!
//! # Open questions (defaults applied)
//!
//! 1. **A bid's hold is a commitment, not an authorization.** Ever Pay can only authorize on the
//!    seller's account for a flow's block, and a bid's slot is not decided until the auction
//!    closes. Default: the hold verifies the saved card; the money is authorized at slot start.
//! 2. **The week/month capture lane** captures at the bid, before any slot exists. Default: refused
//!    as `Permanent` with a sentence; hour/day auctions and buy-now work.
//! 3. **A decline after part of a long slot was captured** (a second block refused) is not voided:
//!    the buyer paid that part. Default: answered `capture:partially-paid` and left to a person.
//! 4. **Linkage (FR-040)**: Ever Pay exposes no card identity, so `linkage_ready()` is false.
//! 5. **A cent of fee drift**: Ever Pay floors each fee leg per checkpoint, Ever Now rounds the
//!    sale's fee once, so the two can differ by a cent on a sale like $33.33. Not reconciled yet:
//!    it needs a ledger adjustment from each capture's own numbers (follow-up).
//! 6. **"Flow opened" is not "money taken" for the contact exchange.** On this rail the sale's
//!    capture is answered when the flow OPENS; the card is authorized only when the slot starts.
//!    The auction's settlement gate (contact exchange, `slot.started`, the Gauzy hand-off) reads
//!    the capture's rail call as `succeeded` and so opens on a flow that may still be refused.
//!    Proposed: a rail-neutral "funds secured" fact — the capture's own `charge.authorized` (or
//!    the flow's first `succeeded` charge) recorded through the same inbox — that the gate waits
//!    for when the rail says capture is deferred. Not built yet (it spans the auction
//!    plugin, a core column and the webhook path).
//!
//! # What is deliberately not here
//!
//! - The HTTP route: the API mounts `POST /v1/webhooks/ever-pay` and asks this crate to verify.
//! - The sale lookup: [`SaleDirectory`] is answered by the composition root, which may read the
//!   auction's tables; this plugin may not (no sibling edges).

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

pub mod client;
pub mod config;
pub mod mapping;
pub mod notify;
pub mod rail;
pub mod sale;
pub mod store;

use async_trait::async_trait;
use ever_now_payments_api::SERVICE_NAME;
use ever_now_plugin_api::{
    Capability, Migration, MigrationSet, Plugin, PluginContext, PluginError, PluginId,
    PluginManifest, PluginResult, Registrar, Registration, ServiceId,
};
use tracing::info;

pub use crate::client::EverPayClient;
pub use crate::config::EverPayConfig;
pub use crate::rail::{EverPayRail, RAIL};
pub use crate::sale::{NoSales, Sale, SaleDirectory};

/// This plugin's compile-time identity.
pub static MANIFEST: PluginManifest = PluginManifest {
    id: PluginId::new("payments-ever-pay"),
    name: "Ever Pay",
    version: "0.1.0",
    description: "Ever Pay provider for the payments contract: a sold slot is a flow on the seller's own account.",
    capabilities: &[
        Capability::MoneyExecute,
        Capability::HttpOutbound,
        Capability::DbOwnSchema,
    ],
};

/// The migration set this plugin owns (D70).
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 20_261_106_120_000,
        name: "ever_pay_schema",
        sql: include_str!("../migrations/20261106120000_ever_pay_schema.sql"),
    },
    Migration {
        version: 20_261_106_140_000,
        name: "ever_pay_opening",
        sql: include_str!("../migrations/20261106140000_ever_pay_opening.sql"),
    },
    Migration {
        version: 20_261_106_160_000,
        name: "ever_pay_retry_and_claims",
        sql: include_str!("../migrations/20261106160000_ever_pay_retry_and_claims.sql"),
    },
    Migration {
        version: 20_261_107_040_000,
        name: "ever_pay_opening_last_sent",
        sql: include_str!("../migrations/20261107040000_ever_pay_opening_last_sent.sql"),
    },
    Migration {
        version: 20_261_107_120_000,
        name: "ever_pay_refund_pending",
        sql: include_str!("../migrations/20261107120000_ever_pay_refund_pending.sql"),
    },
    Migration {
        version: 20_261_211_010_000,
        name: "ever_pay_payee_routing",
        sql: include_str!("../migrations/20261211010000_ever_pay_payee_routing.sql"),
    },
];

/// The schema this plugin owns.
pub const SCHEMA: &str = "p_payments_ever_pay";

static PROVIDES: [ServiceId; 1] = [ServiceId::new(SERVICE_NAME)];

/// The plugin wrapper: validates the environment at init. The rail itself is built by the
/// composition root, which owns the database pool and the sale directory it needs.
#[derive(Debug, Default)]
pub struct EverPayPaymentsPlugin;

impl EverPayPaymentsPlugin {
    /// A new wrapper.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

#[async_trait]
impl Plugin for EverPayPaymentsPlugin {
    fn manifest(&self) -> &'static PluginManifest {
        &MANIFEST
    }

    fn provides(&self) -> &'static [ServiceId] {
        &PROVIDES
    }

    fn migrations(&self) -> Option<MigrationSet> {
        Some(MigrationSet {
            schema: SCHEMA,
            migrations: MIGRATIONS,
        })
    }

    async fn init(&self, cx: &PluginContext) -> PluginResult<()> {
        let config = EverPayConfig::from_env()
            .map_err(|error| PluginError::init(MANIFEST.id, error.to_string()))?;
        info!(
            plugin = cx.plugin().as_str(),
            url = config.url,
            mode = config.mode.as_str(),
            "ever pay rail configured"
        );
        Ok(())
    }

    fn register(&self, _registrar: &mut Registrar<'_>) -> PluginResult<Vec<Registration>> {
        // Executing money is not a registrar surface; the webhook route is mounted by the API.
        Ok(vec![])
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ever_now_payments_api::{CheckoutRail, PaymentRail};
    use ever_now_plugin_api::{BoxedPlugin, Capability};

    use super::{EverPayConfig, EverPayPaymentsPlugin, EverPayRail, MANIFEST, MIGRATIONS, NoSales};

    /// The seam is not a seam until it is tested: this rail coerces to the same `dyn PaymentRail`
    /// and `dyn CheckoutRail` the fake and Stripe do, and the plugin provides `payments`.
    #[tokio::test]
    async fn the_rail_and_the_plugin_both_fit_their_contracts() {
        let config =
            EverPayConfig::from_parts(Some("http://127.0.0.1:9"), Some("sk_test_x"), None, None)
                .unwrap();
        // A lazy pool: nothing connects until a query runs, and none does here.
        let pool = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://nobody@127.0.0.1:9/none")
            .unwrap();
        let rail = Arc::new(EverPayRail::new(config, pool, Arc::new(NoSales)).unwrap());
        let payments: Arc<dyn PaymentRail> = Arc::clone(&rail) as Arc<dyn PaymentRail>;
        assert_eq!(payments.rail().as_str(), "ever-pay");
        let _checkout: Arc<dyn CheckoutRail> = rail as Arc<dyn CheckoutRail>;

        let boxed: BoxedPlugin = Arc::new(EverPayPaymentsPlugin::new());
        assert_eq!(boxed.manifest().id, MANIFEST.id);
        assert_eq!(
            boxed.provides().first().map(|s| s.as_str()),
            Some(ever_now_payments_api::SERVICE_NAME)
        );
        assert_eq!(
            boxed.migrations().map(|set| set.schema),
            Some(super::SCHEMA)
        );
        assert!(MANIFEST.privileged().any(|c| c == Capability::MoneyExecute));
    }

    /// An unregistered `.sql` is a schema that silently never exists.
    #[test]
    fn every_migration_file_is_registered() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/migrations");
        let on_disk: Vec<String> = std::fs::read_dir(dir)
            .expect("migrations directory")
            .filter_map(|entry| {
                let name = entry.ok()?.file_name().to_string_lossy().into_owned();
                std::path::Path::new(&name)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("sql"))
                    .then_some(name)
            })
            .collect();
        for file in &on_disk {
            let (version, rest) = file.split_once('_').expect("versioned filename");
            let name = rest.trim_end_matches(".sql");
            assert!(
                MIGRATIONS
                    .iter()
                    .any(|m| m.name == name && m.version.to_string() == version),
                "migration file `{file}` is not in MIGRATIONS"
            );
        }
        assert_eq!(MIGRATIONS.len(), on_disk.len());
    }
}

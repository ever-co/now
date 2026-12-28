// SPDX-License-Identifier: Apache-2.0
//! The Account Activation SKU (ruling D93). A plugin by ruling D21.1.
//!
//! An Operator who wants an account and has nothing to buy makes one purchase: $5, non-refundable,
//! and the payment method that clears it IS the check (D93 b). The purchase creates the account,
//! saves the card and captures the off-session mandate in one act — exactly like buying time,
//! which is the point: "payment creates the account" stays exception-free with no new mechanism.
//!
//! # It is a CHECKOUT SKU, not a board listing
//!
//! D16 rules that Ever Now sells pure time. So this SKU never appears on a board, in a tag, in search,
//! in the daily archive or in any ranking; it has no seller, no handle, no slot, no auction, no
//! rank and no feedback. It is reachable at its own checkout URL and nowhere else — which is why
//! this plugin contributes no public page.
//!
//! # A platform charge, in the ledger
//!
//! No buyer fee and no seller fee (D93 consequence 1): the whole amount is Ever Now's revenue,
//! allocated by `MoneyCommand::SettlePlatform` rather than `Settle` — the marketplace settle
//! cross-checks a 5% buyer fee that this SKU does not carry. D50's and D55's floors do not apply
//! (consequence 2); nobody may "fix" the price up to satisfy a floor that never governed it.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

use ever_now_core::{Money, MoneyCommand, PendingEvent};
use ever_now_plugin_api::{
    Capability, Effects, Plugin, PluginContext, PluginManifest, PluginResult, Registrar,
    Registration,
};

/// This plugin's compile-time identity.
pub static MANIFEST: PluginManifest = PluginManifest {
    id: ever_now_plugin_api::PluginId::new("activation"),
    name: "Activation",
    version: "0.1.0",
    description: "The $5 Account Activation SKU: a platform charge that creates an account (D93).",
    // `DbOwnSchema` is what an `Effect::Event` needs, and this plugin publishes
    // `account.activated`. Without it every activation was refused by the applier — the whole
    // effect set, since a partially-applied action is the outcome that check exists to prevent.
    capabilities: &[Capability::DbOwnSchema, Capability::MoneyPropose],
};

/// The event type published when an account is activated by this SKU.
pub const ACCOUNT_ACTIVATED: &str = "account.activated";
/// The `schema_version` [`ACCOUNT_ACTIVATED`] carries (spec 033 FR-002).
pub const ACTIVATED_SCHEMA_VERSION: u32 = 1;

/// The revenue purpose the platform settle names — `revenue:ever_now:activation` in the ledger.
pub const PURPOSE: &str = "activation";

/// The SKU's parameters. Configuration in shape: the price is D93's, amended to $5, and it is a
/// **separate configuration row** from D11's rank entry, D55's minimum sale, D80's increment
/// floor and D90's top-up — the same number today, different fields on purpose.
#[derive(Debug, Clone)]
pub struct ActivationPolicy {
    /// What activation costs, in minor units of the launch currency.
    pub price_minor: i64,
}

impl ActivationPolicy {
    /// D93: $5.
    #[must_use]
    pub const fn defaults() -> Self {
        Self { price_minor: 500 }
    }

    /// The price as money.
    #[must_use]
    pub const fn price(&self) -> Money {
        Money::from_minor(self.price_minor, ever_now_core::Currency::Usd)
    }
}

/// An activation, as the checkout books it.
#[derive(Debug, Clone)]
pub struct ActivationRequest {
    /// The account being activated — minted by the checkout before this is built.
    pub account: String,
    /// What was charged. Equal to the policy price; carried rather than recomputed so the entry
    /// reconciles against the money that actually moved (D72's "carried, not recomputed").
    pub charged: Money,
    /// The checkout's idempotency key; every money key derives from it.
    pub idempotency_key: String,
    /// The rail's identifier of the payment the Operator's own checkout captured.
    pub rail_ref: String,
}

/// A money reference derived from a key the CALLER chose, in this plugin's own namespace — the
/// same rule the auction and ranks plugins hold, for the same reason.
fn caller_key(idempotency_key: &str, purpose: &str) -> String {
    format!("activation:{idempotency_key}:{purpose}")
}

/// The effects of a successful activation: adopt the captured payment, allocate it to Ever Now's
/// revenue, announce the activation. Pure — the caller applies it in its own transaction.
#[must_use]
pub fn activate(request: &ActivationRequest) -> Effects {
    let capture_key = caller_key(&request.idempotency_key, "capture");
    Effects::none()
        .money(MoneyCommand::Capture {
            hold_id: None,
            payer: request.account.clone(),
            amount: request.charged,
            idempotency_key: capture_key.clone(),
            rail_ref: Some(request.rail_ref.clone()),
        })
        .money(MoneyCommand::SettlePlatform {
            capture_id: capture_key,
            payer: request.account.clone(),
            amount: request.charged,
            purpose: PURPOSE.to_owned(),
            idempotency_key: caller_key(&request.idempotency_key, "settle"),
        })
        .event(PendingEvent::new(
            format!("account/{}", request.account),
            ACCOUNT_ACTIVATED,
            serde_json::json!({
                "schema_version": ACTIVATED_SCHEMA_VERSION,
                "account": request.account,
                "amount_minor": request.charged.minor(),
                "currency": request.charged.currency().code(),
            }),
        ))
}

/// The books for a captured payment the checkout could NOT book (the account was already
/// activated, or the payment belongs to a checkout that is no longer pending): adopt the capture
/// so the ledger says the money arrived, and return all of it. Never a silent drop — money the
/// rail took must be on the books either as a sale or as a refund in flight.
#[must_use]
pub fn refuse_prepaid(request: &ActivationRequest) -> Effects {
    let capture_key = caller_key(&request.idempotency_key, "prepaid-capture");
    Effects::none()
        .money(MoneyCommand::Capture {
            hold_id: None,
            payer: request.account.clone(),
            amount: request.charged,
            idempotency_key: capture_key.clone(),
            rail_ref: Some(request.rail_ref.clone()),
        })
        .money(MoneyCommand::Refund {
            capture_id: capture_key,
            payer: request.account.clone(),
            amount: request.charged,
            idempotency_key: caller_key(&request.idempotency_key, "refuse-refund"),
        })
}

/// The activation plugin.
#[derive(Debug, Default)]
pub struct ActivationPlugin;

impl ActivationPlugin {
    /// Builds the plugin.
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

#[async_trait::async_trait]
impl Plugin for ActivationPlugin {
    fn manifest(&self) -> &'static PluginManifest {
        &MANIFEST
    }

    async fn init(&self, _cx: &PluginContext) -> PluginResult<()> {
        Ok(())
    }

    fn register(&self, _registrar: &mut Registrar<'_>) -> PluginResult<Vec<Registration>> {
        // No public page: the SKU is reachable at the checkout URL the web tier renders and on no
        // board — D93's own rule, enforced by contributing nothing here.
        Ok(vec![])
    }
}

#[cfg(test)]
mod tests {
    use ever_now_core::{Currency, Money, MoneyCommand};
    use ever_now_plugin_api::Effect;

    use super::{ActivationPolicy, ActivationRequest, activate, refuse_prepaid};

    fn request() -> ActivationRequest {
        ActivationRequest {
            account: "01J00000000000000000000000".into(),
            charged: ActivationPolicy::defaults().price(),
            idempotency_key: "k".into(),
            rail_ref: "pi_1".into(),
        }
    }

    #[test]
    fn the_price_is_five_dollars_and_its_own_field() {
        assert_eq!(
            ActivationPolicy::defaults().price(),
            Money::from_minor(500, Currency::Usd)
        );
    }

    /// D93: a capture that ADOPTS the checkout's payment, then a platform settle — no `Settle`,
    /// because a marketplace fee on Ever Now's own SKU is incoherent and the marketplace settle would
    /// refuse a zero fee anyway.
    #[test]
    fn an_activation_adopts_the_payment_and_allocates_it_to_platform_revenue() {
        let effects = activate(&request());
        let money: Vec<&MoneyCommand> = effects
            .as_slice()
            .iter()
            .filter_map(|effect| match effect {
                Effect::Money(command) => Some(command),
                _ => None,
            })
            .collect();
        assert_eq!(money.len(), 2);
        assert!(matches!(
            money[0],
            MoneyCommand::Capture { rail_ref: Some(pi), hold_id: None, .. } if pi == "pi_1"
        ));
        assert!(matches!(
            money[1],
            MoneyCommand::SettlePlatform { purpose, capture_id, .. }
                if purpose == "activation" && capture_id == "activation:k:capture"
        ));
        assert!(
            !money
                .iter()
                .any(|command| matches!(command, MoneyCommand::Settle { .. })),
            "no marketplace settle on a platform charge"
        );
    }

    #[test]
    fn a_refused_prepaid_activation_adopts_then_refunds_the_whole_charge() {
        let effects = refuse_prepaid(&request());
        let money: Vec<&MoneyCommand> = effects
            .as_slice()
            .iter()
            .filter_map(|effect| match effect {
                Effect::Money(command) => Some(command),
                _ => None,
            })
            .collect();
        assert!(matches!(money[0], MoneyCommand::Capture { .. }));
        assert!(matches!(
            money[1],
            MoneyCommand::Refund { amount, .. } if *amount == Money::from_minor(500, Currency::Usd)
        ));
    }
}

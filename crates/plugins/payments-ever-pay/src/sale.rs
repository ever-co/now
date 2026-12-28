// SPDX-License-Identifier: Apache-2.0
//! What a capture pays for — the port the composition root fills.
//!
//! The payment contract's `CaptureRequest` names a payer, an amount and a key: everything a rail
//! needs when the platform is the merchant and pays the seller later by transfer. On Ever Pay's
//! `stripe_direct` pipe the money is taken **on the seller's own account, while the slot runs**, so
//! opening the flow also needs the seller, the slot's window and the two fees. Those are facts of
//! the auction plugin's sale, and a plugin may not read a sibling's tables (the tier rule), so this
//! crate states the question and the composition root — which already composes the auction's sale
//! facts (`ever_now_checkout::sale_facts`) — answers it.

use async_trait::async_trait;
use ever_now_core::Money;
use time::OffsetDateTime;

/// A decided sale: the slot a capture pays for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sale {
    /// The slot's id — the flow's `reference` is `ever-now:slot:<id>`.
    pub slot_id: String,
    /// The seller's account id (the Ever Pay payee's `external_id`).
    pub seller_account: String,
    /// When the slot's time begins.
    pub starts_at: OffsetDateTime,
    /// When it ends.
    pub ends_at: OffsetDateTime,
    /// What the seller's time sold for (the winning bid) — the flow's `cap`.
    pub price: Money,
    /// The buyer fee charged on top (`charged − bid`) — the flow's surcharge leg.
    pub buyer_fee: Money,
    /// The seller fee taken from the price — the flow's application-fee leg.
    pub seller_fee: Money,
}

impl Sale {
    /// What the buyer is charged in total: the price plus the buyer fee.
    ///
    /// # Errors
    /// On overflow or a currency mismatch.
    pub fn charged(&self) -> ever_now_core::Result<Money> {
        self.price.checked_add(self.buyer_fee)
    }
}

/// Finds the sale a capture movement pays for.
#[async_trait]
pub trait SaleDirectory: Send + Sync + 'static {
    /// The sale behind a capture, by the idempotency key the worker sent with it
    /// (`{rail}:{ledger entry ulid}`). `None` when the movement pays for no decided slot — the
    /// week/month lane captures at the BID, before the auction has decided which slot it buys.
    ///
    /// # Errors
    /// A storage failure, as text: the rail reports it as retryable.
    async fn sale_for_capture(&self, idempotency_key: &str) -> Result<Option<Sale>, String>;
}

/// A directory with no sales — for a composition with no auction, and for tests of everything
/// that is not a capture.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoSales;

#[async_trait]
impl SaleDirectory for NoSales {
    async fn sale_for_capture(&self, _idempotency_key: &str) -> Result<Option<Sale>, String> {
        Ok(None)
    }
}

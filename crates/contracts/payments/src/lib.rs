// SPDX-License-Identifier: Apache-2.0
//! `ever-now-payments-api` — the payment-rail contract (rulings D30, D66, D67).
//!
//! One trait, many rails. This is the seam that makes the gateway swappable: the worker's job
//! handlers speak this vocabulary, `ever-now-plugin-payments-stripe` and `ever-now-plugin-payments-fake`
//! implement it, and the composition root decides which one is live. The neutrality test comes
//! from ruling D30 and is stated as a property, not a hope: **if anything in this crate mentions a
//! provider's type, a provider's status value, or a fixed time window, it is wrong.**
//!
//! # Where this sits in the money path
//!
//! ```text
//! auction plugin ──proposes──> MoneyCommand            (vocabulary, ever-now-core)
//! plugin-host::apply ────────> ledger entry + job      (inside the caller's transaction)
//! worker job handler ──calls─> dyn PaymentRail         (THIS CONTRACT)
//! payments-stripe / payments-fake ──talks to──> the rail itself
//! webhooks / reconciliation ──> RailEvent ──> MoneyCommand::{RefundSettled, RefundFailed}, …
//! ```
//!
//! The rail is **never called inside a database transaction** — `apply()` ledgers the command and
//! enqueues a job; the job handler owns the retry, the idempotency key and posting the actual
//! outcome back. That layering already exists and this contract is written to fit it.
//!
//! # The lifecycle, mapped to [`ever_now_core::MoneyCommand`]
//!
//! | `MoneyCommand`   | rail call                | note |
//! |------------------|--------------------------|------|
//! | `Hold`           | [`PaymentRail::authorize`] | returns the rail's hold reference |
//! | `ReleaseHold`    | [`PaymentRail::release`]   | idempotent through the hold reference |
//! | `Capture`        | [`PaymentRail::capture`]   | with or without a prior hold |
//! | `Refund`         | [`PaymentRail::refund`]    | committed, not completed — resolves later |
//! | `RefundSettled`/`RefundFailed` | — | posted from a [`RailEvent`], never guessed |
//! | `Settle`         | — | pure ledger allocation; no rail call exists or should |
//! | `Transfer`       | [`PaymentRail::transfer`]  | funded by a named capture |
//! | `Payout`         | [`PaymentRail::payout`]    | money leaving for the seller's bank |
//!
//! # Identity is rail-neutral by construction
//!
//! Buyers and sellers are [`ever_now_core::AccountId`]s. A rail maps them to whatever it needs — a
//! customer object, a connected account, a wallet address — **in its own configuration or its own
//! schema**, never here. References the rail hands back ([`RailRef`]) are opaque: the core stores
//! them, echoes them back and compares them for equality, and may never parse one.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

pub mod checkout;

use async_trait::async_trait;
use ever_now_core::{AccountId, Money, PlatformEntity, Rail};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

pub use checkout::{
    CaptureMode, CheckoutRail, HostedSession, Inspected, InspectedStatus, Notification,
    NotificationAudience, NotificationError, NotificationKind, OnboardPayee, OnboardingLink,
    PayeeReadiness, PayeeStanding, PaymentRisk, PrepareHosted, PrepareIntent, PreparedIntent,
    RailMode, ReturnTo, Secret, VoidOutcome,
};

/// The service name a payments plugin provides and money-moving plugins require.
///
/// Lives here rather than in the plugin API so that both sides name the same string through the
/// same constant — `provides` and `requires` meeting on a typo is a boot failure with no author.
pub const SERVICE_NAME: &str = "payments";

/// A handle to an object that lives on a rail — a hold, a capture, a refund, a payout.
///
/// **The core never parses one.** It is stored, echoed back and compared for equality; that is
/// all. Carrying the rail is what makes replaying a reference against the wrong rail detectable
/// instead of silently creating a second movement.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RailRef {
    /// The rail this reference is meaningful on.
    pub rail: Rail,
    /// The rail's own identifier, opaque to everything but that rail.
    pub id: String,
}

impl RailRef {
    /// Builds a reference.
    #[must_use]
    pub fn new(rail: Rail, id: impl Into<String>) -> Self {
        Self {
            rail,
            id: id.into(),
        }
    }
}

/// An idempotency key, namespaced by rail.
///
/// Namespacing is not decoration: after a rail switch, an un-namespaced key from rail A replayed
/// against rail B is a *new* movement on B that the core believes is a duplicate of A's — a double
/// payment produced by a safety mechanism. [`IdempotencyKey::scoped`] makes the namespace
/// impossible to forget.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct IdempotencyKey(String);

impl IdempotencyKey {
    /// Namespaces a caller's key by the rail it is bound for.
    #[must_use]
    pub fn scoped(rail: &Rail, key: &str) -> Self {
        Self(format!("{}:{key}", rail.as_str()))
    }

    /// The key as the rail will see it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Who is paying, in Ever Now's vocabulary.
///
/// Deliberately **not** a provider customer id (D30). The rail resolves the account to whatever
/// it needs and owns that mapping.
/// `instrument` names *which* saved means of payment, opaquely, because a payer may have several
/// and a re-authorisation must reuse the same one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PayerRef {
    /// The Ever Now account legally accountable — for an agent, its operator.
    pub account: AccountId,
    /// The payer's chosen instrument on this rail, if one is already on file.
    pub instrument: Option<RailRef>,
}

/// Who is being paid, in Ever Now's vocabulary. Same reasoning as [`PayerRef`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PayeeRef {
    /// The Ever Now account being paid.
    pub account: AccountId,
    /// The payee's receiving position on this rail, if onboarding is complete.
    pub position: Option<RailRef>,
}

/// Commit a payer's funds without taking them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorizeRequest {
    /// The merchant of record for this movement (ruling D66) — selects the rail's credentials.
    pub entity: PlatformEntity,
    /// Who is being held against.
    pub payer: PayerRef,
    /// How much.
    pub amount: Money,
    /// The deadline the caller needs the hold to survive until, when it has one. The rail answers
    /// with what it actually granted in [`RailHold::expires_at`] — a returned fact, never an
    /// assumption; a rail that cannot meet the deadline refuses rather than silently granting
    /// less.
    #[serde(with = "time::serde::rfc3339::option")]
    pub hold_until: Option<OffsetDateTime>,
    /// The same key must never produce a second hold.
    pub idempotency_key: IdempotencyKey,
    /// An authorisation the payer's own interaction already placed (a checkout), to **adopt**
    /// rather than create: the rail retrieves it, verifies that it is held for this amount, and
    /// answers with it. `None` authorises against the payer's saved instrument. Adopting keeps
    /// exactly one bookkeeping mechanism — the movement is still recorded and confirmed by the
    /// worker — while never minting a second hold for one purchase.
    #[serde(default)]
    pub existing_hold: Option<RailRef>,
}

/// The rail committed the payer's funds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RailHold {
    /// The hold, as the rail knows it.
    pub reference: RailRef,
    /// What was held.
    pub amount: Money,
    /// When the hold lapses on its own, where the rail states one. **What was actually granted**,
    /// which on some rails varies per instrument and is only learnt from the authorisation itself.
    #[serde(with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
    /// The instrument the rail actually charged, when it can name one — how a saved means of
    /// payment is persisted without the core parsing anything.
    #[serde(default)]
    pub instrument: Option<RailRef>,
    /// The contact the rail collected from the payer during their own interaction, returned as a
    /// fact. Never the authority for an account's address — the caller compares it against what
    /// it recorded at checkout and parks a mismatch.
    #[serde(default)]
    pub payer_contact: Option<String>,
}

/// Take the money — from a prior hold, or outright.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureRequest {
    /// The merchant of record for this movement (ruling D66).
    pub entity: PlatformEntity,
    /// The hold being captured. `None` charges outright — the capture lane, and buy-now.
    pub hold: Option<RailRef>,
    /// Who is being charged.
    pub payer: PayerRef,
    /// How much. May be less than the hold (a partial capture); never more.
    pub amount: Money,
    /// The same key must never produce a second charge.
    pub idempotency_key: IdempotencyKey,
    /// A payment the payer's own interaction already made or authorised (a checkout). The rail
    /// captures it if it is still held, or **adopts** it if the rail already captured it —
    /// verifying the amount either way — and never charges the instrument a second time.
    #[serde(default)]
    pub existing: Option<RailRef>,
}

/// The rail took the money.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RailCapture {
    /// The capture, as the rail knows it — the reference refunds and transfers are made against.
    pub reference: RailRef,
    /// What was captured.
    pub amount: Money,
    /// The instrument the rail actually charged, when it can name one.
    #[serde(default)]
    pub instrument: Option<RailRef>,
    /// The contact the rail collected from the payer, as a fact (see [`RailHold::payer_contact`]).
    #[serde(default)]
    pub payer_contact: Option<String>,
}

/// Give back an uncaptured hold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseRequest {
    /// The merchant of record for this movement (ruling D66).
    pub entity: PlatformEntity,
    /// The hold to release.
    pub hold: RailRef,
    /// The amount originally held. The rail does not need it to cancel, but the caller's reversal
    /// entry cannot balance without it, so carrying it keeps the pair
    /// inseparable.
    pub amount: Money,
    /// Releasing is idempotent through the hold reference alone; the key exists so every rail call
    /// is replay-safe by the same mechanism, not by per-method exception.
    pub idempotency_key: IdempotencyKey,
}

/// Return captured money, in whole or in part.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefundRequest {
    /// The merchant of record for this movement (ruling D66).
    pub entity: PlatformEntity,
    /// The capture being refunded.
    pub capture: RailRef,
    /// How much — a partial refund is the pro-rata case on a long slot.
    pub amount: Money,
    /// The same key must never produce a second refund.
    pub idempotency_key: IdempotencyKey,
}

/// Where a refund stands.
///
/// A refund the rail **rejected** is a successful call in a terminal state, not an error: the
/// rail did what was asked and the answer was no. Treating it as [`RailError`] invites a retry
/// loop against an instrument that will refuse forever — while the ledger claims the buyer was
/// repaid.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum RefundStatus {
    /// The rail accepted the refund; the money has not landed. Normal, and can last days.
    /// Resolved by a [`RailEventKind::RefundSettled`] or [`RailEventKind::RefundFailed`].
    Pending,
    /// The money reached the buyer.
    Settled,
    /// The rail could not return the money — an expired or closed card is documented and
    /// expected. The obligation is still Ever Now's, and an out-of-band process must reach the buyer.
    Failed {
        /// The rail's reason, opaque text for support — never for logic.
        reason: String,
    },
}

/// The rail committed to (or resolved) a refund.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RailRefund {
    /// The refund, as the rail knows it.
    pub reference: RailRef,
    /// How much.
    pub amount: Money,
    /// Where it stands right now. [`RefundStatus::Pending`] is the common honest answer.
    pub status: RefundStatus,
}

/// Move settled money to a seller's position on the rail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferRequest {
    /// The merchant of record for this movement (ruling D66).
    pub entity: PlatformEntity,
    /// Who receives it.
    pub payee: PayeeRef,
    /// How much.
    pub amount: Money,
    /// The capture this transfer is funded by. Required, not optional: some rails need it to move
    /// allocated funds, and D1's tranches are many transfers against **one** capture — a
    /// relationship that is inexpressible without naming the source.
    pub source_capture: RailRef,
    /// The same key must never produce a second transfer.
    pub idempotency_key: IdempotencyKey,
}

/// The rail moved the money to the seller's position.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RailTransfer {
    /// The transfer, as the rail knows it.
    pub reference: RailRef,
    /// What was moved.
    pub amount: Money,
}

/// Send money from the seller's position to the seller's own bank — what D3's trust ladder
/// schedules. Distinct from a transfer for the same reason `MoneyCommand` keeps `Settle` and
/// `Payout` apart: "owed" and "gone" must stay separately visible.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PayoutRequest {
    /// The merchant of record for this movement (ruling D66).
    pub entity: PlatformEntity,
    /// Who is being paid out.
    pub payee: PayeeRef,
    /// How much.
    pub amount: Money,
    /// The same key must never produce a second payout.
    pub idempotency_key: IdempotencyKey,
}

/// The rail sent the money on its way to the seller's bank.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RailPayout {
    /// The payout, as the rail knows it.
    pub reference: RailRef,
    /// What was sent.
    pub amount: Money,
}

/// A rail call failed.
///
/// Three variants, because the caller has exactly three reactions: tell the payer, retry the same
/// call with the same idempotency key, or stop and never retry. A job handler that cannot tell
/// "retry" from "give up" retries everything, and retrying a permanent failure forever is how a
/// queue fills with poison.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum RailError {
    /// The payer's instrument said no. Terminal for **this attempt** — whether to walk the bid
    /// ladder or ask for another card is the caller's product decision, not a retry.
    #[error("payer declined: {reason}")]
    Declined {
        /// The rail's reason, opaque text for support and receipts — never for logic.
        reason: String,
    },

    /// The rail is unreachable, rate-limiting, or erroring on its side. Retry with backoff and
    /// the **same** idempotency key; that key is what makes the retry safe.
    #[error("rail unavailable, retry with the same key: {message}")]
    Retryable {
        /// What the rail said, for the operator.
        message: String,
    },

    /// The request cannot succeed as posed — an unknown reference, an unsupported currency, a
    /// policy refusal, a capture exceeding its hold. Retrying reproduces it; the job must stop
    /// and a human or a compensating command must act.
    #[error("permanent rail failure: {message}")]
    Permanent {
        /// What is wrong, for the operator.
        message: String,
    },
}

impl RailError {
    /// Whether retrying the same call with the same idempotency key could plausibly succeed.
    ///
    /// The same question [`ever_now_core::EverNowError::is_retryable`] answers one tier down, kept
    /// method-for-method compatible so a job runner treats both vocabularies identically.
    #[must_use]
    pub const fn is_retryable(&self) -> bool {
        matches!(self, Self::Retryable { .. })
    }
}

/// Something the rail says happened, delivered by webhook or found by reconciliation.
///
/// **Always a hint to go and look, never a fact to post blindly** — the job handler that receives
/// one confirms against the rail before proposing the matching `MoneyCommand`. The `raw` payload
/// is kept for the audit trail precisely because this type deliberately forgets the rail's own
/// vocabulary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RailEvent {
    /// The object this event concerns.
    pub reference: RailRef,
    /// What happened, in rail-neutral terms.
    pub kind: RailEventKind,
    /// When the rail says it happened.
    #[serde(with = "time::serde::rfc3339")]
    pub occurred_at: OffsetDateTime,
    /// The rail's own payload, unparsed, for the audit trail.
    pub raw: serde_json::Value,
}

/// What a rail can report happening after the fact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum RailEventKind {
    /// An uncaptured hold lapsed on its own.
    HoldExpired,
    /// A capture's money actually settled.
    CaptureSettled,
    /// A capture the rail had ACCEPTED was declined afterwards, with nothing taken.
    ///
    /// A rail that takes the money while the time runs (Ever Pay's direct pipe authorizes a slot's
    /// block on the seller's account when the slot starts) answers the capture call with a
    /// commitment, and learns only later that the buyer's card refused. Resolved like a capture
    /// declined at once: the capture's optimistic entries are reversed and the block is voided.
    CaptureFailed {
        /// The rail's reason, opaque text for support.
        reason: String,
    },
    /// A refund reached the buyer. Feeds `MoneyCommand::RefundSettled`.
    RefundSettled,
    /// A refund could not be completed; the money is still Ever Now's obligation. Feeds
    /// `MoneyCommand::RefundFailed`.
    RefundFailed {
        /// The rail's reason, opaque text for support.
        reason: String,
    },
    /// Someone is contesting a settled payment.
    DisputeOpened {
        /// The contested amount.
        amount: Money,
    },
    /// A contest resolved.
    DisputeClosed {
        /// True when the dispute was decided against Ever Now — the money is gone.
        upheld: bool,
    },
    /// A payout reached the seller's bank.
    PayoutSettled,
    /// A payout could not be completed; the money returned to the seller's position.
    PayoutFailed {
        /// The rail's reason, opaque text for support.
        reason: String,
    },
}

/// A payment rail.
///
/// **Object-safe by construction**: the composition root holds `Arc<dyn PaymentRail>`, so which
/// rail is live is a wiring decision — exactly the property that lets `payments-fake` stand in
/// for Stripe in every test and in the self-host demo. A test pins dyn-compatibility, because
/// losing it is a compile error a long way from its cause.
///
/// Every method takes the [`PlatformEntity`] (inside its request) and an [`IdempotencyKey`], and
/// speaks [`Money`] — never floats, never a provider's types.
#[async_trait]
pub trait PaymentRail: Send + Sync + 'static {
    /// Which rail this is — the value stored on ledger entries and stamped into [`RailRef`]s.
    fn rail(&self) -> &Rail;

    /// Commit the payer's funds without taking them (`MoneyCommand::Hold`).
    ///
    /// # Errors
    /// [`RailError::Declined`] when the instrument refuses; [`RailError::Retryable`] /
    /// [`RailError::Permanent`] per their contracts.
    async fn authorize(&self, request: AuthorizeRequest) -> Result<RailHold, RailError>;

    /// Take the money, from a hold or outright (`MoneyCommand::Capture`).
    ///
    /// # Errors
    /// [`RailError::Permanent`] when the hold is unknown, already spent, or smaller than the
    /// amount; [`RailError::Declined`] / [`RailError::Retryable`] per their contracts.
    async fn capture(&self, request: CaptureRequest) -> Result<RailCapture, RailError>;

    /// Give back an uncaptured hold (`MoneyCommand::ReleaseHold`). Idempotent: releasing a hold
    /// that is already released is success, not an error.
    ///
    /// # Errors
    /// [`RailError::Permanent`] when the hold is unknown or already captured;
    /// [`RailError::Retryable`] per its contract.
    async fn release(&self, request: ReleaseRequest) -> Result<(), RailError>;

    /// Return captured money (`MoneyCommand::Refund`).
    ///
    /// A [`RailRefund`] in [`RefundStatus::Failed`] is a **successful call**; see
    /// [`RefundStatus`] for why.
    ///
    /// # Errors
    /// [`RailError::Permanent`] when the capture is unknown or the refund exceeds it;
    /// [`RailError::Retryable`] per its contract.
    async fn refund(&self, request: RefundRequest) -> Result<RailRefund, RailError>;

    /// Move settled money to the seller's position (`MoneyCommand::Transfer`), funded by a named
    /// capture.
    ///
    /// # Errors
    /// [`RailError::Permanent`] when the source capture is unknown or exhausted;
    /// [`RailError::Retryable`] per its contract.
    async fn transfer(&self, request: TransferRequest) -> Result<RailTransfer, RailError>;

    /// Send money from the seller's position to their bank (`MoneyCommand::Payout`).
    ///
    /// # Errors
    /// [`RailError::Permanent`] when the payee cannot receive; [`RailError::Retryable`] per its
    /// contract.
    async fn payout(&self, request: PayoutRequest) -> Result<RailPayout, RailError>;
}

/// A rail that can hand back the facts it has accumulated since it was last asked.
///
/// # Why this is a separate trait and not a `PaymentRail` method
///
/// A real rail delivers [`RailEvent`]s by webhook: an HTTP route receives them, and the rail
/// object itself has nothing to drain. Making this a `PaymentRail` method would force every
/// provider to implement a shape only an in-process rail can honour, and the honest implementation
/// for Stripe would be `Vec::new()` — a method that always answers "nothing happened" is worse than
/// no method, because a caller cannot tell it from a rail that is genuinely quiet.
///
/// So it is an **optional capability**, discovered by whether the composition root has one. The
/// fake implements it and becomes drivable end to end without a network; Stripe does not implement
/// it and is driven by its webhook route instead. Both use the same
/// `RailEvent -> MoneyCommand` resolution on the other side.
#[async_trait]
pub trait RailOutcomes: Send + Sync + 'static {
    /// The unacknowledged facts accumulated so far, oldest first.
    ///
    /// Reading is deliberately non-destructive. The consumer acknowledges only facts whose
    /// ledger transaction committed, so a crash or rejected resolution presents the same fact on
    /// the next pass instead of losing the only proof of what the rail did.
    async fn pending(&self) -> Vec<RailEvent>;

    /// Removes facts whose consumer-side transaction committed.
    async fn acknowledge(&self, events: &[RailEvent]);
}

/// Shared rails delegate, so a binary can hold one `Arc` and hand clones to the worker, the
/// webhook route and the reconciler without wrapping it at each call site.
#[async_trait]
impl<T: PaymentRail + ?Sized> PaymentRail for std::sync::Arc<T> {
    fn rail(&self) -> &Rail {
        (**self).rail()
    }

    async fn authorize(&self, request: AuthorizeRequest) -> Result<RailHold, RailError> {
        (**self).authorize(request).await
    }

    async fn capture(&self, request: CaptureRequest) -> Result<RailCapture, RailError> {
        (**self).capture(request).await
    }

    async fn release(&self, request: ReleaseRequest) -> Result<(), RailError> {
        (**self).release(request).await
    }

    async fn refund(&self, request: RefundRequest) -> Result<RailRefund, RailError> {
        (**self).refund(request).await
    }

    async fn transfer(&self, request: TransferRequest) -> Result<RailTransfer, RailError> {
        (**self).transfer(request).await
    }

    async fn payout(&self, request: PayoutRequest) -> Result<RailPayout, RailError> {
        (**self).payout(request).await
    }
}

#[cfg(test)]
mod tests {
    use ever_now_core::{Currency, Money, Rail};

    use super::{
        AuthorizeRequest, CaptureRequest, IdempotencyKey, PaymentRail, PayoutRequest, RailCapture,
        RailError, RailHold, RailPayout, RailRef, RailRefund, RailTransfer, RefundRequest,
        RefundStatus, ReleaseRequest, TransferRequest,
    };

    /// The smallest implementation that satisfies the trait — enough to pin dyn-compatibility.
    struct NullRail(Rail);

    #[async_trait::async_trait]
    impl PaymentRail for NullRail {
        fn rail(&self) -> &Rail {
            &self.0
        }

        async fn authorize(&self, request: AuthorizeRequest) -> Result<RailHold, RailError> {
            Ok(RailHold {
                reference: RailRef::new(self.0.clone(), "hold"),
                amount: request.amount,
                expires_at: None,
                instrument: None,
                payer_contact: None,
            })
        }

        async fn capture(&self, request: CaptureRequest) -> Result<RailCapture, RailError> {
            Ok(RailCapture {
                reference: RailRef::new(self.0.clone(), "capture"),
                amount: request.amount,
                instrument: None,
                payer_contact: None,
            })
        }

        async fn release(&self, _request: ReleaseRequest) -> Result<(), RailError> {
            Ok(())
        }

        async fn refund(&self, request: RefundRequest) -> Result<RailRefund, RailError> {
            Ok(RailRefund {
                reference: RailRef::new(self.0.clone(), "refund"),
                amount: request.amount,
                status: RefundStatus::Pending,
            })
        }

        async fn transfer(&self, request: TransferRequest) -> Result<RailTransfer, RailError> {
            Ok(RailTransfer {
                reference: RailRef::new(self.0.clone(), "transfer"),
                amount: request.amount,
            })
        }

        async fn payout(&self, request: PayoutRequest) -> Result<RailPayout, RailError> {
            Ok(RailPayout {
                reference: RailRef::new(self.0.clone(), "payout"),
                amount: request.amount,
            })
        }
    }

    /// The composition root holds `Arc<dyn PaymentRail>`; if this stops compiling, the failure
    /// surfaces far from its cause — hence a dedicated test, the same way `ever-now-plugin-api` pins
    /// it for `Plugin`.
    #[test]
    fn the_trait_is_dyn_compatible() {
        let rail: std::sync::Arc<dyn PaymentRail> =
            std::sync::Arc::new(NullRail(Rail::new("null").unwrap()));
        assert_eq!(rail.rail().as_str(), "null");
    }

    #[test]
    fn idempotency_keys_are_namespaced_by_rail() {
        let stripe = Rail::new("stripe").unwrap();
        let fake = Rail::new("fake").unwrap();
        // The same caller key on two rails must be two different keys, or a rail switch replays
        // rail A's history as new movements on rail B.
        assert_ne!(
            IdempotencyKey::scoped(&stripe, "bid-01J9"),
            IdempotencyKey::scoped(&fake, "bid-01J9")
        );
        assert_eq!(
            IdempotencyKey::scoped(&stripe, "bid-01J9").as_str(),
            "stripe:bid-01J9"
        );
    }

    #[test]
    fn only_the_retryable_variant_invites_a_retry() {
        assert!(
            RailError::Retryable {
                message: "503".into()
            }
            .is_retryable()
        );
        // Controls: the check must be able to say no, or a poison job retries forever.
        assert!(
            !RailError::Declined {
                reason: "card_declined".into()
            }
            .is_retryable()
        );
        assert!(
            !RailError::Permanent {
                message: "unknown capture".into()
            }
            .is_retryable()
        );
    }

    #[test]
    fn a_failed_refund_is_a_result_not_an_error() {
        // The type system must allow "the call worked, the refund did not" — that is the whole
        // point of two-phase refunds.
        let refund = RailRefund {
            reference: RailRef::new(Rail::new("fake").unwrap(), "r_1"),
            amount: Money::from_minor(500, Currency::Usd),
            status: RefundStatus::Failed {
                reason: "expired_or_canceled_card".into(),
            },
        };
        assert!(matches!(refund.status, RefundStatus::Failed { .. }));
    }

    #[test]
    fn requests_and_events_survive_the_job_queue() {
        // Rail calls ride job payloads (JSON), so the request types must round-trip exactly.
        let request = AuthorizeRequest {
            entity: ever_now_core::PlatformEntity::new("ever-technologies-ltd").unwrap(),
            payer: super::PayerRef {
                account: ulid::Ulid::nil(),
                instrument: Some(RailRef::new(Rail::new("fake").unwrap(), "instr_1")),
            },
            amount: Money::from_minor(9_500, Currency::Usd),
            hold_until: None,
            idempotency_key: IdempotencyKey::scoped(&Rail::new("fake").unwrap(), "bid-1"),
            existing_hold: None,
        };
        let json = serde_json::to_string(&request).unwrap();
        let back: AuthorizeRequest = serde_json::from_str(&json).unwrap();
        assert_eq!(back, request);
    }

    /// A request or fact serialised BEFORE the adopt fields existed still parses: the worker
    /// stores commands and facts as JSON, and an upgrade must not orphan them.
    #[test]
    fn facts_stored_before_the_adopt_fields_still_parse() {
        let old = serde_json::json!({
            "reference": { "rail": "fake", "id": "h1" },
            "amount": { "minor": 500, "currency": "USD" },
            "expires_at": null
        });
        let hold: RailHold = serde_json::from_value(old).unwrap();
        assert_eq!(hold.instrument, None);
        assert_eq!(hold.payer_contact, None);
        let old = serde_json::json!({
            "reference": { "rail": "fake", "id": "c1" },
            "amount": { "minor": 500, "currency": "USD" }
        });
        let capture: RailCapture = serde_json::from_value(old).unwrap();
        assert_eq!(capture.instrument, None);
    }
}

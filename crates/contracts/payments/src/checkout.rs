// SPDX-License-Identifier: Apache-2.0
//! The checkout half of the payment contract — the buyer's own interaction with a rail.
//!
//! [`crate::PaymentRail`] moves money the worker asks it to move. This trait covers everything
//! that happens *before* the worker is involved: a buyer puts an instrument in front of the rail
//! in their browser, the rail tells Ever Now about it by notification, and Ever Now goes and looks. It
//! is a **separate, optional capability trait** for the same reason [`crate::RailOutcomes`] is:
//! a rail with no browser surface has nothing honest to implement here, and a method that always
//! answers "nothing" is worse than no method.
//!
//! # The one rule, restated for this half
//!
//! Nothing here names a provider's type, status value, event name, or fixed window (ruling D30,
//! consequence 1). A rail's six-state answer to "what happened to this payment" is the whole
//! vocabulary the handlers need; a status the rail cannot map lands in
//! [`InspectedStatus::Failed`] with an `unmapped:` reason and is parked, never guessed.
//!
//! # A notification is a hint to go and look
//!
//! [`CheckoutRail::verify_notification`] proves a delivery came from the rail and says what it
//! is *about*. The handler then calls [`CheckoutRail::inspect`] and acts on the rail's current
//! answer — which is also what makes out-of-order delivery harmless: two notifications for one
//! payment both resolve to the same inspection.

use std::collections::BTreeMap;

use async_trait::async_trait;
use ever_now_core::{Money, PlatformEntity};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::{IdempotencyKey, RailError, RailEventKind, RailRef};

/// A value that must reach exactly one place — a browser, a mail — and no log.
///
/// The redacting `Debug` is the whole point: a `PreparedIntent` travels through handler code
/// that logs on failure, and the browser credential inside it would otherwise be one
/// `{request:?}` away from every log sink.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    /// Wraps a secret.
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The value, for the one place that is allowed to see it.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

/// Whether the buyer's payment is taken at once or only committed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureMode {
    /// Commit the funds now, take them later (the hold lane: authorise at bid, capture at win).
    Deferred,
    /// Take the funds at once (the capture lane, claims, activation).
    Immediate,
}

/// Which side of the rail's test/live line a set of credentials sits on.
///
/// Returned on every prepared payment so a surface can render the banner and a stored checkout
/// row can never be mistaken for real money in a report (D81: nothing takes real money until
/// counsel signs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RailMode {
    /// Test credentials: no real money moves.
    Test,
    /// Live credentials: real money.
    Live,
}

impl RailMode {
    /// The stored token.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Test => "test",
            Self::Live => "live",
        }
    }
}

/// Prepare a payment the buyer will complete in their browser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrepareIntent {
    /// The merchant of record (D66) — selects the rail's credentials.
    pub entity: PlatformEntity,
    /// What the buyer is charged, fees included.
    pub amount: Money,
    /// Deferred (hold lane) or immediate.
    pub capture: CaptureMode,
    /// The rail's own payer object for this person, when the caller already knows it — resolved
    /// by the caller from the rail's persisted mapping and handed over opaque. `None` asks the
    /// rail to create one; it comes back in [`PreparedIntent::payer`] for the caller to persist.
    pub payer: Option<RailRef>,
    /// The address the buyer typed at checkout. The rail records it on the payment; it is never
    /// the authority for the account (the caller's own record is).
    pub payer_contact: String,
    /// Whether `payer` is the signed-in account's own, not one found for an address typed at a
    /// signed-out checkout. Only then may a rail pay with a method the payer saved before: an
    /// address is not proof of who is paying.
    pub payer_is_account: bool,
    /// Ask the rail to keep the instrument for later off-session use (D93: the mandate).
    pub save_instrument: bool,
    /// What the buyer's statement says, when the rail lets a caller add to the brand.
    pub descriptor_suffix: Option<String>,
    /// Opaque key/values the rail stores on the payment and echoes in every notification about
    /// it. The caller's checkout id lives here, which is how a notification finds its checkout.
    pub metadata: BTreeMap<String, String>,
    /// The same key must never produce a second payment.
    pub idempotency_key: IdempotencyKey,
}

/// A payment the buyer can now complete in their browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedIntent {
    /// The payment, as the rail knows it.
    pub reference: RailRef,
    /// What the browser presents to the rail to complete the payment. Redacted in `Debug`.
    pub browser_credential: Secret,
    /// The public key the browser initialises the rail's script with. Served, never baked into a
    /// build: the web has no rail key at build time.
    pub browser_key: String,
    /// Test or live, from the credentials that prepared it.
    pub mode: RailMode,
    /// The rail's payer object — the one handed in, or the one the rail created.
    pub payer: Option<RailRef>,
}

/// Where a hosted page sends the buyer afterwards.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReturnTo {
    /// After a completed payment.
    pub success: String,
    /// After the buyer backs out.
    pub cancel: String,
}

/// Prepare a payment on the rail's own hosted page (the fallback surface, D83).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrepareHosted {
    /// The merchant of record (D66).
    pub entity: PlatformEntity,
    /// What the buyer is charged, fees included.
    pub amount: Money,
    /// Deferred or immediate.
    pub capture: CaptureMode,
    /// What the page calls the thing being bought — one line, no product catalogue.
    pub label: String,
    /// The rail's payer object, when known (see [`PrepareIntent::payer`]).
    pub payer: Option<RailRef>,
    /// The address recorded at checkout.
    pub payer_contact: String,
    /// Where the page returns the buyer.
    pub return_to: ReturnTo,
    /// When the page stops accepting payment.
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
    /// Stored on the payment the page creates, so its notifications find the checkout.
    pub metadata: BTreeMap<String, String>,
    /// The same key must never produce a second page.
    pub idempotency_key: IdempotencyKey,
}

/// A hosted page the buyer can be sent to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostedSession {
    /// The page, as the rail knows it — what a notification about it names.
    pub reference: RailRef,
    /// Where to send the buyer.
    pub url: String,
    /// When the page stops accepting payment.
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
}

/// Where a payment stands, in six words. The whole vocabulary a handler needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum InspectedStatus {
    /// Nothing has been presented yet, or the last attempt was declined and the buyer may try
    /// another instrument on the same payment.
    AwaitingPayer,
    /// The rail is deciding — a delayed-notification method. Neither held nor captured.
    Processing,
    /// Funds are committed and not yet taken.
    Held,
    /// Funds are taken.
    Captured,
    /// The payment was cancelled — by the rail, by expiry, or by Ever Now.
    Cancelled,
    /// The rail answered with something this contract cannot represent, or the payment failed
    /// terminally. Parked, never guessed.
    Failed {
        /// The rail's reason, opaque text for support and for the parked-job note.
        reason: String,
    },
}

/// What a rail's own fraud screen said about a payment's card (spec 040 FR-018).
///
/// A field that is `None` was not said. It never means "low", and nothing in Ever Now decides by it:
/// it is handed to the seller of a trial, who decides what to do with it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaymentRisk {
    /// The rail's word for the risk it saw.
    pub level: Option<String>,
    /// The country the card was issued in, two letters.
    pub card_country: Option<String>,
}

/// A payment, as the rail currently sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inspected {
    /// The payment.
    pub reference: RailRef,
    /// Where it stands right now.
    pub status: InspectedStatus,
    /// What is held or captured.
    pub amount: Money,
    /// The instrument that was used, when the rail can name one.
    pub instrument: Option<RailRef>,
    /// The rail's stable identity for the CARD behind that instrument, where it has one.
    ///
    /// Distinct from [`Self::instrument`] and the distinction is the whole point: an instrument
    /// reference is per-payer, so the same card used by two accounts is two references and reads as
    /// two strangers. This is the identity that is the same across payers, which is what D10 means
    /// by *"board credit only from distinct payment fingerprints"* and spec 019 FR-040 by *"shared
    /// payment instrument"*.
    ///
    /// Rail-neutral by intent rather than by accident: every rail that can tell one card from
    /// another has some version of this, and none of them should have to be named here.
    ///
    /// 🛑 It is the RAIL'S OWN derivation, never the provider's identifier as the provider states
    /// it. Spec 019 FR-043 forbids keeping a reusable provider identifier, so a rail that has one
    /// digests it under a deployment-held pepper before it reaches this field — the raw value dies
    /// at the boundary where it was produced, and nothing downstream, this struct included, has
    /// ever held it. Two payments on one card still carry one string, which is the only property
    /// a linkage rule needs from it.
    ///
    /// `None` means UNKNOWN — the rail did not say, or cannot. **Never "distinct".** A linkage rule
    /// that treats an absent identity as evidence of distinctness grants credit for missing data,
    /// which is the silent pass this whole defence exists to prevent.
    #[serde(default)]
    pub instrument_identity: Option<String>,
    /// What the rail's fraud screen said, where it has one and has judged this payment.
    #[serde(default)]
    pub risk: Option<PaymentRisk>,
    /// The rail's payer object, when the payment carries one.
    pub payer: Option<RailRef>,
    /// The contact the rail collected, as a fact.
    pub payer_contact: Option<String>,
    /// The capture the rail made, when it has: the reference refunds and transfers run against.
    pub capture_reference: Option<RailRef>,
    /// The key/values stored at preparation, echoed back.
    pub metadata: BTreeMap<String, String>,
    /// When a held payment lapses on its own, where the rail states one.
    #[serde(with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
}

/// What cancelling a prepared payment did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum VoidOutcome {
    /// The payment is cancelled — now, or already. Nothing is held or taken.
    Voided,
    /// The rail refused: the payment is held, taken, or being decided. Money is real and the
    /// caller must treat it as such rather than assume it went away.
    Refused {
        /// Where the payment actually stands.
        status: InspectedStatus,
    },
}

/// Which of a rail's notification streams a delivery arrived on.
///
/// A rail that signs deliveries about its own objects and deliveries about its payees'
/// objects with different secrets needs the caller to say which it is checking against — one
/// route that tried both would turn "wrong secret" into a silent success path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationAudience {
    /// Deliveries about the platform's own payments.
    Platform,
    /// Deliveries about payees' receiving positions.
    Payees,
}

/// What a verified notification is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum NotificationKind {
    /// A deferred payment is now held.
    HoldPlaced,
    /// A payment is now captured.
    CaptureSucceeded,
    /// The last attempt failed; the buyer may try again on the same payment.
    PaymentFailed,
    /// The payment was cancelled.
    Cancelled,
    /// A hosted page completed; the payment it produced is in [`Notification::reference`] when
    /// the rail knows it.
    HostedCompleted,
    /// A refund resolved, one way or the other.
    Refund(RailEventKind),
    /// A dispute opened or closed.
    Dispute(RailEventKind),
    /// A payee's receiving position changed.
    PayeeUpdated,
    /// A payout resolved.
    Payout(RailEventKind),
    /// A capture the rail had accepted resolved after the fact ([`RailEventKind::CaptureFailed`]).
    Capture(RailEventKind),
    /// A delivery this contract does not act on. Recorded, answered, never retried.
    Unhandled(String),
}

/// A verified delivery from the rail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notification {
    /// The rail's own id for the delivery — the replay key.
    pub event_id: String,
    /// What it is about.
    pub kind: NotificationKind,
    /// The object it concerns, when it concerns one.
    pub reference: Option<RailRef>,
    /// For [`NotificationKind::HostedCompleted`]: the hosted page, when the payment reference
    /// is the page's payment rather than the page itself.
    pub hosted: Option<RailRef>,
    /// When the rail says it happened.
    #[serde(with = "time::serde::rfc3339")]
    pub occurred_at: OffsetDateTime,
    /// The metadata on the object, as the delivery carries it — a hint for routing, never a
    /// fact to act on without inspecting.
    pub metadata: BTreeMap<String, String>,
    /// The object payload, unparsed, for the audit trail of refund and dispute facts.
    pub raw: serde_json::Value,
}

/// Why a delivery was not accepted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum NotificationError {
    /// The signature does not verify, or is missing or malformed. Nothing about the body may be
    /// trusted.
    #[error("notification signature rejected: {0}")]
    Unverified(String),
    /// The signature verifies but the body is not a delivery this rail recognises.
    #[error("notification body rejected: {0}")]
    Malformed(String),
    /// The rail has no secret configured for this entity and audience.
    #[error("no notification secret for entity `{entity}` audience {audience:?}")]
    NotConfigured {
        /// The entity.
        entity: String,
        /// The stream.
        audience: NotificationAudience,
    },
}

/// Start a payee's onboarding on the rail (D77: the rail holds the seller's position).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnboardPayee {
    /// The merchant of record (D66).
    pub entity: PlatformEntity,
    /// The Ever Now account becoming a payee.
    pub account: ever_now_core::AccountId,
    /// Their address, for the rail's own correspondence.
    pub contact: String,
    /// The public page the rail may show as the payee's business.
    pub profile_url: String,
    /// The payee's country, two letters. Refused when outside the entity's payout regions
    /// (D72 §2.3: never promise a payout the rail cannot make).
    pub country: String,
    /// An existing position, when onboarding is being resumed rather than begun.
    pub position: Option<RailRef>,
    /// Where the rail sends the payee back.
    pub return_to: ReturnTo,
    /// The same key must never create a second position.
    pub idempotency_key: IdempotencyKey,
}

/// A link the payee follows to complete onboarding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnboardingLink {
    /// The receiving position — created now, or the one handed in.
    pub position: RailRef,
    /// Where to send the payee. Single-use, short-lived.
    pub url: String,
    /// When the link stops working.
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
}

/// Where a payee's receiving position stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PayeeStanding {
    /// The position.
    pub position: RailRef,
    /// Whether a transfer to this position would be accepted and paid out.
    pub can_receive: bool,
    /// Whether the payee finished what the rail asked of them.
    pub onboarding_complete: bool,
    /// Why the rail blocks payouts, when it does. Opaque text for the payee's page.
    pub blocked_reason: Option<String>,
    /// What the rail still wants from the payee. Opaque identifiers for the payee's page.
    pub outstanding: Vec<String>,
}

/// What a rail can say, WITHOUT changing anything at the provider, about whether it could onboard a
/// payee now ([`CheckoutRail::payee_readiness`]).
///
/// It exists for the operator who is about to onboard one for somebody else (`ever-now-admin staging
/// take-over`, spec 045 FR-020): what a dry run can honestly state before the run that writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayeeReadiness {
    /// Test or live credentials, when the rail has that notion and has credentials at all.
    pub mode: Option<RailMode>,
    /// Whether the rail can create a receiving position for a payee: `Some(true)` when what was
    /// read proves it, `Some(false)` when it proves it cannot, and `None` when the provider gives
    /// no way to tell without creating one.
    pub can_onboard: Option<bool>,
    /// What was read and what it means, in a sentence an operator can act on. Never a credential.
    pub detail: String,
}

/// A rail with a buyer-facing surface.
///
/// Object-safe like [`crate::PaymentRail`]: the composition root holds
/// `Arc<dyn CheckoutRail>`, which is what lets the fake stand in for the real rail in every
/// handler test and in the self-host demo.
#[async_trait]
pub trait CheckoutRail: Send + Sync + 'static {
    /// Prepare a payment for the buyer's browser to complete.
    ///
    /// # Errors
    /// [`RailError::Retryable`] when the rail is unreachable — the caller answers the buyer
    /// with a retry and writes nothing; [`RailError::Permanent`] when the request cannot succeed
    /// as posed.
    async fn prepare_intent(&self, request: PrepareIntent) -> Result<PreparedIntent, RailError>;

    /// Prepare a payment on the rail's hosted page.
    ///
    /// # Errors
    /// As [`CheckoutRail::prepare_intent`].
    async fn prepare_hosted(&self, request: PrepareHosted) -> Result<HostedSession, RailError>;

    /// Where a payment stands right now — the read-back every notification is checked against.
    ///
    /// # Errors
    /// [`RailError::Permanent`] for an unknown reference; [`RailError::Retryable`] per its
    /// contract.
    async fn inspect(
        &self,
        entity: &PlatformEntity,
        reference: &RailRef,
    ) -> Result<Inspected, RailError>;

    /// Cancel a prepared payment that nobody has completed.
    ///
    /// Idempotent: an already-cancelled payment is [`VoidOutcome::Voided`]. A held, captured or
    /// processing payment is [`VoidOutcome::Refused`] — the rail must never cancel money that is
    /// committed, because the caller may have booked something against it.
    ///
    /// # Errors
    /// [`RailError::Retryable`] per its contract.
    async fn void(
        &self,
        entity: &PlatformEntity,
        reference: &RailRef,
    ) -> Result<VoidOutcome, RailError>;

    /// Prove a delivery came from the rail, and say what it is about.
    ///
    /// **Synchronous and pure**: a signature check over raw bytes, with `now` supplied so the
    /// tolerance window is testable without a clock. It reads the body only to route; the handler
    /// inspects the object before acting on anything.
    ///
    /// # Errors
    /// [`NotificationError`] — nothing about an unverified body may be used, not even to log it.
    fn verify_notification(
        &self,
        entity: &PlatformEntity,
        audience: NotificationAudience,
        headers: &[(String, String)],
        body: &[u8],
        now: OffsetDateTime,
    ) -> Result<Notification, NotificationError>;

    /// Create (or resume) a payee's receiving position and mint a link to onboard it.
    ///
    /// # Errors
    /// [`RailError::Permanent`] for a country outside the entity's payout regions;
    /// [`RailError::Retryable`] per its contract.
    async fn onboard_payee(&self, request: OnboardPayee) -> Result<OnboardingLink, RailError>;

    /// Where a payee's receiving position stands, read from the rail.
    ///
    /// # Errors
    /// [`RailError::Permanent`] for an unknown position; [`RailError::Retryable`] per its
    /// contract.
    async fn payee_standing(
        &self,
        entity: &PlatformEntity,
        position: &RailRef,
    ) -> Result<PayeeStanding, RailError>;

    /// Whether this rail could onboard a payee now, from reads alone: nothing is created, changed
    /// or charged at the provider. Never an error — a read that fails is itself the answer, and
    /// [`PayeeReadiness::detail`] says so.
    ///
    /// The default is "this rail has no way to say", which is the truth for a rail that was never
    /// taught to answer.
    async fn payee_readiness(&self, entity: &PlatformEntity) -> PayeeReadiness {
        let _ = entity;
        PayeeReadiness {
            mode: None,
            can_onboard: None,
            detail: "this rail has no read-only way to say whether it can onboard a payee"
                .to_owned(),
        }
    }
}

/// Shared rails delegate, as [`crate::PaymentRail`] does.
#[async_trait]
impl<T: CheckoutRail + ?Sized> CheckoutRail for std::sync::Arc<T> {
    async fn prepare_intent(&self, request: PrepareIntent) -> Result<PreparedIntent, RailError> {
        (**self).prepare_intent(request).await
    }

    async fn prepare_hosted(&self, request: PrepareHosted) -> Result<HostedSession, RailError> {
        (**self).prepare_hosted(request).await
    }

    async fn inspect(
        &self,
        entity: &PlatformEntity,
        reference: &RailRef,
    ) -> Result<Inspected, RailError> {
        (**self).inspect(entity, reference).await
    }

    async fn void(
        &self,
        entity: &PlatformEntity,
        reference: &RailRef,
    ) -> Result<VoidOutcome, RailError> {
        (**self).void(entity, reference).await
    }

    fn verify_notification(
        &self,
        entity: &PlatformEntity,
        audience: NotificationAudience,
        headers: &[(String, String)],
        body: &[u8],
        now: OffsetDateTime,
    ) -> Result<Notification, NotificationError> {
        (**self).verify_notification(entity, audience, headers, body, now)
    }

    async fn onboard_payee(&self, request: OnboardPayee) -> Result<OnboardingLink, RailError> {
        (**self).onboard_payee(request).await
    }

    async fn payee_standing(
        &self,
        entity: &PlatformEntity,
        position: &RailRef,
    ) -> Result<PayeeStanding, RailError> {
        (**self).payee_standing(entity, position).await
    }

    async fn payee_readiness(&self, entity: &PlatformEntity) -> PayeeReadiness {
        (**self).payee_readiness(entity).await
    }
}

#[cfg(test)]
mod tests {
    use super::{InspectedStatus, Secret};

    /// The credential the browser needs must not be one `{:?}` away from a log line.
    #[test]
    fn a_secret_redacts_itself_in_debug_and_exposes_itself_on_purpose() {
        let secret = Secret::new("pi_123_secret_abc");
        assert_eq!(format!("{secret:?}"), "Secret(<redacted>)");
        assert!(!format!("{secret:?}").contains("secret_abc"));
        // The control: the value is still there for the one caller allowed to see it.
        assert_eq!(secret.expose(), "pi_123_secret_abc");
    }

    /// The six states serialise under a stable tag: they are stored on parked jobs and read by
    /// people, and a renamed variant would orphan every stored reason.
    #[test]
    fn inspected_states_have_stable_wire_names() {
        let failed = InspectedStatus::Failed {
            reason: "unmapped:weird".into(),
        };
        let json = serde_json::to_value(&failed).expect("serialises");
        assert_eq!(json["state"], "failed");
        assert_eq!(json["reason"], "unmapped:weird");
        assert_eq!(
            serde_json::to_value(InspectedStatus::AwaitingPayer).expect("serialises")["state"],
            "awaiting_payer"
        );
    }
}

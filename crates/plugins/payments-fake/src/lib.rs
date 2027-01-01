// SPDX-License-Identifier: Apache-2.0
//! `ever-now-plugin-payments-fake` — the in-memory payment rail.
//!
//! The seam is not a seam until a second implementation exists, and this is the second
//! implementation: every test and the self-host demo run the whole money lifecycle against it
//! with **no I/O, no clock and no randomness**. If a money flow cannot be exercised here, the
//! contract is missing something — that is the signal this plugin exists to produce.
//!
//! # Deterministic failure hooks
//!
//! Tests need the rail to say no on demand, so failure is steered by the amount — the one field
//! every request carries — using its trailing minor-unit digits:
//!
//! | amount `minor % 1000` | behaviour |
//! |---|---|
//! | `997` | any call fails [`RailError::Retryable`] — the "rail is down" drill |
//! | `999` | [`PaymentRail::authorize`] and outright [`PaymentRail::capture`] fail [`RailError::Declined`] |
//! | `998` | [`PaymentRail::refund`] succeeds with [`RefundStatus::Failed`] — the money did not come back |
//! | anything else | the call succeeds |
//!
//! # What it models beyond success
//!
//! - **Idempotency**: a replayed key returns the original outcome and moves no new money; the
//!   same key with *different* parameters is refused, which is how real rails behave.
//! - **Lifecycle discipline**: capturing beyond a hold, releasing a captured hold, refunding
//!   beyond a capture and transferring beyond the funding capture are all refused.
//! - **Webhook resolution**: a successful refund reports [`RefundStatus::Pending`] and the
//!   matching [`RailEventKind::RefundSettled`] fact lands in [`FakeRail::pending_events`] — the
//!   same two-phase shape the ledger's `RefundSettled`/`RefundFailed` commands expect.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use ever_now_core::{Money, PlatformEntity, Rail};
use ever_now_payments_api::{
    AuthorizeRequest, CaptureMode, CaptureRequest, CheckoutRail, HostedSession, Inspected,
    InspectedStatus, Notification, NotificationAudience, NotificationError, NotificationKind,
    OnboardPayee, OnboardingLink, PayeeReadiness, PayeeStanding, PaymentRail, PaymentRisk,
    PayoutRequest, PrepareHosted, PrepareIntent, PreparedIntent, RailCapture, RailError, RailEvent,
    RailEventKind, RailHold, RailMode, RailPayout, RailRef, RailRefund, RailTransfer,
    RefundRequest, RefundStatus, ReleaseRequest, SERVICE_NAME, Secret, TransferRequest,
    VoidOutcome,
};
use ever_now_plugin_api::{
    Capability, Plugin, PluginContext, PluginError, PluginId, PluginManifest, PluginResult,
    Registrar, Registration, ServiceId,
};
use time::{Duration, OffsetDateTime};
use tracing::info;

/// This plugin's compile-time identity.
pub static MANIFEST: PluginManifest = PluginManifest {
    id: PluginId::new("payments-fake"),
    name: "Fake payments",
    version: "0.1.0",
    description: "In-memory payment rail for tests and the self-host demo.",
    capabilities: &[Capability::MoneyExecute],
};

/// The service this plugin provides — the same name the Stripe plugin provides, which is the
/// entire point: consumers require `payments` and never name a provider.
static PROVIDES: [ServiceId; 1] = [ServiceId::new(SERVICE_NAME)];

const RETRYABLE_SUFFIX: i64 = 997;
const REFUND_FAILS_SUFFIX: i64 = 998;
const DECLINE_SUFFIX: i64 = 999;

fn suffix(amount: Money) -> i64 {
    amount.minor().rem_euclid(1000)
}

/// The "rail is down" drill: `..997` fails every call retryably, before any other rule.
fn reject_if_down(amount: Money) -> Result<(), RailError> {
    if suffix(amount) == RETRYABLE_SUFFIX {
        return Err(RailError::Retryable {
            message: format!("fake rail unavailable (amount ends {RETRYABLE_SUFFIX})"),
        });
    }
    Ok(())
}

/// One remembered outcome, so a replayed idempotency key returns exactly what the first call did.
#[derive(Debug, Clone)]
enum Reply {
    Hold(RailHold),
    Capture(RailCapture),
    Refund(RailRefund),
    Transfer(RailTransfer),
    Payout(RailPayout),
}

/// What one idempotency key produced, plus the fingerprint of the request that produced it —
/// a reused key with *different* parameters is a caller bug the rail must refuse, never answer
/// with someone else's money movement.
#[derive(Debug, Clone)]
struct Remembered {
    fingerprint: String,
    reply: Reply,
}

#[derive(Debug)]
struct HoldState {
    amount: Money,
    released: bool,
    captured: bool,
}

#[derive(Debug)]
struct CaptureState {
    amount: Money,
    refunded_minor: i64,
    transferred_minor: i64,
}

/// A payment a buyer's own interaction prepared — the fake's `PaymentIntent`.
///
/// Its status moves only through [`FakeRail::settle_intent`] (the test's stand-in for the buyer
/// completing the payment in a browser) and [`CheckoutRail::void`]; nothing else does, which is
/// what lets a test prove that the webhook path READS the rail rather than believing a body.
#[derive(Debug, Clone)]
struct IntentState {
    entity: PlatformEntity,
    amount: Money,
    capture: CaptureMode,
    status: InspectedStatus,
    payer: Option<String>,
    payer_contact: String,
    metadata: BTreeMap<String, String>,
    capture_reference: Option<String>,
    /// The identity of the card behind this payment's instrument, where a test set one.
    card_identity: Option<String>,
}

/// How a test completes a prepared payment — what the buyer's browser would have done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FakeSettlement {
    /// A deferred payment is now held.
    Held,
    /// The payment is captured (the rail took the money).
    Captured,
    /// The rail is still deciding.
    Processing,
    /// The attempt failed; the buyer may retry on the same payment.
    Failed(String),
}

#[derive(Debug)]
struct State {
    instance: String,
    seq: u64,
    holds: HashMap<String, HoldState>,
    captures: HashMap<String, CaptureState>,
    replies: HashMap<String, Remembered>,
    events: Vec<RailEvent>,
    intents: HashMap<String, IntentState>,
    /// Hosted page → the payment it produced.
    sessions: HashMap<String, String>,
    payees: HashMap<String, PayeeStanding>,
    /// Every transfer this rail made: the payee account and the position it was sent to.
    transfers_to: Vec<(String, Option<String>)>,
    /// How every onboarding ends, while a test has asked for it to end badly.
    onboarding_fault: Option<OnboardingFault>,
    /// Whether a question about a payee's standing gets no answer at all.
    is_standing_unanswered: bool,
}

/// The ways a provider's onboarding ends without a link.
#[derive(Debug, Clone)]
enum OnboardingFault {
    /// Refused before anything exists: nothing is created.
    Refused(String),
    /// The receiving position is created, and the step after it is refused.
    RefusedAfterCreate(String),
    /// The receiving position is created, and the answer never arrives in a readable form.
    UnansweredAfterCreate(String),
}

impl State {
    fn new(instance: String) -> Self {
        Self {
            instance,
            seq: 0,
            holds: HashMap::new(),
            captures: HashMap::new(),
            replies: HashMap::new(),
            events: Vec::new(),
            intents: HashMap::new(),
            sessions: HashMap::new(),
            payees: HashMap::new(),
            transfers_to: Vec::new(),
            onboarding_fault: None,
            is_standing_unanswered: false,
        }
    }

    fn next_id(&mut self, prefix: &str) -> String {
        self.seq += 1;
        format!("fake_{prefix}_{}_{}", self.instance, self.seq)
    }

    /// A deterministic "when": the Unix epoch plus the sequence number, in seconds. No wall
    /// clock ever enters this crate, so two runs of one test produce byte-identical events.
    fn next_instant(&self) -> OffsetDateTime {
        OffsetDateTime::UNIX_EPOCH + Duration::seconds(i64::try_from(self.seq).unwrap_or(i64::MAX))
    }
}

/// The in-memory rail. Cheap to construct, deterministic, and safe to share — the composition
/// root holds one `Arc<FakeRail>` as `Arc<dyn PaymentRail>`.
#[derive(Debug)]
pub struct FakeRail {
    rail: Rail,
    state: Mutex<State>,
}

impl Default for FakeRail {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeRail {
    /// Builds an empty rail named `fake`.
    #[must_use]
    pub fn new() -> Self {
        Self::named(
            Rail::new("fake").unwrap_or_else(|_| unreachable!("`fake` is a valid rail key")),
        )
    }

    /// Builds an empty rail under a caller-chosen name.
    ///
    /// # Why the name is not always `fake`
    ///
    /// Handles minted by this rail (`fake_cap_1`, `fake_ref_1`, …) restart from 1 in every
    /// instance, so two `FakeRail`s that share one database also share a handle namespace — and a
    /// rail answer is attributed back to its movement by `(rail, handle)`. Two instances both
    /// named `fake` therefore make that attribution ambiguous, which
    /// `ever_now_db::rail_calls::by_rail_ref` refuses outright.
    ///
    /// Naming them apart is what lets independent tests share a database honestly. It is also the
    /// only way to model a **rail switch** — the scenario `IdempotencyKey::scoped` exists for —
    /// without a second provider implementation.
    #[must_use]
    pub fn named(rail: Rail) -> Self {
        Self::named_with_instance(rail, ulid::Ulid::new().to_string().to_ascii_lowercase())
    }

    /// Builds a fake rail with an explicit provider-instance namespace.
    ///
    /// Production-like construction uses [`Self::named`] and a fresh ULID so a worker restart
    /// cannot reuse handles already stored in Postgres. The explicit form keeps deterministic
    /// reference vectors possible without weakening that default.
    #[doc(hidden)]
    #[must_use]
    pub fn named_with_instance(rail: Rail, instance: impl Into<String>) -> Self {
        Self {
            rail,
            state: Mutex::new(State::new(instance.into())),
        }
    }

    /// The unacknowledged webhook-shaped facts accumulated so far, oldest first.
    ///
    /// A successful refund lands its `RefundSettled` here; a failed one its `RefundFailed`. This
    /// is the fake's stand-in for a webhook endpoint, and it is what lets a test drive the
    /// two-phase refund commands end to end without a network.
    #[must_use]
    pub fn pending_events(&self) -> Vec<RailEvent> {
        self.lock().events.clone()
    }

    /// Acknowledges facts after their consumer-side transaction commits.
    pub fn acknowledge_events(&self, events: &[RailEvent]) {
        self.lock().events.retain(|event| !events.contains(event));
    }

    /// How many holds this rail has ever placed — the control for "adopt, never a second hold".
    #[must_use]
    pub fn hold_count(&self) -> usize {
        self.lock().holds.len()
    }

    /// How many captures this rail has ever made.
    #[must_use]
    pub fn capture_count(&self) -> usize {
        self.lock().captures.len()
    }

    /// How many payments this rail has ever been asked to prepare — the control for "refused
    /// before the rail was called".
    #[must_use]
    pub fn prepared_count(&self) -> usize {
        self.lock().intents.len()
    }

    /// Where every transfer this rail made was sent: `(payee account, receiving position)`.
    ///
    /// A test hook, like the settlement hooks: the destination is decided above the rail (the
    /// seller's route or own payee, spec 034 FR-029), and this is how a test sees what arrived.
    #[must_use]
    pub fn transfer_destinations(&self) -> Vec<(String, Option<String>)> {
        self.lock().transfers_to.clone()
    }

    /// Completes a prepared payment the way the buyer's browser would have.
    ///
    /// `Held` places the hold (a deferred payment) and `Captured` takes the money — both become
    /// real rail objects that a later adopt, capture, release or refund runs against. Returns the
    /// status the payment now carries, or `None` for a payment this rail never prepared.
    pub fn settle_intent(
        &self,
        reference: &str,
        outcome: FakeSettlement,
    ) -> Option<InspectedStatus> {
        let state = &mut *self.lock();
        let intent = state.intents.get(reference)?.clone();
        let status = match outcome {
            FakeSettlement::Held => {
                state.holds.insert(
                    reference.to_owned(),
                    HoldState {
                        amount: intent.amount,
                        released: false,
                        captured: false,
                    },
                );
                InspectedStatus::Held
            }
            FakeSettlement::Captured => {
                let id = state.next_id("cap");
                state.captures.insert(
                    id.clone(),
                    CaptureState {
                        amount: intent.amount,
                        refunded_minor: 0,
                        transferred_minor: 0,
                    },
                );
                if let Some(intent) = state.intents.get_mut(reference) {
                    intent.capture_reference = Some(id);
                }
                InspectedStatus::Captured
            }
            FakeSettlement::Processing => InspectedStatus::Processing,
            FakeSettlement::Failed(reason) => InspectedStatus::Failed { reason },
        };
        let intent = state.intents.get_mut(reference)?;
        intent.status = status.clone();
        Some(status)
    }

    /// Declares which CARD a prepared payment was made with — the fake rail's stand-in for
    /// Stripe's card fingerprint.
    ///
    /// Two payments given the SAME identity are two payments on one card, which is the situation
    /// a linkage rule exists to see and the only way a test can build it: the instrument
    /// reference cannot be shared, because a real rail issues a different one per payer for the
    /// very same plastic. Returns whether the payment was one this rail prepared.
    ///
    /// Deliberately opt-in. If the fake invented an identity for every payment, every pair of
    /// payments would be distinct by construction and a linkage test would pass by never finding
    /// a link — the shape of a green test that proves nothing.
    pub fn set_card_identity(&self, reference: &str, identity: &str) -> bool {
        match self.lock().intents.get_mut(reference) {
            Some(intent) => {
                intent.card_identity = Some(identity.to_owned());
                true
            }
            None => false,
        }
    }

    /// The payment behind a hosted page, once prepared.
    #[must_use]
    pub fn hosted_payment(&self, session: &str) -> Option<String> {
        self.lock().sessions.get(session).cloned()
    }

    /// Makes every onboarding from now on fail the way a provider refuses one outright — a
    /// platform that has not signed up for the provider's payee product, say — with `message` as
    /// the provider's own words. `None` lifts it. Nothing is created while it stands.
    pub fn refuse_onboarding(&self, message: Option<&str>) {
        self.lock().onboarding_fault =
            message.map(|message| OnboardingFault::Refused(message.to_owned()));
    }

    /// Makes every onboarding create its receiving position and THEN be refused, with `message`
    /// as the provider's own words — what a provider does when the account is made in one call
    /// and its onboarding link in the next, and the second is refused. `None` lifts it.
    ///
    /// The refusal names the position it left behind, as a real rail's must: the caller records a
    /// position only when it is handed one, so nothing else says that this one exists.
    pub fn refuse_onboarding_after_create(&self, message: Option<&str>) {
        self.lock().onboarding_fault =
            message.map(|message| OnboardingFault::RefusedAfterCreate(message.to_owned()));
    }

    /// Makes every onboarding create its receiving position and then fail as "no usable answer"
    /// (retryable), with `message` — a provider whose answer could not be read. `None` lifts it.
    pub fn lose_onboarding_answer(&self, message: Option<&str>) {
        self.lock().onboarding_fault =
            message.map(|message| OnboardingFault::UnansweredAfterCreate(message.to_owned()));
    }

    /// Makes every question about a payee's standing wait for ever, the way a provider that accepts
    /// the connection and then says nothing does. `false` lifts it.
    pub fn leave_standing_unanswered(&self, is_unanswered: bool) {
        self.lock().is_standing_unanswered = is_unanswered;
    }

    /// How many receiving positions this rail has ever created.
    #[must_use]
    pub fn payee_count(&self) -> usize {
        self.lock().payees.len()
    }

    /// Marks a payee's onboarding complete — what the rail's own flow would do.
    pub fn complete_onboarding(&self, position: &str) -> bool {
        let state = &mut *self.lock();
        match state.payees.get_mut(position) {
            Some(standing) => {
                standing.can_receive = true;
                standing.onboarding_complete = true;
                standing.blocked_reason = None;
                standing.outstanding.clear();
                true
            }
            None => false,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn inspected(&self, reference: &str, intent: &IntentState) -> Inspected {
        Inspected {
            reference: RailRef::new(self.rail.clone(), reference),
            status: intent.status.clone(),
            amount: intent.amount,
            instrument: Some(RailRef::new(self.rail.clone(), format!("{reference}:pm"))),
            // A test that wants two accounts on ONE card says so, with `set_card_identity`.
            // The default is `None` — unknown — because a fake that invented an identity per
            // instrument would make every linkage test pass by never finding a link.
            instrument_identity: intent.card_identity.clone(),
            // Fixed (spec 040 FR-018): one answer a test can name.
            risk: Some(PaymentRisk {
                level: Some("normal".to_owned()),
                card_country: Some("US".to_owned()),
            }),
            payer: intent
                .payer
                .as_ref()
                .map(|payer| RailRef::new(self.rail.clone(), payer)),
            payer_contact: Some(intent.payer_contact.clone()),
            capture_reference: intent
                .capture_reference
                .as_ref()
                .map(|capture| RailRef::new(self.rail.clone(), capture)),
            metadata: intent.metadata.clone(),
            expires_at: None,
        }
    }

    /// Adopts a hold the buyer's own checkout placed: retrieve, verify, answer with it.
    ///
    /// Four things are verified, because each is a way a checkout's payment can stop being the
    /// thing the ledger thinks it is between the webhook and the worker: it exists, it belongs
    /// to the entity the movement books under (D66 — a payment under one merchant of record must
    /// never be captured under another), it was prepared for deferred capture (an
    /// immediate-capture payment is not a hold and cannot be captured at close), and it is still
    /// held for the amount booked. Each refusal is `Permanent`, so the dispatcher reverses the
    /// optimistic `money.hold` rather than retrying forever.
    fn adopt_hold(
        &self,
        existing: &RailRef,
        request: &AuthorizeRequest,
    ) -> Result<RailHold, RailError> {
        let rail = self.rail.clone();
        let state = &mut *self.lock();
        let intent =
            state
                .intents
                .get(&existing.id)
                .cloned()
                .ok_or_else(|| RailError::Permanent {
                    message: format!("unknown payment `{}` to adopt", existing.id),
                })?;
        if intent.entity != request.entity {
            return Err(RailError::Permanent {
                message: format!(
                    "payment `{}` belongs to entity `{}` but the movement books under `{}`",
                    existing.id,
                    intent.entity.as_str(),
                    request.entity.as_str()
                ),
            });
        }
        if intent.capture != CaptureMode::Deferred {
            return Err(RailError::Permanent {
                message: format!(
                    "payment `{}` was prepared for immediate capture and is not a hold",
                    existing.id
                ),
            });
        }
        if intent.status != InspectedStatus::Held {
            return Err(RailError::Permanent {
                message: format!(
                    "hold no longer capturable: payment `{}` is {:?}",
                    existing.id, intent.status
                ),
            });
        }
        if intent.amount != request.amount {
            return Err(RailError::Permanent {
                message: format!(
                    "payment `{}` holds {} but the movement books {}",
                    existing.id, intent.amount, request.amount
                ),
            });
        }
        let held = self.inspected(&existing.id, &intent);
        Ok(RailHold {
            reference: RailRef::new(rail, existing.id.clone()),
            amount: intent.amount,
            expires_at: None,
            instrument: held.instrument,
            payer_contact: held.payer_contact,
        })
    }

    /// Captures or adopts the payment a checkout prepared: never a fresh charge.
    ///
    /// A held payment is captured; a payment the rail already took is ADOPTED — its existing
    /// capture is returned, so a retried job and a webhook that arrives after our own capture
    /// both answer with one capture rather than taking the money twice.
    fn capture_prepared(
        &self,
        existing: &RailRef,
        request: &CaptureRequest,
    ) -> Result<RailCapture, RailError> {
        let rail = self.rail.clone();
        let state = &mut *self.lock();
        let intent =
            state
                .intents
                .get(&existing.id)
                .cloned()
                .ok_or_else(|| RailError::Permanent {
                    message: format!("unknown payment `{}` to capture", existing.id),
                })?;
        if intent.amount != request.amount {
            return Err(RailError::Permanent {
                message: format!(
                    "payment `{}` is for {} but the movement books {}",
                    existing.id, intent.amount, request.amount
                ),
            });
        }
        let inspected = self.inspected(&existing.id, &intent);
        match intent.status {
            InspectedStatus::Captured => {
                let capture = intent
                    .capture_reference
                    .ok_or_else(|| RailError::Permanent {
                        message: format!(
                            "payment `{}` is captured but names no capture — inspect",
                            existing.id
                        ),
                    })?;
                Ok(RailCapture {
                    reference: RailRef::new(rail, capture),
                    amount: intent.amount,
                    instrument: inspected.instrument,
                    payer_contact: inspected.payer_contact,
                })
            }
            InspectedStatus::Held => {
                let hold =
                    state
                        .holds
                        .get_mut(&existing.id)
                        .ok_or_else(|| RailError::Permanent {
                            message: format!("payment `{}` is held but has no hold", existing.id),
                        })?;
                if hold.captured {
                    return Err(RailError::Permanent {
                        message: format!("hold `{}` was already captured", existing.id),
                    });
                }
                hold.captured = true;
                let id = state.next_id("cap");
                state.captures.insert(
                    id.clone(),
                    CaptureState {
                        amount: request.amount,
                        refunded_minor: 0,
                        transferred_minor: 0,
                    },
                );
                if let Some(intent) = state.intents.get_mut(&existing.id) {
                    intent.status = InspectedStatus::Captured;
                    intent.capture_reference = Some(id.clone());
                }
                Ok(RailCapture {
                    reference: RailRef::new(rail, id),
                    amount: request.amount,
                    instrument: inspected.instrument,
                    payer_contact: inspected.payer_contact,
                })
            }
            other => Err(RailError::Permanent {
                message: format!(
                    "payment `{}` is {other:?}; neither held nor captured, so nothing to \
                     capture or adopt",
                    existing.id
                ),
            }),
        }
    }
    /// Replays a remembered outcome for `key`, or remembers a new one produced by `produce`.
    ///
    /// This is the idempotency guarantee: the closure runs — and therefore state changes — only
    /// when the key has never been seen. A seen key with a different fingerprint is refused.
    fn idempotent<T>(
        state: &mut State,
        key: &str,
        fingerprint: &str,
        wrap: impl Fn(T) -> Reply,
        unwrap: impl Fn(&Reply) -> Option<T>,
        produce: impl FnOnce(&mut State) -> Result<T, RailError>,
    ) -> Result<T, RailError>
    where
        T: Clone,
    {
        if let Some(seen) = state.replies.get(key) {
            if seen.fingerprint != fingerprint {
                return Err(RailError::Permanent {
                    message: format!(
                        "idempotency {} reused with different parameters",
                        ever_now_core::key_label(key)
                    ),
                });
            }
            return unwrap(&seen.reply).ok_or_else(|| RailError::Permanent {
                message: format!(
                    "idempotency {} reused across operations",
                    ever_now_core::key_label(key)
                ),
            });
        }
        let value = produce(state)?;
        state.replies.insert(
            key.to_owned(),
            Remembered {
                fingerprint: fingerprint.to_owned(),
                reply: wrap(value.clone()),
            },
        );
        Ok(value)
    }
}

#[async_trait]
impl PaymentRail for FakeRail {
    fn rail(&self) -> &Rail {
        &self.rail
    }

    async fn authorize(&self, request: AuthorizeRequest) -> Result<RailHold, RailError> {
        reject_if_down(request.amount)?;
        // ADOPT: the buyer's own checkout already placed this hold. Retrieve, verify, answer
        // with it — never mint a second one.
        if let Some(existing) = &request.existing_hold {
            return self.adopt_hold(existing, &request);
        }
        if suffix(request.amount) == DECLINE_SUFFIX {
            return Err(RailError::Declined {
                reason: format!("card_declined (amount ends {DECLINE_SUFFIX})"),
            });
        }
        let fingerprint = format!("authorize:{}:{}", request.payer.account, request.amount);
        let rail = self.rail.clone();
        let state = &mut *self.lock();
        Self::idempotent(
            state,
            request.idempotency_key.as_str(),
            &fingerprint,
            Reply::Hold,
            |reply| match reply {
                Reply::Hold(hold) => Some(hold.clone()),
                _ => None,
            },
            move |state| {
                let id = state.next_id("hold");
                state.holds.insert(
                    id.clone(),
                    HoldState {
                        amount: request.amount,
                        released: false,
                        captured: false,
                    },
                );
                Ok(RailHold {
                    reference: RailRef::new(rail, id),
                    amount: request.amount,
                    expires_at: request.hold_until,
                    instrument: None,
                    payer_contact: None,
                })
            },
        )
    }

    async fn capture(&self, request: CaptureRequest) -> Result<RailCapture, RailError> {
        reject_if_down(request.amount)?;
        // A checkout's payment: capture it if it is still held, adopt it if the rail already
        // took the money. Never a fresh charge against the instrument.
        if let Some(existing) = &request.existing {
            return self.capture_prepared(existing, &request);
        }
        // An outright charge is a fresh ask against the instrument, so the decline hook applies;
        // capturing an existing hold charges money the instrument already committed.
        if request.hold.is_none() && suffix(request.amount) == DECLINE_SUFFIX {
            return Err(RailError::Declined {
                reason: format!("card_declined (amount ends {DECLINE_SUFFIX})"),
            });
        }
        let fingerprint = format!(
            "capture:{}:{}:{}",
            request.payer.account,
            request.amount,
            request.hold.as_ref().map_or("outright", |h| h.id.as_str())
        );
        let rail = self.rail.clone();
        let state = &mut *self.lock();
        Self::idempotent(
            state,
            request.idempotency_key.as_str(),
            &fingerprint,
            Reply::Capture,
            |reply| match reply {
                Reply::Capture(capture) => Some(capture.clone()),
                _ => None,
            },
            move |state| {
                if let Some(hold_ref) = &request.hold {
                    let hold =
                        state
                            .holds
                            .get_mut(&hold_ref.id)
                            .ok_or_else(|| RailError::Permanent {
                                message: format!("unknown hold `{}`", hold_ref.id),
                            })?;
                    if hold.released {
                        return Err(RailError::Permanent {
                            message: format!("hold `{}` was already released", hold_ref.id),
                        });
                    }
                    if hold.captured {
                        return Err(RailError::Permanent {
                            message: format!("hold `{}` was already captured", hold_ref.id),
                        });
                    }
                    if request.amount.currency() != hold.amount.currency() {
                        return Err(RailError::Permanent {
                            message: format!(
                                "capture currency {} does not match hold currency {}",
                                request.amount.currency(),
                                hold.amount.currency()
                            ),
                        });
                    }
                    if request.amount.minor() > hold.amount.minor() {
                        return Err(RailError::Permanent {
                            message: format!(
                                "capture of {} exceeds hold of {}",
                                request.amount, hold.amount
                            ),
                        });
                    }
                    hold.captured = true;
                }
                let id = state.next_id("cap");
                state.captures.insert(
                    id.clone(),
                    CaptureState {
                        amount: request.amount,
                        refunded_minor: 0,
                        transferred_minor: 0,
                    },
                );
                Ok(RailCapture {
                    reference: RailRef::new(rail, id),
                    amount: request.amount,
                    instrument: None,
                    payer_contact: None,
                })
            },
        )
    }

    async fn release(&self, request: ReleaseRequest) -> Result<(), RailError> {
        reject_if_down(request.amount)?;
        let state = &mut *self.lock();
        {
            let hold =
                state
                    .holds
                    .get_mut(&request.hold.id)
                    .ok_or_else(|| RailError::Permanent {
                        message: format!("unknown hold `{}`", request.hold.id),
                    })?;
            if hold.captured {
                return Err(RailError::Permanent {
                    message: format!("hold `{}` was already captured", request.hold.id),
                });
            }
            // Releasing twice is success: the hold is gone either way, and the caller retrying a
            // release must not be told the money is stuck.
            hold.released = true;
        }
        // A hold that IS a prepared payment — the checkout's own PaymentIntent, settled `Held` —
        // must READ BACK as cancelled, because that is what the real rail does: `release` is
        // `CancelPaymentIntent`, and the caller's next `inspect` sees `canceled`.
        //
        // Without this the fake released the hold in its own bookkeeping and went on answering
        // `Held` for ever. The consequence is not a cosmetic divergence: `checkout.void`'s only
        // proof that an outbid buyer's card was freed is the read-back, so the fake made a
        // correct release indistinguishable from no release at all — in the one suite that runs
        // everywhere, on the one path where the money is somebody else's.
        //
        // A hold from `authorize` is not an intent and nothing here touches it.
        if let Some(intent) = state.intents.get_mut(&request.hold.id) {
            intent.status = InspectedStatus::Cancelled;
        }
        Ok(())
    }
    async fn refund(&self, request: RefundRequest) -> Result<RailRefund, RailError> {
        reject_if_down(request.amount)?;
        let fingerprint = format!("refund:{}:{}", request.capture.id, request.amount);
        let rail = self.rail.clone();
        let state = &mut *self.lock();
        Self::idempotent(
            state,
            request.idempotency_key.as_str(),
            &fingerprint,
            Reply::Refund,
            |reply| match reply {
                Reply::Refund(refund) => Some(refund.clone()),
                _ => None,
            },
            move |state| {
                let capture = state.captures.get_mut(&request.capture.id).ok_or_else(|| {
                    RailError::Permanent {
                        message: format!("unknown capture `{}`", request.capture.id),
                    }
                })?;
                if request.amount.currency() != capture.amount.currency() {
                    return Err(RailError::Permanent {
                        message: format!(
                            "refund currency {} does not match capture currency {}",
                            request.amount.currency(),
                            capture.amount.currency()
                        ),
                    });
                }
                let refunded_after = capture
                    .refunded_minor
                    .saturating_add(request.amount.minor());
                if refunded_after > capture.amount.minor() {
                    return Err(RailError::Permanent {
                        message: format!(
                            "refunds would total {refunded_after} minor units against a capture of {}",
                            capture.amount
                        ),
                    });
                }
                let failed = suffix(request.amount) == REFUND_FAILS_SUFFIX;
                if !failed {
                    capture.refunded_minor = refunded_after;
                }
                let id = state.next_id("ref");
                let reference = RailRef::new(rail, id);
                let occurred_at = state.next_instant();
                // The refund resolves "later": the terminal fact arrives as an event, exactly as
                // a webhook would deliver it — this is what makes the two-phase ledger commands
                // (`RefundSettled` / `RefundFailed`) drivable from a test.
                let (status, kind) = if failed {
                    let reason =
                        format!("expired_or_canceled_card (amount ends {REFUND_FAILS_SUFFIX})");
                    (
                        RefundStatus::Failed {
                            reason: reason.clone(),
                        },
                        RailEventKind::RefundFailed { reason },
                    )
                } else {
                    (RefundStatus::Pending, RailEventKind::RefundSettled)
                };
                state.events.push(RailEvent {
                    reference: reference.clone(),
                    kind,
                    occurred_at,
                    raw: serde_json::json!({ "fake": true }),
                });
                Ok(RailRefund {
                    reference,
                    amount: request.amount,
                    status,
                })
            },
        )
    }

    async fn transfer(&self, request: TransferRequest) -> Result<RailTransfer, RailError> {
        reject_if_down(request.amount)?;
        let fingerprint = format!(
            "transfer:{}:{}:{}",
            request.payee.account, request.amount, request.source_capture.id
        );
        let rail = self.rail.clone();
        let state = &mut *self.lock();
        Self::idempotent(
            state,
            request.idempotency_key.as_str(),
            &fingerprint,
            Reply::Transfer,
            |reply| match reply {
                Reply::Transfer(transfer) => Some(transfer.clone()),
                _ => None,
            },
            move |state| {
                let capture = state
                    .captures
                    .get_mut(&request.source_capture.id)
                    .ok_or_else(|| RailError::Permanent {
                        message: format!("unknown source capture `{}`", request.source_capture.id),
                    })?;
                let transferred_after = capture
                    .transferred_minor
                    .saturating_add(request.amount.minor());
                if transferred_after > capture.amount.minor() {
                    return Err(RailError::Permanent {
                        message: format!(
                            "transfers would total {transferred_after} minor units against a capture of {}",
                            capture.amount
                        ),
                    });
                }
                capture.transferred_minor = transferred_after;
                state.transfers_to.push((
                    request.payee.account.to_string(),
                    request
                        .payee
                        .position
                        .as_ref()
                        .map(|position| position.id.clone()),
                ));
                let id = state.next_id("tr");
                Ok(RailTransfer {
                    reference: RailRef::new(rail, id),
                    amount: request.amount,
                })
            },
        )
    }

    async fn payout(&self, request: PayoutRequest) -> Result<RailPayout, RailError> {
        reject_if_down(request.amount)?;
        let fingerprint = format!("payout:{}:{}", request.payee.account, request.amount);
        let rail = self.rail.clone();
        let state = &mut *self.lock();
        Self::idempotent(
            state,
            request.idempotency_key.as_str(),
            &fingerprint,
            Reply::Payout,
            |reply| match reply {
                Reply::Payout(payout) => Some(payout.clone()),
                _ => None,
            },
            move |state| {
                let id = state.next_id("po");
                Ok(RailPayout {
                    reference: RailRef::new(rail, id),
                    amount: request.amount,
                })
            },
        )
    }
}

/// The header a fake notification must carry to verify. Documented, not secret: the fake proves
/// that the HANDLERS refuse an unverified body, not that the fake's signature is hard to forge.
pub const FAKE_SIGNATURE_HEADER: &str = "fake-signature";
/// The one value [`FAKE_SIGNATURE_HEADER`] verifies with.
pub const FAKE_SIGNATURE_VALID: &str = "valid";

/// The buyer-facing half of the seam, in memory.
///
/// A prepared payment starts `AwaitingPayer`; a test moves it with [`FakeRail::settle_intent`]
/// (the browser's part), then delivers a notification whose body names it. The handler is
/// expected to `inspect` and act on what the rail says — which is exactly what a test can now
/// contradict on purpose, by delivering a "hold placed" notification for a payment that was never
/// settled.
#[async_trait]
impl CheckoutRail for FakeRail {
    async fn prepare_intent(&self, request: PrepareIntent) -> Result<PreparedIntent, RailError> {
        reject_if_down(request.amount)?;
        let rail = self.rail.clone();
        let state = &mut *self.lock();
        // Idempotent on the caller's key: a retried preparation must answer with the SAME
        // payment and credential, never a second payment for one checkout.
        if let Some(existing) = state
            .intents
            .iter()
            .find(|(_, intent)| {
                intent.metadata.get("idempotency")
                    == Some(&request.idempotency_key.as_str().to_owned())
            })
            .map(|(id, intent)| (id.clone(), intent.clone()))
        {
            return Ok(PreparedIntent {
                reference: RailRef::new(rail.clone(), existing.0.clone()),
                browser_credential: Secret::new(format!("{}_secret", existing.0)),
                browser_key: "pk_fake".to_owned(),
                mode: RailMode::Test,
                payer: existing.1.payer.map(|payer| RailRef::new(rail, payer)),
            });
        }
        let payer = match request.payer {
            Some(payer) => payer.id,
            None => state.next_id("cus"),
        };
        let id = state.next_id("pi");
        let mut metadata = request.metadata;
        metadata.insert(
            "idempotency".to_owned(),
            request.idempotency_key.as_str().to_owned(),
        );
        state.intents.insert(
            id.clone(),
            IntentState {
                entity: request.entity,
                amount: request.amount,
                capture: request.capture,
                status: InspectedStatus::AwaitingPayer,
                payer: Some(payer.clone()),
                payer_contact: request.payer_contact,
                metadata,
                capture_reference: None,
                card_identity: None,
            },
        );
        Ok(PreparedIntent {
            reference: RailRef::new(rail.clone(), id.clone()),
            browser_credential: Secret::new(format!("{id}_secret")),
            browser_key: "pk_fake".to_owned(),
            mode: RailMode::Test,
            payer: Some(RailRef::new(rail, payer)),
        })
    }

    async fn prepare_hosted(&self, request: PrepareHosted) -> Result<HostedSession, RailError> {
        reject_if_down(request.amount)?;
        let rail = self.rail.clone();
        let state = &mut *self.lock();
        let payer = match request.payer {
            Some(payer) => payer.id,
            None => state.next_id("cus"),
        };
        let intent = state.next_id("pi");
        state.intents.insert(
            intent.clone(),
            IntentState {
                entity: request.entity,
                amount: request.amount,
                capture: request.capture,
                status: InspectedStatus::AwaitingPayer,
                payer: Some(payer),
                payer_contact: request.payer_contact,
                metadata: request.metadata,
                capture_reference: None,
                card_identity: None,
            },
        );
        let session = state.next_id("cs");
        state.sessions.insert(session.clone(), intent);
        Ok(HostedSession {
            reference: RailRef::new(rail, session.clone()),
            url: format!("https://checkout.fake.invalid/{session}"),
            expires_at: request.expires_at,
        })
    }

    async fn inspect(
        &self,
        _entity: &PlatformEntity,
        reference: &RailRef,
    ) -> Result<Inspected, RailError> {
        let state = &*self.lock();
        let intent = state
            .intents
            .get(&reference.id)
            .ok_or_else(|| RailError::Permanent {
                message: format!("unknown payment `{}`", reference.id),
            })?;
        Ok(self.inspected(&reference.id, intent))
    }

    async fn void(
        &self,
        _entity: &PlatformEntity,
        reference: &RailRef,
    ) -> Result<VoidOutcome, RailError> {
        let state = &mut *self.lock();
        let intent = state
            .intents
            .get_mut(&reference.id)
            .ok_or_else(|| RailError::Permanent {
                message: format!("unknown payment `{}`", reference.id),
            })?;
        Ok(match &intent.status {
            InspectedStatus::AwaitingPayer | InspectedStatus::Failed { .. } => {
                intent.status = InspectedStatus::Cancelled;
                VoidOutcome::Voided
            }
            InspectedStatus::Cancelled => VoidOutcome::Voided,
            // Money that is committed, taken or being decided is never cancelled from here: the
            // caller may have booked against it (the contract's rule for `void`).
            other => VoidOutcome::Refused {
                status: other.clone(),
            },
        })
    }

    fn verify_notification(
        &self,
        _entity: &PlatformEntity,
        _audience: NotificationAudience,
        headers: &[(String, String)],
        body: &[u8],
        now: time::OffsetDateTime,
    ) -> Result<Notification, NotificationError> {
        let signed = headers.iter().any(|(name, value)| {
            name.eq_ignore_ascii_case(FAKE_SIGNATURE_HEADER) && value == FAKE_SIGNATURE_VALID
        });
        if !signed {
            return Err(NotificationError::Unverified(
                "the fake accepts only `fake-signature: valid`".to_owned(),
            ));
        }
        let value: serde_json::Value = serde_json::from_slice(body)
            .map_err(|error| NotificationError::Malformed(error.to_string()))?;
        let text = |key: &str| value.get(key).and_then(serde_json::Value::as_str);
        let event_id = text("id")
            .ok_or_else(|| NotificationError::Malformed("no `id`".to_owned()))?
            .to_owned();
        let kind_name =
            text("type").ok_or_else(|| NotificationError::Malformed("no `type`".to_owned()))?;
        let object = text("object").map(str::to_owned);
        let reason = text("reason").unwrap_or("fake").to_owned();
        let kind = match kind_name {
            "hold_placed" => NotificationKind::HoldPlaced,
            "capture_succeeded" => NotificationKind::CaptureSucceeded,
            "payment_failed" => NotificationKind::PaymentFailed,
            "cancelled" => NotificationKind::Cancelled,
            "hosted_completed" => NotificationKind::HostedCompleted,
            "refund_settled" => NotificationKind::Refund(RailEventKind::RefundSettled),
            "refund_failed" => NotificationKind::Refund(RailEventKind::RefundFailed { reason }),
            "payee_updated" => NotificationKind::PayeeUpdated,
            other => NotificationKind::Unhandled(other.to_owned()),
        };
        let state = &*self.lock();
        // A hosted completion names the PAGE; the payment behind it is what the handler acts on.
        let (reference, hosted) = match (&kind, object) {
            (NotificationKind::HostedCompleted, Some(session)) => (
                state.sessions.get(&session).cloned(),
                Some(RailRef::new(self.rail.clone(), session)),
            ),
            (_, object) => (object, None),
        };
        let metadata = reference
            .as_ref()
            .and_then(|id| state.intents.get(id))
            .map(|intent| intent.metadata.clone())
            .unwrap_or_default();
        Ok(Notification {
            event_id,
            kind,
            reference: reference.map(|id| RailRef::new(self.rail.clone(), id)),
            hosted,
            occurred_at: now,
            metadata,
            raw: value,
        })
    }

    async fn onboard_payee(&self, request: OnboardPayee) -> Result<OnboardingLink, RailError> {
        if request.country.len() != 2 || !request.country.bytes().all(|b| b.is_ascii_uppercase()) {
            return Err(RailError::Permanent {
                message: format!(
                    "country `{}` is outside the payout regions this rail serves",
                    request.country
                ),
            });
        }
        let rail = self.rail.clone();
        let state = &mut *self.lock();
        let fault = state.onboarding_fault.clone();
        if let Some(OnboardingFault::Refused(message)) = &fault {
            return Err(RailError::Permanent {
                message: message.clone(),
            });
        }
        let created = request.position.is_none();
        let position = if let Some(position) = request.position {
            position.id
        } else {
            let id = state.next_id("acct");
            state.payees.insert(
                id.clone(),
                PayeeStanding {
                    position: RailRef::new(rail.clone(), id.clone()),
                    can_receive: false,
                    onboarding_complete: false,
                    blocked_reason: Some("requirements.past_due".to_owned()),
                    outstanding: vec!["external_account".to_owned()],
                },
            );
            id
        };
        // The position exists by now. A failure from here on says so when this call made it.
        let left = if created {
            format!(
                "; the receiving position `{position}` was created at the rail by this call and is recorded nowhere here"
            )
        } else {
            String::new()
        };
        match fault {
            Some(OnboardingFault::RefusedAfterCreate(message)) => {
                return Err(RailError::Permanent {
                    message: message + &left,
                });
            }
            Some(OnboardingFault::UnansweredAfterCreate(message)) => {
                return Err(RailError::Retryable {
                    message: message + &left,
                });
            }
            Some(OnboardingFault::Refused(_)) | None => {}
        }
        Ok(OnboardingLink {
            position: RailRef::new(rail, position.clone()),
            url: format!("https://connect.fake.invalid/onboard/{position}"),
            expires_at: time::OffsetDateTime::UNIX_EPOCH + Duration::seconds(300),
        })
    }

    async fn payee_standing(
        &self,
        _entity: &PlatformEntity,
        position: &RailRef,
    ) -> Result<PayeeStanding, RailError> {
        let is_unanswered = self.lock().is_standing_unanswered;
        if is_unanswered {
            std::future::pending::<()>().await;
        }
        self.lock()
            .payees
            .get(&position.id)
            .cloned()
            .ok_or_else(|| RailError::Permanent {
                message: format!("unknown payee position `{}`", position.id),
            })
    }

    /// The fake onboards anybody, in memory: there is nothing to read and nothing to doubt.
    async fn payee_readiness(&self, _entity: &PlatformEntity) -> PayeeReadiness {
        PayeeReadiness {
            mode: Some(RailMode::Test),
            can_onboard: Some(true),
            detail: "the in-memory rail onboards any payee; nothing it holds outlives the process"
                .to_owned(),
        }
    }
}

/// The fake stands in for a webhook endpoint: facts are read and acknowledged in process.
///
/// This is what makes the two-phase refund (`Refund` -> `RefundSettled`/`RefundFailed`) drivable
/// end to end with no network — the property the whole seam is proved with.
#[async_trait]
impl ever_now_payments_api::RailOutcomes for FakeRail {
    async fn pending(&self) -> Vec<RailEvent> {
        self.pending_events()
    }

    async fn acknowledge(&self, events: &[RailEvent]) {
        self.acknowledge_events(events);
    }
}

/// The plugin wrapper: lifecycle, manifest and the `payments` service declaration around one
/// shared [`FakeRail`].
#[derive(Debug, Default)]
pub struct FakePaymentsPlugin {
    rail: Arc<FakeRail>,
}

impl FakePaymentsPlugin {
    /// Builds the plugin with a fresh, empty rail.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The rail, for the composition root to hand to whoever requires `payments`.
    #[must_use]
    pub fn rail(&self) -> Arc<FakeRail> {
        Arc::clone(&self.rail)
    }
}

#[async_trait]
impl Plugin for FakePaymentsPlugin {
    fn manifest(&self) -> &'static PluginManifest {
        &MANIFEST
    }

    fn provides(&self) -> &'static [ServiceId] {
        &PROVIDES
    }

    /// The fake needs no configuration; anything but an empty object is a mistake worth failing
    /// the boot for, because it means the operator thought they were configuring something real.
    fn configure(&self, config: &serde_json::Value) -> PluginResult<()> {
        match config {
            serde_json::Value::Null => Ok(()),
            serde_json::Value::Object(map) if map.is_empty() => Ok(()),
            other => Err(PluginError::config(
                MANIFEST.id,
                format!("the fake rail takes no configuration, got {other}"),
            )),
        }
    }

    async fn init(&self, cx: &PluginContext) -> PluginResult<()> {
        info!(
            plugin = cx.plugin().as_str(),
            "fake payment rail initialised"
        );
        Ok(())
    }

    fn register(&self, _registrar: &mut Registrar<'_>) -> PluginResult<Vec<Registration>> {
        // Executing money is not a registrar surface: the composition root wires the rail to the
        // worker's job handlers directly. Nothing to contribute yet.
        Ok(vec![])
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ever_now_core::{Currency, Money, PlatformEntity, Rail};
    use ever_now_payments_api::{
        AuthorizeRequest, CaptureRequest, IdempotencyKey, PayeeRef, PayerRef, PaymentRail,
        PayoutRequest, RailError, RailEventKind, RefundRequest, RefundStatus, ReleaseRequest,
        TransferRequest,
    };
    use ever_now_plugin_api::{BoxedPlugin, Plugin};

    use super::{FakePaymentsPlugin, FakeRail, MANIFEST};

    const USD: Currency = Currency::Usd;

    fn money(minor: i64) -> Money {
        Money::from_minor(minor, USD)
    }

    fn entity() -> PlatformEntity {
        PlatformEntity::new("ever-technologies-ltd").unwrap()
    }

    fn payer() -> PayerRef {
        PayerRef {
            account: ulid::Ulid::nil(),
            instrument: None,
        }
    }

    fn payee() -> PayeeRef {
        PayeeRef {
            account: ulid::Ulid::nil(),
            position: None,
        }
    }

    fn key(rail: &FakeRail, name: &str) -> IdempotencyKey {
        IdempotencyKey::scoped(rail.rail(), name)
    }

    fn authorize_request(rail: &FakeRail, minor: i64, name: &str) -> AuthorizeRequest {
        AuthorizeRequest {
            entity: entity(),
            payer: payer(),
            amount: money(minor),
            hold_until: None,
            idempotency_key: key(rail, name),
            existing_hold: None,
        }
    }

    fn capture_request(
        rail: &FakeRail,
        hold: Option<ever_now_payments_api::RailRef>,
        minor: i64,
        name: &str,
    ) -> CaptureRequest {
        CaptureRequest {
            entity: entity(),
            hold,
            payer: payer(),
            amount: money(minor),
            idempotency_key: key(rail, name),
            existing: None,
        }
    }

    /// Reconstructing the fake rail must not mint a handle already present in the shared database.
    ///
    /// Both instances intentionally use the same rail name and idempotency key. Removing the
    /// per-instance namespace makes both first captures `fake_cap_1`, so a later event cannot be
    /// attributed to exactly one movement.
    #[tokio::test]
    async fn independent_instances_never_reuse_provider_handles() {
        let first = FakeRail::new();
        let second = FakeRail::new();

        let first_capture = first
            .capture(capture_request(&first, None, 5_000, "same-key"))
            .await
            .expect("first capture");
        let second_capture = second
            .capture(capture_request(&second, None, 5_000, "same-key"))
            .await
            .expect("second capture");

        assert_ne!(
            first_capture.reference.id, second_capture.reference.id,
            "a new fake instance must carry a boot-unique namespace, or restart reuses opaque \
             provider handles and makes webhook attribution ambiguous"
        );
    }

    #[tokio::test]
    async fn the_full_lifecycle_succeeds_and_every_reference_is_stamped_with_the_rail() {
        let rail = FakeRail::new();
        let hold = rail
            .authorize(authorize_request(&rail, 9_500, "auth-1"))
            .await
            .expect("authorize");
        let capture = rail
            .capture(capture_request(
                &rail,
                Some(hold.reference.clone()),
                9_500,
                "cap-1",
            ))
            .await
            .expect("capture");
        let transfer = rail
            .transfer(TransferRequest {
                entity: entity(),
                payee: payee(),
                amount: money(8_550),
                source_capture: capture.reference.clone(),
                idempotency_key: key(&rail, "tr-1"),
            })
            .await
            .expect("transfer");
        let payout = rail
            .payout(PayoutRequest {
                entity: entity(),
                payee: payee(),
                amount: money(8_550),
                idempotency_key: key(&rail, "po-1"),
            })
            .await
            .expect("payout");

        for reference in [
            &hold.reference,
            &capture.reference,
            &transfer.reference,
            &payout.reference,
        ] {
            assert_eq!(reference.rail.as_str(), "fake");
        }
        assert_eq!(capture.amount, money(9_500));
    }

    #[tokio::test]
    async fn an_outbid_leaders_hold_releases_and_stays_released() {
        let rail = FakeRail::new();
        let hold = rail
            .authorize(authorize_request(&rail, 5_000, "auth-1"))
            .await
            .expect("authorize");
        let release = ReleaseRequest {
            entity: entity(),
            hold: hold.reference.clone(),
            amount: money(5_000),
            idempotency_key: key(&rail, "rel-1"),
        };
        rail.release(release.clone()).await.expect("release");
        // Releasing again is success — the hold is gone either way.
        rail.release(release).await.expect("second release");
        // But the money can no longer be captured.
        let error = rail
            .capture(capture_request(&rail, Some(hold.reference), 5_000, "cap-1"))
            .await
            .expect_err("capture after release");
        assert!(
            matches!(error, RailError::Permanent { .. }),
            "got {error:?}"
        );
    }

    #[tokio::test]
    async fn amounts_ending_999_decline_and_the_control_amount_does_not() {
        let rail = FakeRail::new();
        let declined = rail
            .authorize(authorize_request(&rail, 4_999, "auth-1"))
            .await
            .expect_err("must decline");
        assert!(
            matches!(declined, RailError::Declined { .. }),
            "got {declined:?}"
        );
        assert!(!declined.is_retryable(), "a decline is not a retry");

        // Control: the neighbouring amount authorises, so the decline is the hook and not a bug.
        rail.authorize(authorize_request(&rail, 5_000, "auth-2"))
            .await
            .expect("control amount authorises");

        // The outright-charge lane declines on the same hook.
        let charged = rail
            .capture(capture_request(&rail, None, 4_999, "cap-1"))
            .await
            .expect_err("outright charge must decline");
        assert!(
            matches!(charged, RailError::Declined { .. }),
            "got {charged:?}"
        );
    }

    #[tokio::test]
    async fn amounts_ending_997_fail_retryably_everywhere() {
        let rail = FakeRail::new();
        let error = rail
            .authorize(authorize_request(&rail, 1_997, "auth-1"))
            .await
            .expect_err("must fail");
        assert!(error.is_retryable(), "got {error:?}");
        let error = rail
            .payout(PayoutRequest {
                entity: entity(),
                payee: payee(),
                amount: money(1_997),
                idempotency_key: key(&rail, "po-1"),
            })
            .await
            .expect_err("must fail");
        assert!(error.is_retryable(), "got {error:?}");
    }

    #[tokio::test]
    async fn a_refund_resolves_later_and_a_marked_refund_fails() {
        let rail = FakeRail::new();
        let capture = rail
            .capture(capture_request(&rail, None, 10_000, "cap-1"))
            .await
            .expect("capture");

        // The happy path: committed now, settled "later" via the event the webhook would carry.
        let refund = rail
            .refund(RefundRequest {
                entity: entity(),
                capture: capture.reference.clone(),
                amount: money(2_000),
                idempotency_key: key(&rail, "ref-1"),
            })
            .await
            .expect("refund");
        assert_eq!(refund.status, RefundStatus::Pending);

        // The forced-failure path: the call succeeds, the money did not come back.
        let failed = rail
            .refund(RefundRequest {
                entity: entity(),
                capture: capture.reference.clone(),
                amount: money(1_998),
                idempotency_key: key(&rail, "ref-2"),
            })
            .await
            .expect("a failed refund is a result, not an error");
        assert!(
            matches!(failed.status, RefundStatus::Failed { .. }),
            "got {failed:?}"
        );

        let events = rail.pending_events();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].kind, RailEventKind::RefundSettled);
        assert!(matches!(events[1].kind, RailEventKind::RefundFailed { .. }));
        assert_eq!(
            rail.pending_events(),
            events,
            "reading pending facts is non-destructive until acknowledgement"
        );
        rail.acknowledge_events(&events);
        assert!(
            rail.pending_events().is_empty(),
            "acknowledgement clears only committed facts"
        );
    }

    #[tokio::test]
    async fn a_replayed_idempotency_key_moves_no_new_money() {
        let rail = FakeRail::new();
        let first = rail
            .authorize(authorize_request(&rail, 5_000, "auth-1"))
            .await
            .expect("first");
        let replay = rail
            .authorize(authorize_request(&rail, 5_000, "auth-1"))
            .await
            .expect("replay");
        assert_eq!(first, replay, "the replay returns the original outcome");

        // The replayed hold is still the only hold: capturing it twice must fail, which it could
        // not if the replay had minted a second one.
        rail.capture(capture_request(
            &rail,
            Some(first.reference.clone()),
            5_000,
            "cap-1",
        ))
        .await
        .expect("capture");
        let error = rail
            .capture(capture_request(
                &rail,
                Some(first.reference),
                5_000,
                "cap-2",
            ))
            .await
            .expect_err("no second hold exists to capture");
        assert!(
            matches!(error, RailError::Permanent { .. }),
            "got {error:?}"
        );
    }

    #[tokio::test]
    async fn a_reused_key_with_different_parameters_is_refused() {
        let rail = FakeRail::new();
        rail.authorize(authorize_request(&rail, 5_000, "auth-1"))
            .await
            .expect("first");
        let error = rail
            .authorize(authorize_request(&rail, 6_000, "auth-1"))
            .await
            .expect_err("same key, different amount");
        assert!(
            matches!(error, RailError::Permanent { .. }),
            "got {error:?}"
        );
    }

    #[tokio::test]
    async fn a_capture_cannot_exceed_its_hold_but_a_partial_capture_can_underrun_it() {
        let rail = FakeRail::new();
        let hold = rail
            .authorize(authorize_request(&rail, 5_000, "auth-1"))
            .await
            .expect("authorize");
        let error = rail
            .capture(capture_request(
                &rail,
                Some(hold.reference.clone()),
                6_000,
                "cap-1",
            ))
            .await
            .expect_err("over-capture");
        assert!(
            matches!(error, RailError::Permanent { .. }),
            "got {error:?}"
        );

        // Control: the partial capture is the lane D1's pro-rata case needs.
        let capture = rail
            .capture(capture_request(&rail, Some(hold.reference), 4_000, "cap-2"))
            .await
            .expect("partial capture");
        assert_eq!(capture.amount, money(4_000));
    }

    #[tokio::test]
    async fn refunds_and_transfers_cannot_exceed_the_capture_that_funds_them() {
        let rail = FakeRail::new();
        let capture = rail
            .capture(capture_request(&rail, None, 5_000, "cap-1"))
            .await
            .expect("capture");

        rail.refund(RefundRequest {
            entity: entity(),
            capture: capture.reference.clone(),
            amount: money(3_000),
            idempotency_key: key(&rail, "ref-1"),
        })
        .await
        .expect("first refund");
        let error = rail
            .refund(RefundRequest {
                entity: entity(),
                capture: capture.reference.clone(),
                amount: money(3_000),
                idempotency_key: key(&rail, "ref-2"),
            })
            .await
            .expect_err("cumulative refunds exceed the capture");
        assert!(
            matches!(error, RailError::Permanent { .. }),
            "got {error:?}"
        );

        // D1's tranches: many transfers against one capture, until the capture is exhausted.
        for (index, minor) in [2_000_i64, 2_000, 1_000].iter().enumerate() {
            rail.transfer(TransferRequest {
                entity: entity(),
                payee: payee(),
                amount: money(*minor),
                source_capture: capture.reference.clone(),
                idempotency_key: key(&rail, &format!("tr-{index}")),
            })
            .await
            .expect("tranche");
        }
        let error = rail
            .transfer(TransferRequest {
                entity: entity(),
                payee: payee(),
                amount: money(1),
                source_capture: capture.reference,
                idempotency_key: key(&rail, "tr-overflow"),
            })
            .await
            .expect_err("the capture is exhausted");
        assert!(
            matches!(error, RailError::Permanent { .. }),
            "got {error:?}"
        );

        // A transfer against a capture the rail never made must name the problem.
        let error = rail
            .transfer(TransferRequest {
                entity: entity(),
                payee: payee(),
                amount: money(1),
                source_capture: ever_now_payments_api::RailRef::new(
                    Rail::new("fake").unwrap(),
                    "fake_cap_nonexistent",
                ),
                idempotency_key: key(&rail, "tr-unknown"),
            })
            .await
            .expect_err("unknown capture");
        assert!(
            matches!(error, RailError::Permanent { .. }),
            "got {error:?}"
        );
    }

    /// The contract-shape half of "the seam is not a seam until it is tested": this plugin's rail
    /// coerces to the same `dyn PaymentRail` the Stripe plugin's does, and the plugin itself is a
    /// well-formed `dyn Plugin` providing the `payments` service.
    #[test]
    fn the_rail_and_the_plugin_both_fit_their_contracts() {
        let plugin = FakePaymentsPlugin::new();
        let rail: Arc<dyn PaymentRail> = plugin.rail();
        assert_eq!(rail.rail().as_str(), "fake");

        let boxed: BoxedPlugin = Arc::new(plugin);
        assert_eq!(boxed.manifest().id, MANIFEST.id);
        assert_eq!(
            boxed.provides().first().map(|s| s.as_str()),
            Some(ever_now_payments_api::SERVICE_NAME)
        );
    }

    #[test]
    fn configuration_is_refused_because_none_exists() {
        let plugin = FakePaymentsPlugin::new();
        plugin
            .configure(&serde_json::Value::Null)
            .expect("null is fine");
        plugin
            .configure(&serde_json::json!({}))
            .expect("empty is fine");
        assert!(
            plugin
                .configure(&serde_json::json!({ "secret_key": "x" }))
                .is_err(),
            "an operator configuring the fake thinks it is real — fail the boot"
        );
    }
}

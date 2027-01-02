// SPDX-License-Identifier: Apache-2.0
//! Ports — the seams the core depends on and other tiers implement.
//!
//! The core defines *what it needs* and never *how it is provided*. `ever-now-db` implements
//! [`Clock`] against the wall clock and [`Jobs`] against Postgres; `ever-now-realtime` implements
//! [`EventPublisher`] against the outbox; the test kit implements all of them in memory.
//!
//! This is what keeps `ever-now-core` free of `sqlx`, `axum` and a tokio runtime — a property the
//! build asserts rather than trusts.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::{error::Result, event::Topic, money::Money};

/// The source of "now".
///
/// Injected rather than called directly so that auction closes, tranche schedules and
/// authorisation windows are testable without sleeping. Production wall-clock time is one
/// implementation; the deterministic test clock is another.
pub trait Clock: Send + Sync {
    /// The current instant, UTC.
    fn now(&self) -> OffsetDateTime;
}

/// An event queued for publication.
///
/// Deliberately *not* an [`crate::event::Event`]: `id` and `seq` are assigned by the outbox when
/// the row is written, so a caller cannot invent them and cannot publish out of band.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingEvent {
    /// The fan-out key.
    pub topic: Topic,
    /// What happened.
    pub event_type: String,
    /// The facts.
    pub data: serde_json::Value,
}

impl PendingEvent {
    /// Builds a pending event.
    #[must_use]
    pub fn new(
        topic: impl Into<Topic>,
        event_type: impl Into<String>,
        data: serde_json::Value,
    ) -> Self {
        Self {
            topic: topic.into(),
            event_type: event_type.into(),
            data,
        }
    }
}

/// Writes events into the transactional outbox.
///
/// The implementation must enlist in the **caller's** transaction: an event is published if and
/// only if the domain change that produced it commits. An implementation that publishes
/// out-of-band is a defect, because it can announce something that never happened.
#[async_trait]
pub trait EventPublisher: Send + Sync {
    /// Queues an event for publication as part of the current transaction.
    ///
    /// # Errors
    /// Propagates the storage failure.
    async fn publish(&self, event: PendingEvent) -> Result<()>;
}

/// A unit of deferred work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobSpec {
    /// The handler's identifier, e.g. `auction.close`.
    pub kind: String,
    /// Handler-defined arguments.
    pub payload: serde_json::Value,
    /// The earliest moment the job may run. `None` means as soon as a worker is free.
    #[serde(with = "time::serde::rfc3339::option")]
    pub run_at: Option<OffsetDateTime>,
}

impl JobSpec {
    /// A job to run as soon as possible.
    #[must_use]
    pub fn now(kind: impl Into<String>, payload: serde_json::Value) -> Self {
        Self {
            kind: kind.into(),
            payload,
            run_at: None,
        }
    }

    /// A job to run no earlier than `at` — an auction close, a tranche disbursement.
    #[must_use]
    pub fn at(kind: impl Into<String>, payload: serde_json::Value, at: OffsetDateTime) -> Self {
        Self {
            kind: kind.into(),
            payload,
            run_at: Some(at),
        }
    }
}

/// Enqueues deferred work.
///
/// Like [`EventPublisher`], the implementation enlists in the caller's transaction: a job that
/// schedules an auction close must not exist if the bid that scheduled it rolled back.
#[async_trait]
pub trait Jobs: Send + Sync {
    /// Enqueues a job as part of the current transaction.
    ///
    /// # Errors
    /// Propagates the storage failure.
    async fn enqueue(&self, job: JobSpec) -> Result<()>;
}

/// Reads committed events awaiting delivery, and records that they were delivered.
///
/// **Why this is a port rather than a direct dependency.** The dispatcher belongs conceptually to
/// the real-time layer, but it must read the outbox, which the database layer owns — and both sit
/// in the same tier, so neither may depend on the other. Expressing the need as a port in the
/// foundation keeps the tier rule intact and, more usefully, lets the dispatcher be tested with an
/// in-memory source and no database at all.
#[async_trait]
pub trait OutboxSource: Send + Sync {
    /// Committed, undelivered events in commit order, oldest first.
    ///
    /// # Errors
    /// Propagates the storage failure.
    async fn undispatched(&self, limit: i64) -> Result<Vec<crate::event::Event>>;

    /// Records that these events were dispatched, and announces to every process — through
    /// [`Announcements`] — exactly the ones this call marked. Must be idempotent: a row already
    /// marked is neither marked nor announced again, so a second pass over it is not a new event to
    /// anyone.
    ///
    /// # Errors
    /// Propagates the storage failure.
    async fn mark_dispatched(&self, ids: &[ulid::Ulid]) -> Result<u64>;
}

/// What one process hears about rows that some dispatcher, in any process, has marked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Announcement {
    /// Rows a dispatcher marked, fetched back whole, oldest first.
    Dispatched(Vec<crate::event::Event>),
    /// This process may have missed announcements before this point (a lost or silent listener,
    /// a fetch that failed). How many is unknown, so everything listening here must resynchronise.
    Gap,
    /// This process can vouch again — a reopened listener has heard its first heartbeat, or a
    /// fetch that had been failing works again — so it misses nothing from here until the next
    /// [`Announcement::Gap`]. Carries no events; it is the moment [`Announcements::listening`]
    /// turns true when no rows were announced to show it.
    Heard,
}

/// The announcements every API process hears, whichever process's dispatcher marked the rows.
///
/// Each process owns its own hub, and a row is marked by exactly one dispatcher. Publishing what a
/// process marked itself would reach only that process's subscribers; publishing what it hears here
/// reaches every process's subscribers, once each.
#[async_trait]
pub trait Announcements: Send {
    /// Waits for the next announcement.
    ///
    /// # Errors
    /// A failure the implementation could not turn into a [`Announcement::Gap`] itself.
    async fn next(&mut self) -> Result<Announcement>;

    /// Whether this process can vouch, right now, that it misses nothing: a listener is open and
    /// has heard something since it opened. Read after every [`next`](Announcements::next).
    ///
    /// False from the moment a listener is lost until its replacement first hears, which for a
    /// listener that can never hear (a transaction-mode pooler) is for ever. A live page that
    /// arrives meanwhile is told so instead of showing "live". In-process feeds never miss
    /// anything, hence the default.
    fn listening(&self) -> bool {
        true
    }
}

/// Shared sources delegate, so a binary can hold one `Arc` and hand clones to the dispatcher, the
/// health check and the metrics exporter without wrapping it at each call site.
#[async_trait]
impl<T: OutboxSource + ?Sized> OutboxSource for std::sync::Arc<T> {
    async fn undispatched(&self, limit: i64) -> Result<Vec<crate::event::Event>> {
        (**self).undispatched(limit).await
    }

    async fn mark_dispatched(&self, ids: &[ulid::Ulid]) -> Result<u64> {
        (**self).mark_dispatched(ids).await
    }
}

/// An instruction to move money.
///
/// **Placement is deliberate and was a resolved architectural conflict.** `MoneyCommand` is
/// vocabulary, so it lives in the foundation tier where the plugin contract can name it; only the
/// ledger can *apply* one. A plugin may freely construct a command — that is not the dangerous
/// act. The guarantee is that the core, and only the core, executes it, gated on the plugin
/// having declared the capability to propose money movement at all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum MoneyCommand {
    /// Place a hold on a buyer's payment method (the hour/day auction lane).
    Hold {
        /// Who is being held against.
        payer: String,
        /// How much.
        amount: Money,
        /// Idempotency key — the same key must never produce a second hold.
        idempotency_key: String,
        /// The rail's identifier of an authorisation the payer's OWN interaction already placed
        /// — a checkout's `PaymentIntent` in `requires_capture`. The worker's `authorize` ADOPTS
        /// it (retrieve + verify) instead of creating a second one; `None` is the off-session
        /// path where the worker authorises against a saved instrument.
        ///
        /// `serde(default)` so every `ever_now_rail_call.command` and job payload written before the
        /// field existed still parses: a stored command that stops parsing is a movement that
        /// stops being resolvable.
        #[serde(default)]
        rail_hold: Option<String>,
    },
    /// Release a hold without charging (the current leader was outbid).
    ///
    /// # Why this carries the payer and the amount
    ///
    /// A hold is recorded as a contra-pair — `holds:pending:{payer}` debited, `holds:counterparty`
    /// credited — so releasing it means posting the exact reverse. Without the payer and the
    /// amount the applier cannot name the account or the sum, and the release degenerates into an
    /// entry that reverses nothing while *appearing* to succeed: the pending-hold balance stays at
    /// the full amount for ever, and every outbid leader adds another phantom.
    ///
    /// Carrying them here rather than looking them up keeps the applier free of queries and makes
    /// the reversal exact by construction. The caller placed the hold; it knows both values.
    ReleaseHold {
        /// The hold to release, as the rail knows it.
        hold_id: String,
        /// Whose hold it was — names the account the reversal credits back.
        payer: String,
        /// The amount originally held. Must equal the [`Self::Hold`] amount, or the contra-pair
        /// does not net to zero and the phantom persists at the difference.
        amount: Money,
    },
    /// Capture money that was held, or charge outright (the week/month capture lane).
    Capture {
        /// The hold being captured, when there is one.
        hold_id: Option<String>,
        /// Who is being charged.
        payer: String,
        /// How much.
        amount: Money,
        /// Idempotency key.
        idempotency_key: String,
        /// The rail's identifier of a payment the payer's OWN interaction already made or
        /// authorised — a checkout's `PaymentIntent`. The worker captures it if it is still held,
        /// or ADOPTS it if the rail already captured it (automatic-capture checkouts).
        ///
        /// **Distinct from `hold_id`**, which is Ever Now's ledger reference and drives the
        /// hold-consumption legs in the applier: a buy-now paid through checkout is
        /// `Capture { hold_id: None, rail_ref: Some(pi) }` — no hold entry exists in the ledger,
        /// so no contra-pair is reversed, while the rail captures the pre-authorised intent.
        /// Keeping ledger truth and rail truth in separate fields is what stops a phantom
        /// `holds:pending` leg.
        #[serde(default)]
        rail_ref: Option<String>,
    },
    /// Commit to returning captured money, in full or in part.
    ///
    /// **Committed, not completed.** The rail has accepted the refund; it has not landed. Resolve
    /// it with [`Self::RefundSettled`] or [`Self::RefundFailed`] — a refund booked as final at this
    /// point is the ledger asserting a buyer was repaid while the money is still Ever Now's.
    Refund {
        /// What is being refunded.
        capture_id: String,
        /// Whose obligation this discharges.
        payer: String,
        /// How much — a partial refund is the pro-rata case on a long slot.
        amount: Money,
        /// Idempotency key.
        idempotency_key: String,
    },
    /// Move settled money to a seller's balance.
    Transfer {
        /// Who receives it.
        payee: String,
        /// How much.
        amount: Money,
        /// **The capture this transfer is funded by.**
        ///
        /// Required for two independent reasons. Stripe's allocated-funds transfers need the
        /// source charge; and D1 pays a long slot in *tranches* — many transfers against **one**
        /// capture — a relationship that is inexpressible without naming the source, so the
        /// pro-rata disbursement schedule simply could not be built.
        source_capture: String,
        /// Idempotency key.
        idempotency_key: String,
    },

    /// Allocate a captured amount to its final owners: the seller, and Ever Now's fee.
    ///
    /// # Why this command exists
    ///
    /// Without it three things go wrong at once. The buyer-side obligation created by
    /// [`Self::Capture`] is **never discharged** and grows for ever; the seller's liability would
    /// be moved the *wrong way* by `Transfer`; and **Ever Now's fee is never posted at all**, so
    /// the ledger cannot answer "how much have we earned" — the entire revenue model of D6/D32
    /// is absent from the books.
    ///
    /// Settling does all three in **one balanced entry**, which is the only way they can be
    /// consistent: money is moved *between* obligations, never created or destroyed.
    Settle {
        /// The capture being allocated.
        capture_id: String,
        /// Whose obligation is discharged.
        payer: String,
        /// Who is owed the net.
        payee: String,
        /// The winning bid — the number both fees are computed from.
        bid: Money,
        /// What the buyer was actually charged (`bid` + buyer fee). Carried rather than recomputed
        /// so the entry reconciles against the real capture rather than against an assumption.
        charged: Money,
        /// Idempotency key.
        idempotency_key: String,
    },

    /// The rail confirmed a refund reached the buyer.
    RefundSettled {
        /// The refund being confirmed.
        refund_id: String,
        /// How much.
        amount: Money,
        /// Idempotency key.
        idempotency_key: String,
    },

    /// The rail **rejected** a refund — an expired or closed card, which is documented and
    /// expected — so the money is still Ever Now's obligation.
    ///
    /// Without this, a refund posted once and optimistically, and the ledger claimed a buyer had
    /// been repaid while Ever Now still held their money.
    RefundFailed {
        /// The refund that failed.
        refund_id: String,
        /// How much.
        amount: Money,
        /// Whose obligation is restored.
        payer: String,
        /// Idempotency key.
        idempotency_key: String,
    },

    /// Money actually leaving for a seller's bank — what D3's trust ladder schedules.
    ///
    /// Distinct from [`Self::Settle`]: settling says *what a seller is owed*; paying out says
    /// *the money has gone*. Conflating them makes it impossible to see undisbursed balances,
    /// which is precisely the number D1's pro-rata refund protection depends on.
    Payout {
        /// Who is being paid.
        payee: String,
        /// How much.
        amount: Money,
        /// Idempotency key.
        idempotency_key: String,
    },

    /// Allocate a captured PLATFORM charge to Ever Now's own revenue: no seller, no buyer fee, no
    /// seller fee (D93 — the Account Activation SKU is a platform charge, not a brokered sale).
    ///
    /// [`Self::Settle`] cannot be reused for it: it cross-checks `charged − bid` against the buyer
    /// fee schedule and D93 rules **no fee** on this SKU (D115 rules none on rank claims either),
    /// so a settle would refuse a correct activation or claim as a fee mismatch. One balanced entry: the buyer's obligation is discharged
    /// and the whole amount is Ever Now's.
    SettlePlatform {
        /// The capture being allocated.
        capture_id: String,
        /// Whose obligation is discharged.
        payer: String,
        /// The whole captured amount — all of it is revenue.
        amount: Money,
        /// What the charge was for (`activation`) — names the revenue account.
        purpose: String,
        /// Idempotency key.
        idempotency_key: String,
    },

    /// Allocate a captured charge to its payee WHOLE: no buyer fee, no seller fee (spec 040 FR-012;
    /// D124 — a trial's verification fee is the seller's, and Ever Now takes nothing from it).
    ///
    /// Neither neighbour can be reused. [`Self::Settle`] prices both fees and refuses a charge that
    /// does not carry them, and [`Self::SettlePlatform`] makes the money Ever Now's own. One balanced
    /// entry: the buyer's obligation is discharged and the whole amount is owed to the payee.
    ///
    /// A sale without a fee is an exemption, so the applier decides it, and not the plugin that
    /// asks: only a purpose in [`PASS_THROUGH_PURPOSES`] is booked.
    SettlePassThrough {
        /// The capture being allocated.
        capture_id: String,
        /// Whose obligation is discharged.
        payer: String,
        /// Who is owed the whole amount.
        payee: String,
        /// The whole captured amount.
        amount: Money,
        /// What the charge was for, one of [`PASS_THROUGH_PURPOSES`].
        purpose: String,
        /// Idempotency key.
        idempotency_key: String,
    },

    /// Undo a [`Self::SettlePassThrough`] exactly, so the capture can be refunded (spec 040 FR-016).
    ///
    /// The applier finds the entry the settle booked and posts its inverse, so what is taken back
    /// from the payee is what was credited, whatever this command says: a different amount, or no
    /// such entry, is refused. The refund itself is a [`Self::Refund`] beside it.
    ReversePassThrough {
        /// The capture the settle allocated.
        capture_id: String,
        /// Whose obligation is restored.
        payer: String,
        /// Who gives the amount back.
        payee: String,
        /// The whole amount, as it was settled.
        amount: Money,
        /// The idempotency key of the settle being undone. It is this command's own key too: one
        /// settle is undone once.
        settle_key: String,
    },

    /// Allocate PART of a captured sale to its seller, as the time it paid for is used (spec 039
    /// FR-013, D123).
    ///
    /// [`Self::Settle`] cannot do it: it allocates the whole capture once, and its check that the
    /// buyer fee is one the schedule could have produced is a check on a whole sale. Here the fee was
    /// fixed on the whole sale and this carries its share. The seller fee is the applier's, priced on
    /// the slice from the seller's month like every other sale.
    SettleSlice {
        /// The capture being allocated in part.
        capture_id: String,
        /// Whose obligation is discharged.
        payer: String,
        /// Who is owed the net.
        payee: String,
        /// The slice of the price.
        price: Money,
        /// The slice of the buyer fee, which may be nothing on a small slice.
        buyer_fee: Money,
        /// Idempotency key.
        idempotency_key: String,
    },

    /// Take back part of a [`Self::SettleSlice`], or the whole of it: the seller corrected a report
    /// down, or a refund gives back time that was reported (spec 039 FR-015).
    ///
    /// It names the slice, so the seller fee that returns is the share of the fee that slice was
    /// charged, whatever the seller's month looks like today.
    ReverseSlice {
        /// The capture the slice was taken from.
        capture_id: String,
        /// Whose obligation is restored.
        payer: String,
        /// Who gives the amount back.
        payee: String,
        /// How much of the slice's price comes back.
        price: Money,
        /// How much of its buyer fee comes back.
        buyer_fee: Money,
        /// How much of its price earlier reversals took back already.
        reversed_before: Money,
        /// The idempotency key of the slice.
        slice_key: String,
        /// Idempotency key: a slice can be taken back in more than one step.
        idempotency_key: String,
    },
}

/// What a charge may be for, to be owed to its payee with no fee taken: a trial's verification fee
/// (D124), and nothing else. Adding one is a ruling about Ever Now's fees.
pub const PASS_THROUGH_PURPOSES: [&str; 1] = ["trial-fee"];

impl MoneyCommand {
    /// The first party on this command that is not one of Ever Now's own identities, if any.
    ///
    /// # D30's neutrality test, as something the code can check
    ///
    /// D30 states it as a rule about the trait: *if the trait mentions a provider type, it is
    /// wrong.* This is where that rule can leak: `payer` and `payee` are `String`, so nothing in
    /// the type stops a caller putting a rail's object id there — `cus_1`, `acct_1` — and the
    /// core's vocabulary becoming Stripe's.
    ///
    /// **Why it is worth enforcing rather than documenting.** `map_hold` builds the ledger account
    /// name `holds:pending:{payer}` out of this value. A rail id reaching it does not merely look
    /// wrong in a payload: it **permanently names an account in the ledger tree after a Stripe
    /// customer object**, in immutable hash-chained history. That is the "a rail migration would
    /// have to rewrite historical references" failure the register names, and it is unfixable after
    /// the fact — which is why the check is here, before any account is created.
    ///
    /// # Why the rule is "no underscore" and not a list of rail prefixes
    ///
    /// Every identity this product mints is free of `_` by construction:
    ///
    /// * an account id is a ULID — Crockford base32, digits and capitals only;
    /// * a handle is `[a-z][a-z0-9-]{2,29}` (`ever_now_core::handle`), hyphens and nothing else;
    /// * an anonymous buyer is `guest-…`, which is handle-shaped for that reason.
    ///
    /// Object ids from payment rails are the opposite: Stripe's are `cus_`, `acct_`, `pi_`,
    /// `pm_`, `seti_`, `tr_`, `po_`; other rails use the same underscore convention. So the
    /// separator is an exact discriminator with no false positive on any value this product can
    /// produce — and, unlike a prefix list, it does not need editing when a second rail arrives,
    /// which is the whole point of a neutrality rule.
    ///
    /// Rail-side identity is not homeless: it lives in the checkout adapter, where
    /// `PayerIdentity` names it, and in `ledger_entry.rail` beside the movement. Both are BELOW
    /// this boundary, which is where D30 puts them.
    #[must_use]
    pub fn foreign_party(&self) -> Option<&str> {
        [self.payer(), self.payee()]
            .into_iter()
            .flatten()
            .find(|party| party.contains('_'))
    }

    /// Who this command takes money from, where it names one.
    #[must_use]
    pub fn payer(&self) -> Option<&str> {
        match self {
            Self::Hold { payer, .. }
            | Self::ReleaseHold { payer, .. }
            | Self::Capture { payer, .. }
            | Self::Refund { payer, .. }
            | Self::Settle { payer, .. }
            | Self::RefundFailed { payer, .. }
            | Self::SettlePlatform { payer, .. }
            | Self::SettlePassThrough { payer, .. }
            | Self::ReversePassThrough { payer, .. }
            | Self::SettleSlice { payer, .. }
            | Self::ReverseSlice { payer, .. } => Some(payer.as_str()),
            _ => None,
        }
    }

    /// Who this command moves money to, where it names one.
    #[must_use]
    pub fn payee(&self) -> Option<&str> {
        match self {
            Self::Transfer { payee, .. }
            | Self::Settle { payee, .. }
            | Self::SettlePassThrough { payee, .. }
            | Self::ReversePassThrough { payee, .. }
            | Self::SettleSlice { payee, .. }
            | Self::ReverseSlice { payee, .. }
            | Self::Payout { payee, .. } => Some(payee.as_str()),
            _ => None,
        }
    }

    /// The idempotency key, where the command has one.
    ///
    /// Every command that *creates* money movement carries a key; [`Self::ReleaseHold`] references
    /// an existing hold by id and is idempotent by construction.
    #[must_use]
    pub fn idempotency_key(&self) -> Option<&str> {
        match self {
            Self::Hold {
                idempotency_key, ..
            }
            | Self::Capture {
                idempotency_key, ..
            }
            | Self::Settle {
                idempotency_key, ..
            }
            | Self::Refund {
                idempotency_key, ..
            }
            | Self::RefundSettled {
                idempotency_key, ..
            }
            | Self::RefundFailed {
                idempotency_key, ..
            }
            | Self::Transfer {
                idempotency_key, ..
            }
            | Self::Payout {
                idempotency_key, ..
            }
            | Self::SettlePlatform {
                idempotency_key, ..
            }
            | Self::SettlePassThrough {
                idempotency_key, ..
            }
            | Self::ReversePassThrough {
                settle_key: idempotency_key,
                ..
            }
            | Self::SettleSlice {
                idempotency_key, ..
            }
            | Self::ReverseSlice {
                idempotency_key, ..
            } => Some(idempotency_key),
            Self::ReleaseHold { .. } => None,
        }
    }

    /// Which rail call this command owes, if any.
    ///
    /// # Why this lives here and not in the host that dispatches it
    ///
    /// [`MoneyCommand`] is `#[non_exhaustive]`. Inside *this* crate that attribute is inert, so the
    /// match below is exhaustive with **no wildcard** and a variant added tomorrow fails the build
    /// on this line. In any other crate the compiler *requires* a wildcard — `plugin-host::apply`
    /// already carries a forced one — and a new money variant would fall silently through it to
    /// "no rail call", which is precisely the defect this classification exists to close: a command
    /// booked in the ledger that never reaches a rail, reported as success.
    ///
    /// So the placement is the mechanism. Forgetting must be a compile error, and this is the only
    /// file where it can be one.
    ///
    /// # Why "no rail call" costs a sentence
    ///
    /// [`RailOp::NoneBecause`] carries a reason rather than being a bare `None`. Six of the twelve
    /// variants genuinely move no money at a rail, and the difference between "this one is pure
    /// bookkeeping" and "somebody forgot" is invisible in a `None`. Writing the reason is the
    /// smallest thing that makes the author decide which of the two they meant.
    ///
    /// The mapping is the payment contract's own lifecycle table (`ever-now-payments-api`), which is
    /// why no arm here is a judgement call.
    #[must_use]
    pub const fn rail_op(&self) -> RailOp {
        match self {
            Self::Hold { .. } => RailOp::Authorize,
            Self::ReleaseHold { .. } => RailOp::Release,
            Self::Capture { .. } => RailOp::Capture,
            Self::Refund { .. } => RailOp::Refund,
            Self::Transfer { .. } => RailOp::Transfer,
            Self::Payout { .. } => RailOp::Payout,

            // Settle allocates an amount that ALREADY arrived at Capture between the seller, the
            // buyer's discharged obligation and Ever Now's fee. Corroborated by the mapping itself:
            // `map_settle` is the one arm in `plugin-host` with no `.via_rail(...)` and it touches
            // no `rail:funds` account.
            Self::Settle { .. } => {
                RailOp::NoneBecause("pure ledger allocation; money moved at Capture")
            }

            // The platform-charge twin of Settle (D93): the activation fee was captured by the
            // Capture beside it; this only says whose money it is now.
            Self::SettlePlatform { .. } => RailOp::NoneBecause(
                "pure ledger allocation of a platform charge; money moved at Capture",
            ),

            // The fee-free twin of Settle (D124), and its undoing: the Capture moved the money in,
            // and the Refund beside a reversal moves it back.
            Self::SettlePassThrough { .. } => {
                RailOp::NoneBecause("pure ledger allocation, no fee taken; money moved at Capture")
            }
            Self::ReversePassThrough { .. } => RailOp::NoneBecause(
                "pure ledger correction; the Refund beside it moves the money back",
            ),

            // A sale settled in parts (D123): the Capture moved all of it at once.
            Self::SettleSlice { .. } => {
                RailOp::NoneBecause("pure ledger allocation of a part; money moved at Capture")
            }
            Self::ReverseSlice { .. } => {
                RailOp::NoneBecause("pure ledger correction of a part; the capture stands")
            }

            // These two are posted FROM a rail answer — a webhook or a reconciler telling us how a
            // refund ended. Dispatching them would ask the rail to confirm what it just said.
            Self::RefundSettled { .. } | Self::RefundFailed { .. } => {
                RailOp::NoneBecause("posted FROM a RailEvent, not toward one")
            }
        }
    }
}

/// The rail call a [`MoneyCommand`] owes — the whole vocabulary of "what must happen off-ledger".
///
/// Deliberately names **no** payments type. `MoneyCommand` is foundation-tier vocabulary that the
/// plugin contract must be able to name, and the payment contract sits a tier above it; a
/// `RailOp` that mentioned `PaymentRail` would invert that edge and make the foundation
/// untestable without the contract. The worker maps these six words onto the six trait methods.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RailOp {
    /// Commit the payer's funds without taking them.
    Authorize,
    /// Take money, from a prior hold or outright.
    Capture,
    /// Give back an uncaptured hold.
    Release,
    /// Return captured money.
    Refund,
    /// Move settled money to a seller's position on the rail.
    Transfer,
    /// Send money from the seller's position to their bank.
    Payout,
    /// This command moves no money at a rail, **and here is why**.
    ///
    /// The reason is not decoration: see [`MoneyCommand::rail_op`].
    NoneBecause(&'static str),
}

impl RailOp {
    /// Whether this command must reach a rail before the movement it booked is real.
    #[must_use]
    pub const fn is_rail_bound(&self) -> bool {
        !matches!(self, Self::NoneBecause(_))
    }

    /// A short stable token for logs, the job payload and the `ever_now_rail_call` row.
    ///
    /// Stable because it is written to the database: renaming a variant must not orphan the rows
    /// that recorded the old name, so the strings are pinned by a test rather than derived.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Authorize => "authorize",
            Self::Capture => "capture",
            Self::Release => "release",
            Self::Refund => "refund",
            Self::Transfer => "transfer",
            Self::Payout => "payout",
            Self::NoneBecause(_) => "none",
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use time::macros::datetime;

    use super::{JobSpec, MoneyCommand, PendingEvent};
    use crate::money::{Currency, Money};

    #[test]
    fn pending_event_carries_no_id_or_seq() {
        // The outbox assigns identity; a caller must not be able to forge it.
        let json = serde_json::to_value(PendingEvent::new("tag:rust", "rank.claimed", json!({})))
            .expect("serialises");
        let object = json.as_object().expect("object");
        assert!(!object.contains_key("id"));
        assert!(!object.contains_key("seq"));
    }

    #[test]
    fn scheduled_jobs_keep_their_run_time() {
        let at = datetime!(2026-09-01 12:00:00 UTC);
        let job = JobSpec::at("auction.close", json!({ "auction_id": "x" }), at);
        assert_eq!(job.run_at, Some(at));
        assert_eq!(JobSpec::now("mail.send", json!({})).run_at, None);
    }

    #[test]
    fn money_movements_carry_idempotency_keys() {
        let amount = Money::from_minor(9_500, Currency::Usd);
        let hold = MoneyCommand::Hold {
            payer: "buyer-1".into(),
            amount,
            idempotency_key: "bid-01J9".into(),
            rail_hold: None,
        };
        assert_eq!(hold.idempotency_key(), Some("bid-01J9"));
        // Releasing an existing hold references it by id, so it needs no key of its own.
        assert_eq!(
            MoneyCommand::ReleaseHold {
                hold_id: "h_1".into(),
                // The payer and the amount are carried so the reversal can be exact; they are not
                // an idempotency key, and a release is idempotent through the hold id alone.
                payer: "buyer-1".into(),
                amount,
            }
            .idempotency_key(),
            None
        );
    }

    /// A command stored BEFORE the checkout fields existed — in `ever_now_rail_call.command` and in
    /// every queued `money.rail` payload — must still parse, or every in-flight movement of the
    /// deployment becomes unresolvable at the upgrade.
    #[test]
    fn a_command_stored_before_the_checkout_fields_still_parses() {
        let old_hold = json!({
            "Hold": { "payer": "01J0", "amount": { "minor": 500, "currency": "USD" },
                      "idempotency_key": "k" }
        });
        let parsed: MoneyCommand = serde_json::from_value(old_hold).expect("old payload parses");
        assert!(matches!(
            parsed,
            MoneyCommand::Hold {
                rail_hold: None,
                ..
            }
        ));
        let old_capture = json!({
            "Capture": { "hold_id": null, "payer": "01J0",
                         "amount": { "minor": 500, "currency": "USD" }, "idempotency_key": "k" }
        });
        let parsed: MoneyCommand = serde_json::from_value(old_capture).expect("old capture parses");
        assert!(matches!(
            parsed,
            MoneyCommand::Capture { rail_ref: None, .. }
        ));

        // The control: a payload that CARRIES the field round-trips it, so the default is a
        // default and not a field that is silently dropped.
        let with = MoneyCommand::Capture {
            hold_id: None,
            payer: "01J0".into(),
            amount: Money::from_minor(500, Currency::Usd),
            idempotency_key: "k".into(),
            rail_ref: Some("pi_123".into()),
        };
        let back: MoneyCommand =
            serde_json::from_value(serde_json::to_value(&with).expect("serialises"))
                .expect("round-trips");
        assert_eq!(back, with);
    }

    /// D93: the activation SKU is a pure allocation — the Capture beside it moved the money.
    #[test]
    fn settle_platform_owes_no_rail_call_and_says_why() {
        let command = MoneyCommand::SettlePlatform {
            capture_id: "c".into(),
            payer: "01J0".into(),
            amount: Money::from_minor(500, Currency::Usd),
            purpose: "activation".into(),
            idempotency_key: "k".into(),
        };
        assert!(!command.rail_op().is_rail_bound());
        assert!(matches!(command.rail_op(), super::RailOp::NoneBecause(_)));
        assert_eq!(command.idempotency_key(), Some("k"));
    }

    /// D124: a trial's fee is allocated, and given back, without a rail call of its own; and both
    /// name the two parties, so a rail's identifier in either is refused before an account exists.
    #[test]
    fn a_pass_through_and_its_reversal_owe_no_rail_call_and_name_both_parties() {
        let amount = Money::from_minor(900, Currency::Usd);
        let settle = MoneyCommand::SettlePassThrough {
            capture_id: "c".into(),
            payer: "01J0".into(),
            payee: "northwind".into(),
            amount,
            purpose: "trial-fee".into(),
            idempotency_key: "k".into(),
        };
        let reverse = MoneyCommand::ReversePassThrough {
            capture_id: "c".into(),
            payer: "01J0".into(),
            payee: "acct_1".into(),
            amount,
            settle_key: "k".into(),
        };
        for command in [&settle, &reverse] {
            assert!(!command.rail_op().is_rail_bound());
            assert_eq!(command.idempotency_key(), Some("k"));
            assert_eq!(command.payer(), Some("01J0"));
        }
        assert_eq!(settle.foreign_party(), None);
        assert_eq!(reverse.foreign_party(), Some("acct_1"));
    }

    /// D123: a sale settled in parts asks the rail for nothing, and both commands name the two
    /// parties, so a rail's identifier in either is refused.
    #[test]
    fn a_slice_and_its_reversal_owe_no_rail_call_and_name_both_parties() {
        let price = Money::from_minor(5_800, Currency::Usd);
        let buyer_fee = Money::from_minor(290, Currency::Usd);
        let settle = MoneyCommand::SettleSlice {
            capture_id: "c".into(),
            payer: "01J0".into(),
            payee: "northwind".into(),
            price,
            buyer_fee,
            idempotency_key: "r:1".into(),
        };
        let reverse = MoneyCommand::ReverseSlice {
            capture_id: "c".into(),
            payer: "01J0".into(),
            payee: "acct_1".into(),
            price,
            buyer_fee,
            reversed_before: Money::zero(Currency::Usd),
            slice_key: "r:1".into(),
            idempotency_key: "r:2".into(),
        };
        for command in [&settle, &reverse] {
            assert!(!command.rail_op().is_rail_bound());
            assert_eq!(command.payer(), Some("01J0"));
        }
        assert_eq!(settle.idempotency_key(), Some("r:1"));
        assert_eq!(reverse.idempotency_key(), Some("r:2"));
        assert_eq!(settle.foreign_party(), None);
        assert_eq!(reverse.foreign_party(), Some("acct_1"));
    }
}

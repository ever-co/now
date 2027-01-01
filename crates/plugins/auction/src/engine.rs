// SPDX-License-Identifier: Apache-2.0
//! The pure decision core (spec 003 FR-1).
//!
//! Everything here is a function over `(state, request, now, policy)` returning [`Decision`] —
//! no I/O, no clock read, no database. The engine **decides**; it never performs. Money moves
//! only when the host applies the returned effects (spec 002), which is what makes every rule in
//! spec 003 assertable by calling a function.
//!
//! Deliberately absent: any `kind` field. Human and agent auctions are the same auction (D50,
//! FR-6); species drives presets and disclosure elsewhere, never a decision here.

use ever_now_core::{EverNowError, FeeBand, JobSpec, Money, MoneyCommand, PendingEvent, Result};
use ever_now_plugin_api::Effects;
use rust_decimal::{Decimal, RoundingStrategy};
use time::{Duration, OffsetDateTime};

/// Soft-close parameters for one auction, derived from the slot duration.
///
/// The table and formula: `Q = min(5 min, S/12)` floored at 30 s,
/// `E_max = min(15 min, S/4)` for sub-hour blocks, with the published larger values above the
/// hour. Both are **configuration in shape** (FR-5) — this type is the default derivation, and a
/// deployment may override either number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SoftClose {
    /// The quiet period: the auction cannot close while the leading bid is younger than this.
    pub quiet_period: Duration,
    /// The cap on total extension past the scheduled close. Disclosed on the auction page —
    /// an undisclosed cap is a sniping window, not a circuit breaker (US4).
    pub max_extension: Duration,
}

impl SoftClose {
    /// The defaults for a slot of duration `s`.
    #[must_use]
    pub fn for_duration(s: Duration) -> Self {
        let hour = Duration::hours(1);
        let day = Duration::hours(8);
        let week = Duration::hours(40);
        if s < hour {
            // Q = max(30 s, S/12); E_max = S/4. Reproduces the Hour row exactly at S = 1 h.
            let quiet = core::cmp::max(s / 12, Duration::seconds(30));
            Self {
                quiet_period: quiet,
                max_extension: s / 4,
            }
        } else if s < day {
            Self {
                quiet_period: Duration::minutes(5),
                max_extension: Duration::minutes(15),
            }
        } else if s <= week {
            Self {
                quiet_period: Duration::minutes(10),
                max_extension: Duration::minutes(60),
            }
        } else {
            Self {
                quiet_period: Duration::minutes(10),
                max_extension: Duration::hours(6),
            }
        }
    }
}

/// Auction parameters in force. Configuration, never literals (FR-5).
#[derive(Debug, Clone)]
pub struct AuctionPolicy {
    /// The buyer fee schedule (D115: 5% on the first $1,000 bought in a calendar month, 3% above).
    /// The engine charges the fee frozen on the request ([`BidRequest::buyer_fee`]) and checks it
    /// against this; with none frozen it charges a new buyer's fee.
    pub buyer_fee: FeeBand,
    /// Bid increment as a fraction of the standing bid (D72 §2.7: a percentage…).
    pub increment_rate: Decimal,
    /// …with a floor, in the auction's currency.
    pub increment_floor_minor: i64,
}

impl AuctionPolicy {
    /// Defaults: D115's buyer fee; 5% increment with D80's $5 launch floor. The floor remains
    /// deployment configuration rather than auction-engine policy.
    #[must_use]
    pub fn defaults() -> Self {
        Self {
            buyer_fee: FeeBand::D115_BUYER,
            increment_rate: Decimal::new(5, 2),
            increment_floor_minor: 500,
        }
    }

    /// The smallest amount that displaces `standing`.
    ///
    /// D72 §2.7 rules the increment's *shape* — a percentage of the standing bid, with a floor —
    /// and rules nothing about its rounding, so it goes to the nearer cent. Deliberately **not**
    /// §2.6's round-up: that rule governs what Ever Now charges, and how high the bar to outbid sits
    /// is a different product question that would need its own ruling to move.
    ///
    /// # Errors
    /// [`EverNowError::Money`] on arithmetic overflow.
    pub fn minimum_to_displace(&self, standing: Money) -> Result<Money> {
        let scaled =
            standing.apply_rate(self.increment_rate, RoundingStrategy::MidpointAwayFromZero)?;
        let floor = Money::from_minor(self.increment_floor_minor, standing.currency());
        let increment = if scaled.minor() >= floor.minor() {
            scaled
        } else {
            floor
        };
        standing.checked_add(increment)
    }

    /// What a buyer with no purchases yet this month is charged for a bid: the bid plus the
    /// Starter fee, rounded up (D72 §2.6, D115). The public figure every surface shows before it
    /// knows who is buying.
    ///
    /// # Errors
    /// [`EverNowError::Money`] on arithmetic overflow.
    pub fn charged_for(&self, bid: Money) -> Result<Money> {
        self.charged_at(bid, 0)
    }

    /// What a buyer who has already bought `volume_minor` this calendar month is charged for a
    /// bid: the bid plus D115's marginal fee from that volume.
    ///
    /// # Errors
    /// [`EverNowError::Money`] on arithmetic overflow.
    pub fn charged_at(&self, bid: Money, volume_minor: i64) -> Result<Money> {
        bid.checked_add(self.buyer_fee.fee(bid, volume_minor)?)
    }

    /// What THIS request is charged: its bid plus the fee frozen on it at quote time (FR-004), or
    /// a new buyer's fee when none was frozen (the direct lane).
    ///
    /// The engine never re-prices a frozen fee: the buyer's month may have moved since the quote,
    /// and the charge must be exactly what they were shown. It does refuse a frozen fee no volume
    /// could have produced, because that fee was built under a schedule that is not in force.
    ///
    /// # Errors
    /// [`EverNowError::Money`] on arithmetic overflow or a frozen fee outside the schedule.
    pub fn charged_for_request(&self, bid: &BidRequest) -> Result<Money> {
        self.charged_with(bid.amount, bid.buyer_fee)
    }

    /// What `amount` is charged with the fee `frozen` at quote time (FR-004), or a new buyer's fee
    /// when none was frozen — the one rule [`Self::charged_for_request`] and a fixed-price purchase
    /// ([`decide_purchase`]) both apply, so a purchase's fee is never judged by a second copy.
    ///
    /// # Errors
    /// [`EverNowError::Money`] on arithmetic overflow or a frozen fee outside the schedule.
    pub fn charged_with(&self, amount: Money, frozen: Option<Money>) -> Result<Money> {
        match frozen {
            Some(fee) => {
                if !self.buyer_fee.admits(amount, fee)? {
                    return Err(EverNowError::money(format!(
                        "the buyer fee {fee:?} frozen on this bid is outside the schedule in \
                         force for {amount:?}"
                    )));
                }
                amount.checked_add(fee)
            }
            None => self.charged_for(amount),
        }
    }
}

/// Which lane moves the money for this block (D1).
///
/// Hour and day hold, week and month capture — D1's published axis. The 15/30-minute blocks D53
/// opened have no ruled lane (spec 003 marks it ⚠️ open); this engine runs them on the **hold
/// lane** as the engineering default, because the operative constraint is the card-authorisation
/// window and a sub-hour auction closes well inside it. Recorded as a default awaiting a ruling,
/// not as a ruling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    /// Authorise now, capture at close (hour/day and, by default, below).
    Hold,
    /// Capture at once, refund losers (week/month — the auth window cannot span the auction).
    Capture,
}

impl Lane {
    /// The lane for a slot duration.
    #[must_use]
    pub fn for_duration(s: Duration) -> Self {
        if s > Duration::hours(8) {
            Self::Capture
        } else {
            Self::Hold
        }
    }
}

/// What displacing a leader did with their money, named the way `ever_now_rail_call` names it.
///
/// # Why a key and not a sentence
///
/// The outbid mail and the dashboard's bids panel both have to state the money's position, and
/// **neither of them may state it from the lane alone.** The lane says what was ASKED FOR — a
/// hold release or a refund — and asking is not moving: the request is booked in the ledger, then
/// dispatched to the rail by a worker, then answered, then (for a refund) settled by a second
/// asynchronous fact. Every one of those steps can be pending or can fail, and a surface that
/// renders "your money was released" off the lane is telling the buyer where their money is on
/// the strength of an intention.
///
/// So the engine emits the ONE thing that lets a reader look the answer up: the movement key of
/// the `ever_now_rail_call` row the release or refund is dispatched under. It is composed here,
/// beside the `MoneyCommand` it describes, because the composition has three inputs — the ledger
/// entry kind the host maps the command to, the reference the host qualifies with this plugin's
/// id, and the plugin id itself — and a consumer that re-derived any of them would drift the
/// moment a mapping changed and would then silently find no row, which reads exactly like
/// "nothing has happened yet".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplacedMoney {
    /// The ledger entry kind `ever-now-plugin-host` maps the command to.
    pub entry_kind: &'static str,
    /// The ledger reference, already qualified with this plugin's id.
    pub reference: String,
}

impl DisplacedMoney {
    /// The hold lane: displacing releases the incumbent's authorisation.
    #[must_use]
    pub fn release(hold_id: &str) -> Self {
        Self {
            entry_kind: "money.hold_released",
            reference: format!("{}:{hold_id}", crate::MANIFEST.id.as_str()),
        }
    }

    /// The capture lane: displacing refunds the incumbent's captured charge.
    ///
    /// `map_refund` composes its reference as `{capture_id}:{idempotency_key}`; that composition
    /// is restated here rather than imported because `ever-now-plugin-host` sits ABOVE the plugins
    /// in the tier order and this crate cannot depend on it. The pairing is pinned by
    /// `crates/integration-tests/tests/outbid_money_state.rs`, which drives a real outbid through
    /// the host and asserts that this key finds the row the host actually wrote.
    #[must_use]
    pub fn refund(capture_id: &str, idempotency_key: &str) -> Self {
        Self {
            entry_kind: "money.refund_committed",
            reference: format!(
                "{}:{capture_id}:{idempotency_key}",
                crate::MANIFEST.id.as_str()
            ),
        }
    }

    /// `{entry_kind}|{plugin}:{reference}` — the primary key of `ever_now_rail_call`.
    #[must_use]
    pub fn movement_key(&self) -> String {
        format!("{}|{}", self.entry_kind, self.reference)
    }
}
/// The standing leader of an open auction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
    /// The leading bidder's account.
    pub bidder: String,
    /// The bid itself.
    pub amount: Money,
    /// What was held or captured for it (bid + buyer fee).
    pub charged: Money,
    /// The rail-side reference for the hold or capture, used to release or refund on outbid.
    pub money_ref: String,
    /// When the bid landed — the soft-close input.
    pub placed_at: OffsetDateTime,
}

/// An open auction, as the engine sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenAuction {
    /// Round identity (a ULID string).
    pub id: String,
    /// The seller's account.
    pub seller: String,
    /// The slot length being sold.
    pub block: Duration,
    /// The floor in force for this round (the ratchet's current value, D9).
    pub floor: Money,
    /// The close as currently scheduled (moves under soft close).
    pub scheduled_close: OffsetDateTime,
    /// The disclosed hard cap: original close + `E_max`. The auction never outlives this (US4).
    pub hard_cap: OffsetDateTime,
    /// The leader, if any bid stands.
    pub leader: Option<Standing>,
    /// "Paid after work" (D40, spec 005): the close captures, and the settle waits for release.
    pub escrow: bool,
    /// When the sold slot could start at the earliest: the tail of the seller's queue —
    /// `max(previous slot end, auction close)` — before lead time is added (US0 term 2).
    pub queue_until: OffsetDateTime,
    /// The seller's "start after" offset, already capped at one block duration (D36).
    pub lead_offset: Duration,
    /// Whether `queue_until` is an operator window's start rather than the queue (spec 034 FR-039):
    /// set by the service, which computed the start before the engine ran. It changes nothing the
    /// engine decides — only what the sale event says the start is (`starts_kind`, FR-043).
    pub operator_start: bool,
}

/// An idle seller able to sell by buy-now (US1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdleListing {
    /// The seller's account.
    pub seller: String,
    /// The slot length on offer.
    pub block: Duration,
    /// The floor: initial rate × block, ratcheted by later sales (D9).
    pub floor: Money,
    /// Whether the seller has paused time sales (D43): no auction opens, buy-now unavailable.
    pub paused: bool,
    /// "Paid after work" (D40, spec 005): the sale captures, and the settle waits for release.
    pub escrow: bool,
    /// Queue tail — when the seller's last sold slot ends (or `now` if none).
    pub queue_until: OffsetDateTime,
    /// "Start after" offset, capped at one block (D36).
    pub lead_offset: Duration,
    /// As [`OpenAuction::operator_start`].
    pub operator_start: bool,
}

/// A bid, as submitted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BidRequest {
    /// Who bids.
    pub bidder: String,
    /// How much (the bid — fees are computed on top, D32).
    pub amount: Money,
    /// The caller's idempotency key (FR-4). Every money effect derives its key from this.
    pub idempotency_key: String,
    /// The rail's identifier of a payment the bidder's OWN checkout already placed — held (the
    /// hold lane) or captured (the capture lane and buy-now). The money effect carries it so the
    /// worker adopts that payment instead of authorising a second one off-session. `None` is the
    /// direct lane, where the worker charges a saved instrument.
    pub rail_hold: Option<String>,
    /// The buyer fee quoted at checkout and frozen there (D115, FR-004): the engine charges
    /// exactly this on top of the bid. `None` is the direct lane and every caller with no quote,
    /// charged as a buyer with no purchases yet this month.
    pub buyer_fee: Option<Money>,
}

/// The concrete slot datetime commitment (US0, D36).
///
/// Every purchase surface carries it; an absent datetime is the failure this story exists to
/// prevent, and the API layer's control test proves the field cannot be omitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct SlotCommitment {
    /// When the bought slot starts.
    #[serde(with = "time::serde::rfc3339")]
    pub start: OffsetDateTime,
    /// When it ends.
    #[serde(with = "time::serde::rfc3339")]
    pub end: OffsetDateTime,
}

/// Computes the commitment across all three terms of the wait: auction close, the queue of slots
/// already sold, and lead time (US0 scenario 2 — the queue is usually the larger term).
#[must_use]
pub fn slot_commitment(
    close: OffsetDateTime,
    queue_until: OffsetDateTime,
    lead_offset: Duration,
    block: Duration,
) -> SlotCommitment {
    let start = core::cmp::max(close, queue_until) + lead_offset;
    SlotCommitment {
        start,
        end: start + block,
    }
}

/// What the engine decided about a bid.
#[derive(Debug, Clone)]
pub enum BidOutcome {
    /// Immediate win by buy-now on an idle seller (US1).
    Won {
        /// The commitment shown to and now owed to the buyer.
        slot: SlotCommitment,
        /// What the buyer is charged (bid + buyer fee).
        charged: Money,
        /// The capture's ledger/rail reference — what a deferred settle or a refund names.
        capture_ref: String,
        /// When the escrow window closes and silence releases (spec 005). `None` = settled now.
        release_at: Option<OffsetDateTime>,
    },
    /// The bid now leads an open auction (US2), possibly extending the close (US4).
    Leading {
        /// The commitment as currently computed (it can improve if the close extends).
        slot: SlotCommitment,
        /// What is held or captured for the bid.
        charged: Money,
        /// The close after this bid — moved if the bid landed inside the quiet period.
        scheduled_close: OffsetDateTime,
        /// The rail-side reference of the hold or capture securing this bid — what an outbid
        /// later releases or refunds. Derived from the idempotency key so a retry cannot mint
        /// a second one.
        money_ref: String,
        /// Where the money of the leader this bid displaced went, if it displaced one. Stored on
        /// the displaced bid so its own bidder's dashboard can state the money's position from a
        /// rail fact rather than from the lane.
        displaced: Option<DisplacedMoney>,
    },
    /// Rejected — below floor, below increment, a tie, or the seller is unavailable. The effects
    /// are empty by construction (US1 scenario 2: no partial state).
    Rejected {
        /// Why, in words shown to the bidder.
        reason: String,
    },
}

/// A decision: the effects to apply and the outcome to report.
///
/// The engine returns both; the host applies the former and the API serialises the latter. When
/// the outcome is [`BidOutcome::Rejected`], `effects` is empty — asserted by a control test,
/// because a rejection that half-happens is the worst available outcome.
#[derive(Debug, Clone)]
pub struct Decision {
    /// What the host must apply, in order.
    pub effects: Effects,
    /// What happened, for the caller.
    pub outcome: BidOutcome,
}

/// A money reference derived from a key the CALLER chose, kept in its own namespace.
///
/// The host already qualifies references by plugin, which stops two plugins colliding. This stops
/// a caller colliding with THIS plugin's own system keys, which is a different hole: the close
/// derives its money from `close:{auction_id}` (`service::close_due`), auction ids are published on
/// `SLOT_WON`, and a bidder's idempotency key is unvalidated free text — so without the namespace a
/// bid keyed `close:{that id}` would mint exactly the close's reference. With the fingerprint
/// check that is not silent money reuse but something worse: the colliding reference refuses, and
/// since the worker closes an auction and applies its effects in ONE transaction, the close would
/// abort on every retry. A stranger could wedge a seller's auction shut
/// for good by choosing a string.
///
/// Everything a caller supplies lives under `bid:`; nothing the system mints does. The two spaces
/// cannot meet, whatever the caller types.
fn caller_key(idempotency_key: &str, purpose: &str) -> String {
    format!("bid:{idempotency_key}:{purpose}")
}

/// The caller's idempotency key a standing bid's money reference was minted from — the inverse of
/// [`caller_key`] for the two references a bid stands on (`hold`, `capture`) — or `None` for any
/// other reference, including every one the system mints (spec 033).
///
/// The close sells to the round's leader long after the request that placed the bid has gone, and
/// what the request carried beside its money — a checkout's engagement `ref` — is filed under the
/// request's key. This is how the close finds that key again from the round it is closing. A key
/// may itself contain `:`, so the purpose is the LAST segment.
#[must_use]
pub fn bid_key_of(money_ref: &str) -> Option<&str> {
    let (key, purpose) = money_ref.strip_prefix("bid:")?.rsplit_once(':')?;
    (matches!(purpose, "hold" | "capture") && !key.is_empty()).then_some(key)
}

/// The event type published when a slot is won.
pub const SLOT_WON: &str = "time.slot_won";
/// The event type published when a new leader stands.
pub const BID_LEADING: &str = "auction.bid_leading";
/// The event type published when a bid inside the quiet period MOVES the close (US4 soft close).
///
/// Separate from [`BID_LEADING`], which already carries the new `scheduled_close` on every bid.
/// That is the same number and a different fact: a bid usually leaves the deadline where it was,
/// and "the auction was extended" is the rarer thing a countdown has to react to. An integrator
/// reading only the leading event cannot tell the two apart without remembering the previous close
/// and comparing — which is state we can spare them, and which they would get wrong the first time
/// they missed a delivery.
pub const AUCTION_EXTENDED: &str = "auction.extended";
/// The event type published when an auction opens.
pub const AUCTION_OPENED: &str = "auction.opened";
/// The event type published when an auction closes with no bids.
pub const AUCTION_LAPSED: &str = "auction.lapsed";
/// The job kind that closes an auction at its scheduled close.
pub const CLOSE_JOB: &str = "auction.close";
/// The job kind that releases a pending escrow when its window elapses (silence accepts, D40.1).
pub const RELEASE_JOB: &str = "escrow.release";
/// The job kind that moves a settled sale's net to the seller's position on the rail (D77),
/// scheduled for the refusal window's close and run only once the tier's guard has passed
/// (D92: no release may happen before the refusal window closes at any tier).
pub const TRANSFER_JOB: &str = "payout.transfer";
/// The event type published when escrowed money is released to the seller.
pub const ESCROW_RELEASED: &str = "escrow.released";
/// The event type published when a buyer refuses release.
pub const ESCROW_DISPUTED: &str = "escrow.disputed";
/// The event type published when a dispute is resolved either way.
pub const ESCROW_RESOLVED: &str = "escrow.resolved";
/// The job kind that announces a purchased block has ENDED.
///
/// Due at `slot.end` itself, which is the one instant nothing was scheduled for. Every other
/// post-sale job in this engine is due at the window's CLOSE — `escrow.release` and
/// `payout.transfer` both at `slot.end + release_window(block)` — so the moment the buyer's right
/// to refuse OPENS had no clock on it at all.
pub const ENDED_JOB: &str = "slot.ended";
/// The event type published when a purchased block's time has passed (catalogue N10).
pub const SLOT_ENDED: &str = "time.slot_ended";
/// The job kind that announces a purchased block has STARTED (spec 033 FR-012).
///
/// Due at `slot.start`, beside [`ENDED_JOB`] at `slot.end`, and addressed the same way — by the
/// capture reference, the sale's identity — so a replayed purchase schedules the same job.
pub const STARTED_JOB: &str = "slot.started";
/// The event type published when a purchased block's time begins (spec 033 FR-012).
///
/// The fact an operator of the seller's time acts on — Ever Ops starts the agent's session on it —
/// and so it is published on the seller's own topic only. Never for a block cancelled before its
/// start: the job reads the gate in its own transaction ([`crate::service::started_due`]).
pub const SLOT_STARTED: &str = "time.slot_started";
/// The `schema_version` every sale-lifecycle event of this plugin carries (spec 033 FR-002).
///
/// Version 2 is a strict superset of what these events published before the field existed — every
/// earlier field is kept with its meaning — so a consumer written against the bare shape reads a
/// version 2 body unchanged. A removal or a change of meaning is a version 3, published beside this
/// one, never an edit of it.
pub const SALE_SCHEMA_VERSION: u32 = 2;
/// The `schema_version` of the market events whose shape this feature did not change
/// (`auction.bid_leading`, `auction.extended`, `auction.lapsed`) and of `time.slot_started`, which
/// is new.
pub const MARKET_SCHEMA_VERSION: u32 = 1;
/// The event type published when the buyer cancels a purchased block before it starts.
///
/// Named for the SLOT and not for the escrow gate, unlike its neighbours: the other three are
/// outcomes of the release gate — states a sale reaches after the time has happened. This one is
/// the sale ceasing to exist before any time did, which is a fact about the block rather than
/// about an escrow, and the seller reading it is being told their hour is free again rather than
/// being told how a held payment resolved.
pub const SLOT_CANCELLED: &str = "time.slot_cancelled";
/// The event type published when a sale's settlement window opens its contact exchange (D86).
///
/// Named for the fact and not for the mail: the exchange is a state the sale enters, and the two
/// mails it produces are one consumer of it. The dashboard reads the same state from the slot.
pub const CONTACT_EXCHANGE_READY: &str = "slot.contact_exchange_ready";

/// The `ever_now_rail_call` movement key of the capture that settles a sale.
///
/// The composition — `{entry_kind}|{plugin}:{reference}`, with `money.captured`'s reference being
/// the capture's idempotency key — is the host's, restated here for the same reason
/// [`DisplacedMoney`] restates the refund's: this crate sits below `ever-now-plugin-host` and
/// cannot import it. `crates/integration-tests` drives a real capture through the host and
/// asserts this key finds the row.
///
/// Called with an empty `capture_ref` it yields the PREFIX, which is what the settlement pass
/// concatenates in SQL.
#[must_use]
pub fn capture_movement_key(capture_ref: &str) -> String {
    format!(
        "money.captured|{}:{capture_ref}",
        crate::MANIFEST.id.as_str()
    )
}

/// Whether a buyer's refusal inside the window performs D76's unattended, immediate, full refund.
///
/// **FALSE, and deliberately so.** D76 rules that a refusal auto-refunds the whole charge with no
/// staff in the loop; that refund is not built (`docs/architecture/ledger-and-money-path.md`,
/// "Checkout and refusal"). What `service::dispute_release` does
/// is stop the seller being paid and record the refusal.
///
/// It is a constant rather than a comment because the CHECKOUT tells the buyer, before they pay,
/// what a refusal will produce (`ever_now_checkout::disclosures`). A promise and a mechanism that
/// can drift apart will: this is the one symbol both of them read, so the day the refund lands,
/// flipping it changes the sentence the buyer is shown in the same commit.
pub const REFUSAL_REFUND_IS_AUTOMATIC: bool = false;

/// The release window for a block (spec 005): how long after the slot ends a buyer has before
/// silence releases. D25's settlement-window scaling, applied as an engineering default —
/// configuration in shape, like every other parameter here (FR-5).
#[must_use]
pub fn release_window(block: Duration) -> Duration {
    if block < Duration::hours(8) {
        Duration::hours(2)
    } else {
        Duration::hours(24)
    }
}

/// The release question, server-authored so no surface can drift from it (D40):
/// *"Did `{handle}` give you the time you bought?"* — did this HAPPEN, never "was this good".
#[must_use]
pub fn release_question(handle: &str) -> String {
    format!("Did {handle} give you the time you bought?")
}

/// Decides a buy-now bid against an idle seller (US1).
///
/// # Errors
/// [`EverNowError::Money`] on arithmetic overflow — never on a merely losing bid, which is a
/// [`BidOutcome::Rejected`], not an error.
pub fn decide_buy_now(
    listing: &IdleListing,
    bid: &BidRequest,
    now: OffsetDateTime,
    policy: &AuctionPolicy,
) -> Result<Decision> {
    if listing.paused {
        return Ok(reject("the seller is not selling right now"));
    }
    if bid.amount.currency() != listing.floor.currency() {
        return Ok(reject("bid currency does not match the listing"));
    }
    if bid.amount.checked_cmp(listing.floor)? == core::cmp::Ordering::Less {
        return Ok(reject(format!(
            "below the floor of {}",
            listing.floor.to_decimal()
        )));
    }

    let charged = policy.charged_for_request(bid)?;
    let slot = slot_commitment(now, listing.queue_until, listing.lead_offset, listing.block);

    // Buy-now takes the money at once: capture — and, unless the seller sells "paid after work"
    // (D40, spec 005), settle in the same application; escrow defers the settle to the release
    // gate and schedules the silence-releases job. The next auction opens for the slot after
    // this one and closes when this slot ends; that is deferred work because it
    // needs a row the store creates, so it rides a job.
    let capture_key = caller_key(&bid.idempotency_key, "capture");
    let mut effects = Effects::none().money(MoneyCommand::Capture {
        hold_id: None,
        payer: bid.bidder.clone(),
        amount: charged,
        idempotency_key: capture_key.clone(),
        // A checkout that pre-authorised or already captured the buy-now is captured-or-adopted
        // by reference; a direct buy-now charges the saved instrument.
        rail_ref: bid.rail_hold.clone(),
    });
    let release_at = if listing.escrow {
        Some(slot.end + release_window(listing.block))
    } else {
        effects = effects
            .money(MoneyCommand::Settle {
                capture_id: capture_key.clone(),
                payer: bid.bidder.clone(),
                payee: listing.seller.clone(),
                bid: bid.amount,
                charged,
                idempotency_key: caller_key(&bid.idempotency_key, "settle"),
            })
            // Settled at sale, but transferred only once the buyer's refusal window has closed
            // (D92); the guard the seller's tier adds on top is the transfer job's to apply.
            .job(transfer_job(
                &listing.seller,
                &capture_key,
                slot.end + release_window(listing.block),
            ));
        None
    };
    effects = effects
        .event(PendingEvent::new(
            format!("seller/{}", listing.seller),
            SLOT_WON,
            slot_won_data(&SoldFacts {
                // The sale's identity, and the notification fan-out's dedupe key (019 FR-004).
                //
                // It is REQUIRED, and its absence here was silent. The buy-now lane published
                // this event with no stable identifier for the sale, and the fan-out keys on
                // one — so every buy-now sale mailed NOBODY: no "you won" to the buyer, no
                // "you sold" to the seller, no error, because a missing key reads as "no fact
                // I can dedupe" and the arm returns empty. The auction-close site below always
                // had one, so the lane that was broken was exactly the lane no test covered.
                //
                // The capture reference is the right identity: it derives from the bidder's
                // idempotency key, so a replayed buy-now is the SAME sale — which is precisely
                // the property FR-004's tuple needs from a source key.
                sale: &capture_key,
                auction: None,
                seller: &listing.seller,
                buyer: &bid.bidder,
                amount: bid.amount,
                charged,
                escrow: listing.escrow,
                slot,
                sale_type: "buy_now",
                // FR-043 (spec 034): what decided the committed start.
                starts_kind: if listing.operator_start {
                    "operator_slot"
                } else {
                    "queue"
                },
            }),
        ))
        .job(JobSpec::at(
            CLOSE_JOB,
            serde_json::json!({ "seller": listing.seller }),
            slot.end,
        ));
    // …and the block's own end is announced then too, on BOTH lanes. The buyer's right to refuse
    // exists whether or not the sale was escrowed (D92), so the mail that opens it does as well.
    // Its start is announced the same way, for whoever operates the seller's time.
    effects = effects
        .job(started_job(&capture_key, slot.start))
        .job(ended_job(&capture_key, slot.end));
    if let Some(due) = release_at {
        effects = effects.job(JobSpec::at(
            RELEASE_JOB,
            serde_json::json!({ "seller": listing.seller, "capture_ref": capture_key }),
            due,
        ));
    }

    Ok(Decision {
        effects,
        outcome: BidOutcome::Won {
            slot,
            charged,
            capture_ref: capture_key,
            release_at,
        },
    })
}

/// A fixed-price listing's terms at the instant a purchase is decided (spec 037), computed by the
/// service under the listing lock: the lane's start is already chosen (FR-016), because which lane
/// and which operator window is storage the pure core does not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PurchaseTerms {
    /// The seller's account.
    pub seller: String,
    /// Whether the seller has paused time sales (D43): no purchase.
    pub paused: bool,
    /// "Paid after work" (D40): the sale captures, and the settle waits for release.
    pub escrow: bool,
    /// When the bought time starts: the lane's tail plus the lead, or the first free operator
    /// window at or after it (FR-016, D36).
    pub start: OffsetDateTime,
    /// Whether `start` is an operator window's (spec 034 FR-043).
    pub operator_start: bool,
    /// How a team's list price is meant, for the sale event (FR-013).
    pub billing_mode: Option<crate::fixed::BillingMode>,
    /// The pool the sale becomes, on a listing paid out as its hours are used (spec 039; D123).
    /// `None` is a block: settled whole, as below.
    pub pool: Option<crate::pool::Terms>,
}

/// A purchase of one offer, as the service hands it to [`decide_purchase`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PurchaseRequest {
    /// Who buys.
    pub buyer: String,
    /// The offer, priced — from the listing as it stands (the direct lane) or from the quote the
    /// checkout froze (FR-010), which is charged exactly even if the seller has edited since.
    pub offer: crate::fixed::PricedOffer,
    /// The caller's idempotency key (FR-015). Every money effect derives its key from this.
    pub idempotency_key: String,
    /// The rail's identifier of a payment the buyer's own checkout already placed, adopted rather
    /// than charged twice. `None` is the direct lane: the saved instrument.
    pub rail_hold: Option<String>,
    /// The buyer fee quoted and frozen at checkout (D115, FR-009); `None` on the direct lane,
    /// charged as a buyer with no purchases yet this month — as a direct buy-now is.
    pub buyer_fee: Option<Money>,
}

/// A money reference derived from a purchase's caller key — its own namespace beside
/// [`caller_key`]'s, for the reason that function gives: nothing a caller types can mint a key the
/// system mints (`close:{auction}`), and a purchase's ledger lines say what they were.
fn purchase_key(idempotency_key: &str, purpose: &str) -> String {
    format!("purchase:{idempotency_key}:{purpose}")
}

/// The caller's idempotency key a fixed-price sale's capture was minted from — the inverse of
/// [`purchase_key`], as [`bid_key_of`] is [`caller_key`]'s.
#[must_use]
pub fn purchase_key_of(money_ref: &str) -> Option<&str> {
    let key = money_ref
        .strip_prefix("purchase:")?
        .strip_suffix(":capture")?;
    (!key.is_empty()).then_some(key)
}

/// Decides a fixed-price purchase (spec 037 FR-013, FR-014): ONE capture of the quoted total and
/// ONE block sale, settled and transferred exactly as a buy-now is (D01, D40, D92) — no new money
/// command. Unlike [`decide_buy_now`] it opens no next round (FR-005) and schedules no close job:
/// a fixed-price listing has no auction to close.
///
/// On a pool listing (D123) the capture is the same and nothing is settled here: usage reports do it
/// part by part, and the pool's expiry does the rest. The slot then runs to the last day the hours can
/// be used.
///
/// # Errors
/// [`EverNowError::Money`] on arithmetic overflow or a frozen fee outside the schedule — never on a
/// refusal, which is a [`BidOutcome::Rejected`] with no effects.
pub fn decide_purchase(
    terms: &PurchaseTerms,
    request: &PurchaseRequest,
    policy: &AuctionPolicy,
) -> Result<Decision> {
    if terms.paused {
        return Ok(reject("the seller is not selling right now"));
    }
    let price = request.offer.price;
    // D55 binds the SALE: a listing write refuses an offer under the minimum, so one reaching here
    // was frozen under a minimum since raised. Refused rather than sold under it.
    let minimum = crate::floor::minimum_sale();
    if crate::floor::below_minimum_sale(price.minor(), minimum) {
        return Ok(reject(crate::fixed::below_minimum_sentence(minimum)));
    }
    let charged = policy.charged_with(price, request.buyer_fee)?;
    let length = request.offer.length;
    let valid_for = terms
        .pool
        .as_ref()
        .map_or(length, |pool| Duration::days(i64::from(pool.validity_days)));
    let slot = SlotCommitment {
        start: terms.start,
        end: terms.start + valid_for,
    };

    let capture_key = purchase_key(&request.idempotency_key, "capture");
    let mut effects = Effects::none().money(MoneyCommand::Capture {
        hold_id: None,
        payer: request.buyer.clone(),
        amount: charged,
        idempotency_key: capture_key.clone(),
        rail_ref: request.rail_hold.clone(),
    });
    // The refusal window is sized by what was bought: ten hours is a day-sized block (D79).
    let window_close = slot.end + release_window(length);
    let release_at = if terms.pool.is_some() {
        None
    } else if terms.escrow {
        Some(window_close)
    } else {
        effects = effects
            .money(MoneyCommand::Settle {
                capture_id: capture_key.clone(),
                payer: request.buyer.clone(),
                payee: terms.seller.clone(),
                bid: price,
                charged,
                idempotency_key: purchase_key(&request.idempotency_key, "settle"),
            })
            .job(transfer_job(&terms.seller, &capture_key, window_close));
        None
    };
    let mut data = slot_won_data(&SoldFacts {
        sale: &capture_key,
        auction: None,
        seller: &terms.seller,
        buyer: &request.buyer,
        amount: price,
        charged,
        escrow: terms.escrow,
        slot,
        sale_type: "buy_now",
        starts_kind: if terms.operator_start {
            "operator_slot"
        } else {
            "queue"
        },
    });
    fixed_price_facts(&mut data, &request.offer, terms.billing_mode);
    if let Some(pool) = &terms.pool {
        pool_facts(&mut data, pool, length, slot.end);
    }
    effects = effects
        .event(PendingEvent::new(
            format!("seller/{}", terms.seller),
            SLOT_WON,
            data,
        ))
        .job(started_job(&capture_key, slot.start))
        .job(ended_job(&capture_key, slot.end));
    if let Some(due) = release_at {
        effects = effects.job(JobSpec::at(
            RELEASE_JOB,
            serde_json::json!({ "seller": terms.seller, "capture_ref": capture_key }),
            due,
        ));
    }
    Ok(Decision {
        effects,
        outcome: BidOutcome::Won {
            slot,
            charged,
            capture_ref: capture_key,
            release_at,
        },
    })
}

/// `time.slot_won` version 2's pool fields (spec 033 FR-005, filled by spec 039 FR-003).
pub(crate) fn pool_facts(
    data: &mut serde_json::Value,
    pool: &crate::pool::Terms,
    length: Duration,
    expires_at: OffsetDateTime,
) {
    data["settlement"] = serde_json::json!("pool");
    data["pool_id"] = serde_json::json!(pool.id);
    data["pool_minutes"] = serde_json::json!(length.whole_minutes());
    data["expires_at"] = serde_json::json!(wire(expires_at));
}

/// `time.slot_won` version 2's fixed-price fields (spec 033 FR-005, filled by spec 037 FR-013):
/// the list price and discount the price came from, the hours bought and the billing mode. An
/// auction sale leaves all four `null`.
fn fixed_price_facts(
    data: &mut serde_json::Value,
    offer: &crate::fixed::PricedOffer,
    billing_mode: Option<crate::fixed::BillingMode>,
) {
    data["price"]["list_price_minor"] = serde_json::json!(offer.list_price.minor());
    data["price"]["discount_bps"] = serde_json::json!(offer.discount_bps);
    data["block_hours"] = block_hours(offer.length);
    data["billing_mode"] = serde_json::json!(billing_mode.map(crate::fixed::BillingMode::token));
}

/// A length in hours as a JSON number: an integer for whole hours, else to four decimals — a
/// duration, not money, carried at the precision a rate is quoted to.
pub(crate) fn block_hours(length: Duration) -> serde_json::Value {
    let minutes = length.whole_minutes();
    if minutes % 60 == 0 {
        return serde_json::json!(minutes / 60);
    }
    let hours = (Decimal::from(minutes) / Decimal::from(60)).round_dp(4);
    hours
        .to_string()
        .parse::<serde_json::Number>()
        .map_or(serde_json::Value::Null, serde_json::Value::Number)
}

/// The money effects that secure a new leader and make the outgoing one whole.
///
/// Order is about failure shape, not time — everything applies in one transaction: if the new
/// hold cannot be recorded nothing else happens and the incumbent still stands. The outgoing
/// leader is made exactly whole (US2.3): the release reverses precisely what was held (or the
/// refund returns precisely what was captured), asserted downstream on the ledger balance,
/// because a release that reverses less has already happened once.
fn bid_money_effects(
    lane: Lane,
    bid: &BidRequest,
    charged: Money,
    outgoing: Option<&Standing>,
) -> (Effects, String, Option<DisplacedMoney>) {
    let mut effects = Effects::none();
    let money_ref = match lane {
        Lane::Hold => {
            let key = caller_key(&bid.idempotency_key, "hold");
            effects = effects.money(MoneyCommand::Hold {
                payer: bid.bidder.clone(),
                amount: charged,
                idempotency_key: key.clone(),
                rail_hold: bid.rail_hold.clone(),
            });
            key
        }
        Lane::Capture => {
            let key = caller_key(&bid.idempotency_key, "capture");
            effects = effects.money(MoneyCommand::Capture {
                hold_id: None,
                payer: bid.bidder.clone(),
                amount: charged,
                idempotency_key: key.clone(),
                rail_ref: bid.rail_hold.clone(),
            });
            key
        }
    };
    let mut displaced = None;
    if let Some(leader) = outgoing {
        displaced = Some(match lane {
            Lane::Hold => {
                effects = effects.money(MoneyCommand::ReleaseHold {
                    hold_id: leader.money_ref.clone(),
                    payer: leader.bidder.clone(),
                    amount: leader.charged,
                });
                DisplacedMoney::release(&leader.money_ref)
            }
            Lane::Capture => {
                let refund_key = caller_key(&bid.idempotency_key, "outbid-refund");
                effects = effects.money(MoneyCommand::Refund {
                    capture_id: leader.money_ref.clone(),
                    payer: leader.bidder.clone(),
                    amount: leader.charged,
                    idempotency_key: refund_key.clone(),
                });
                DisplacedMoney::refund(&leader.money_ref, &refund_key)
            }
        });
    }
    (effects, money_ref, displaced)
}

/// Decides a bid against an open auction (US2 + US4).
///
/// # Errors
/// [`EverNowError::Money`] on arithmetic overflow.
pub fn decide_bid(
    auction: &OpenAuction,
    bid: &BidRequest,
    now: OffsetDateTime,
    soft: SoftClose,
    policy: &AuctionPolicy,
) -> Result<Decision> {
    if now >= auction.scheduled_close {
        return Ok(reject("the auction has closed"));
    }
    if bid.amount.currency() != auction.floor.currency() {
        return Ok(reject("bid currency does not match the auction"));
    }
    if bid.amount.checked_cmp(auction.floor)? == core::cmp::Ordering::Less {
        return Ok(reject(format!(
            "below the floor of {}",
            auction.floor.to_decimal()
        )));
    }

    if let Some(leader) = &auction.leader {
        // A tie does not displace the incumbent: the earlier bid was committed first (US2.2).
        let minimum = policy.minimum_to_displace(leader.amount)?;
        if bid.amount.checked_cmp(minimum)? == core::cmp::Ordering::Less {
            return Ok(reject(format!(
                "a bid must reach {} to displace the current leader",
                minimum.to_decimal()
            )));
        }
    }

    let charged = policy.charged_for_request(bid)?;
    let lane = Lane::for_duration(auction.block);

    // Soft close (US4): a bid inside the quiet period moves the close to bid + Q, capped at the
    // disclosed hard cap. The next slot slides with the actual close — slots anchor to the close,
    // never to a calendar boundary (US4.3), which `slot_commitment` encodes by taking the close
    // as an input.
    let scheduled_close = if auction.scheduled_close - now < soft.quiet_period {
        core::cmp::min(now + soft.quiet_period, auction.hard_cap)
    } else {
        auction.scheduled_close
    };
    // Whether the deadline actually MOVED, which is not the same as "a bid landed in the quiet
    // period": at the hard cap the clamp above returns the close unchanged, and announcing an
    // extension that did not happen would have a countdown jump and settle back on every bid in
    // the last minutes of an auction — exactly when somebody is watching it.
    let extended = scheduled_close != auction.scheduled_close;

    let (mut effects, money_ref, displaced) =
        bid_money_effects(lane, bid, charged, auction.leader.as_ref());

    let slot = slot_commitment(
        scheduled_close,
        auction.queue_until,
        auction.lead_offset,
        auction.block,
    );
    // The page patches its displayed minimum from this event; the increment is server
    // configuration (D72 2.7), so without the number here the client cannot compute it.
    let minimum_next = policy.minimum_to_displace(bid.amount)?;
    if extended {
        // On the seller's own topic, like every other fact about their market — so it reaches
        // their page, their subscribers and their webhook by the same route as the rest.
        effects = effects.event(PendingEvent::new(
            format!("seller/{}", auction.seller),
            AUCTION_EXTENDED,
            serde_json::json!({
                "schema_version": MARKET_SCHEMA_VERSION,
                "auction": auction.id,
                "seller": auction.seller,
                // Both ends, because "it moved" is only actionable beside what it moved FROM: a
                // client that missed a delivery can tell whether its own deadline is the old one.
                "previous_close": wire(auction.scheduled_close),
                "scheduled_close": wire(scheduled_close),
                // The ceiling this can never pass, disclosed rather than discovered: an integrator
                // watching a bidding war needs to know extensions END.
                "hard_cap": wire(auction.hard_cap),
            }),
        ));
    }
    effects = effects.event(PendingEvent::new(
        format!("seller/{}", auction.seller),
        BID_LEADING,
        serde_json::json!({
            "schema_version": MARKET_SCHEMA_VERSION,
            "auction": auction.id,
            "seller": auction.seller,
            "amount_minor": bid.amount.minor(),
            "minimum_next_bid_minor": minimum_next.minor(),
            "currency": bid.amount.currency().code(),
            "scheduled_close": wire(scheduled_close),
            "slot": { "start": wire(slot.start), "end": wire(slot.end) },
            // Who this bid pushed out, for the notification fan-out (D13): the displaced
            // party is the one person this event is ABOUT who cannot see it happen — they
            // are no longer on the page. Additive; the live patcher reads only what it knows.
            //
            // `charged_minor` and `movement_key` are what the outbid mail needs and what the
            // event did not carry: `amount_minor` is the BID, while the money that comes back is
            // the CHARGE (bid + buyer fee), and `movement_key` is the `ever_now_rail_call` row whose
            // state says whether it has come back yet. Neither reaches a public subscriber —
            // `PublicProjection::ever_now_defaults` allowlists `displaced.amount_minor` and nothing
            // else under `displaced`, so a field added here is dropped at the hub by default.
            "displaced": auction.leader.as_ref().zip(displaced.as_ref()).map(
                |(leader, money)| serde_json::json!({
                    "bidder": leader.bidder,
                    "amount_minor": leader.amount.minor(),
                    "charged_minor": leader.charged.minor(),
                    "movement_key": money.movement_key(),
                }),
            ),
        }),
    ));
    if scheduled_close != auction.scheduled_close {
        // The close moved: the job that fires it must move too. Jobs are keyed by round in the
        // store; re-enqueueing at the new close is idempotent there.
        effects = effects.job(JobSpec::at(
            CLOSE_JOB,
            serde_json::json!({ "seller": auction.seller, "auction": auction.id }),
            scheduled_close,
        ));
    }

    Ok(Decision {
        effects,
        outcome: BidOutcome::Leading {
            slot,
            charged,
            scheduled_close,
            money_ref,
            displaced,
        },
    })
}

/// What closing an auction decided (US3).
#[derive(Debug, Clone)]
pub enum CloseOutcome {
    /// A winner: captured (if held), settled — or escrowed (spec 005) — slot committed, floor
    /// ratcheted (D9).
    Settled {
        /// Who won.
        winner: String,
        /// The winning bid — the next round's floor (D9).
        winning_bid: Money,
        /// What the winner was charged (bid + buyer fee) — stored for the deferred settle.
        charged: Money,
        /// The slot now owed.
        slot: SlotCommitment,
        /// The capture's reference — what a deferred settle or a refund names.
        capture_ref: String,
        /// When silence releases (spec 005). `None` = settled at close.
        release_at: Option<OffsetDateTime>,
    },
    /// No bids: the seller returns to idle and buy-now reopens at the floor. No money moves.
    Lapsed,
    /// The close is not due yet — the caller raced a soft-close extension. Nothing happens.
    NotDue {
        /// When it actually closes.
        scheduled_close: OffsetDateTime,
    },
}

/// Decides an auction close (US3).
///
/// # Errors
/// [`EverNowError::Money`] on arithmetic overflow.
pub fn decide_close(
    auction: &OpenAuction,
    now: OffsetDateTime,
    lane: Lane,
    close_key: &str,
) -> Result<CloseDecision> {
    if now < auction.scheduled_close {
        return Ok(CloseDecision {
            effects: Effects::none(),
            outcome: CloseOutcome::NotDue {
                scheduled_close: auction.scheduled_close,
            },
        });
    }

    let Some(leader) = &auction.leader else {
        // No bids: idle again, buy-now available, no money (US3.3).
        return Ok(CloseDecision {
            effects: Effects::none().event(PendingEvent::new(
                format!("seller/{}", auction.seller),
                AUCTION_LAPSED,
                serde_json::json!({
                    "schema_version": MARKET_SCHEMA_VERSION,
                    "auction": auction.id,
                    "seller": auction.seller,
                }),
            )),
            outcome: CloseOutcome::Lapsed,
        });
    };

    // The slot anchors to the ACTUAL close (US3.1) — `now` is at or past the scheduled close.
    let slot = slot_commitment(
        auction.scheduled_close,
        auction.queue_until,
        auction.lead_offset,
        auction.block,
    );

    let mut effects = Effects::none();
    let capture_id = match lane {
        Lane::Hold => {
            let capture_key = format!("{close_key}:capture");
            effects = effects.money(MoneyCommand::Capture {
                hold_id: Some(leader.money_ref.clone()),
                payer: leader.bidder.clone(),
                amount: leader.charged,
                idempotency_key: capture_key.clone(),
                rail_ref: None,
            });
            capture_key
        }
        // Capture lane: the leader's money was captured when the bid led; settle against it.
        Lane::Capture => leader.money_ref.clone(),
    };
    // Escrow (D40, spec 005) defers the settle to the release gate; otherwise settle at close.
    let release_at = if auction.escrow {
        Some(slot.end + release_window(auction.block))
    } else {
        effects = effects
            .money(MoneyCommand::Settle {
                capture_id: capture_id.clone(),
                payer: leader.bidder.clone(),
                payee: auction.seller.clone(),
                bid: leader.amount,
                charged: leader.charged,
                idempotency_key: format!("{close_key}:settle"),
            })
            // A non-escrow sale is settled now and transferred at the refusal window's close
            // (D92) — the seller of a plain listing was never paid at all before this job.
            .job(transfer_job(
                &auction.seller,
                &capture_id,
                slot.end + release_window(auction.block),
            ));
        None
    };
    effects = effects
        .event(close_sale_event(auction, leader, &capture_id, slot))
        // The auction for the next slot closes when this slot ends.
        .job(JobSpec::at(
            CLOSE_JOB,
            serde_json::json!({ "seller": auction.seller }),
            slot.end,
        ));
    // As on the buy-now lane: the end of the block is a fact both parties are owed, on either
    // money lane, and its start is one whoever operates the seller's time is owed.
    effects = effects
        .job(started_job(&capture_id, slot.start))
        .job(ended_job(&capture_id, slot.end));
    if let Some(due) = release_at {
        effects = effects.job(JobSpec::at(
            RELEASE_JOB,
            serde_json::json!({ "seller": auction.seller, "capture_ref": capture_id }),
            due,
        ));
    }

    Ok(CloseDecision {
        effects,
        outcome: CloseOutcome::Settled {
            winner: leader.bidder.clone(),
            winning_bid: leader.amount,
            charged: leader.charged,
            slot,
            capture_ref: capture_id,
            release_at,
        },
    })
}

/// A close decision: effects plus the close outcome.
#[derive(Debug, Clone)]
pub struct CloseDecision {
    /// What the host must apply.
    pub effects: Effects,
    /// What happened.
    pub outcome: CloseOutcome,
}

/// A pending escrow, as the release gate sees it (spec 005).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingRelease {
    /// The sold slot.
    pub slot_id: String,
    /// The seller owed on release.
    pub seller: String,
    /// The buyer who holds the gate.
    pub buyer: String,
    /// The winning bid — what the fees are computed from.
    pub amount: Money,
    /// What the buyer was charged (bid + buyer fee).
    pub charged: Money,
    /// The capture the deferred settle or the refund names.
    pub capture_ref: String,
    /// When the sold block starts.
    pub start_at: OffsetDateTime,
    /// When it ends.
    pub end_at: OffsetDateTime,
}

impl PendingRelease {
    /// The sold block as the events about it carry it. A mail names the block by this: the slot's id
    /// says nothing to the two people it is about.
    pub(crate) fn window(&self) -> serde_json::Value {
        serde_json::json!({ "start": wire(self.start_at), "end": wire(self.end_at) })
    }
}

/// The transfer job for one sale, due no earlier than the refusal window's close.
///
/// The payload names the capture (which finds the slot) and the seller; the handler re-derives
/// the window from the slot and adds the seller's tier guard, because the tier is the wallet
/// plugin's fact and a sibling plugin may not read it from here.
/// The job that announces a block's end, due at the end itself.
///
/// Addressed by capture reference, like the release and transfer jobs: it is the sale's identity,
/// it survives a replayed purchase as the SAME sale, and it is what the notification fan-out
/// dedupes on. A payload naming the slot id would need a second lookup to find the same row.
pub(crate) fn ended_job(capture_ref: &str, ends: OffsetDateTime) -> JobSpec {
    JobSpec::at(
        ENDED_JOB,
        serde_json::json!({ "capture_ref": capture_ref }),
        ends,
    )
}

/// `time.slot_won` for a sale an auction close made.
fn close_sale_event(
    auction: &OpenAuction,
    leader: &Standing,
    capture: &str,
    slot: SlotCommitment,
) -> PendingEvent {
    PendingEvent::new(
        format!("seller/{}", auction.seller),
        SLOT_WON,
        slot_won_data(&SoldFacts {
            // The same sale identity the buy-now site publishes, from this lane's own capture.
            // "auction" stays beside it: the round is a different fact with its own readers, and
            // removing it would break them for no gain.
            sale: capture,
            auction: Some(&auction.id),
            seller: &auction.seller,
            buyer: &leader.bidder,
            amount: leader.amount,
            charged: leader.charged,
            escrow: auction.escrow,
            slot,
            sale_type: "auction",
            starts_kind: if auction.operator_start {
                "operator_slot"
            } else {
                "auction_slot"
            },
        }),
    )
}

/// The job that announces a block's start, due at the start itself — [`ended_job`]'s twin.
pub(crate) fn started_job(capture_ref: &str, starts: OffsetDateTime) -> JobSpec {
    JobSpec::at(
        STARTED_JOB,
        serde_json::json!({ "capture_ref": capture_ref }),
        starts,
    )
}

/// One sale, as [`slot_won_data`] publishes it — grouped because half of these are money and two
/// transposed amounts would still compile.
pub(crate) struct SoldFacts<'a> {
    pub(crate) sale: &'a str,
    pub(crate) auction: Option<&'a str>,
    pub(crate) seller: &'a str,
    pub(crate) buyer: &'a str,
    pub(crate) amount: Money,
    pub(crate) charged: Money,
    pub(crate) escrow: bool,
    pub(crate) slot: SlotCommitment,
    pub(crate) sale_type: &'static str,
    pub(crate) starts_kind: &'static str,
}

/// The `time.slot_won` payload this plugin owns, schema version 2 (spec 033 FR-005).
///
/// # What is not here, and who adds it
///
/// `slot_id` is minted by the service after this function has run (`store::new_slot_id`), and the
/// service stamps it on. The seller's kind, team, operator link and workspace are facts of OTHER
/// plugins' tables, which this one may not read: the composition root adds them
/// in the same transaction, before the host applies these effects
/// (`ever_now_checkout::sale_facts::compose`). A path that skipped that step would publish a row
/// missing required fields, which is what the schema test over real rows is there to catch.
///
/// # What is never here
///
/// The buyer's e-mail, name or company (D86): the contact is disclosed when the capture succeeds,
/// on `slot.contact_exchange_ready`, and read back from the workspace API — never written into an
/// outbox row that `/v1/events` replays for as long as rows are kept. Nor the buyer's HANDLE: the
/// seller's own console shows it only inside the contact, after the exchange, so `buyer_handle` is
/// `null` here always and the exchange event carries it (spec 033). And no rail
/// id (D30).
///
/// # The nulls
///
/// `seller_fee_minor` and `net_minor` are fixed at each settlement by its month (D115), which on the
/// escrow lane has not happened yet and on the other lane is booked by the ledger after this payload
/// is composed — so both are `null` at sale on both lanes, and the settlement and payout lines carry
/// them. The rest are fields whose owners are not built yet: present and `null`,
/// so a consumer can write its handler against the whole shape today.
pub(crate) fn slot_won_data(facts: &SoldFacts<'_>) -> serde_json::Value {
    let mut data = serde_json::json!({
        "schema_version": SALE_SCHEMA_VERSION,
        "sale": facts.sale,
        "seller": facts.seller,
        "buyer": facts.buyer,
        "amount_minor": facts.amount.minor(),
        "currency": facts.amount.currency().code(),
        "escrow": facts.escrow,
        "slot": { "start": wire(facts.slot.start), "end": wire(facts.slot.end) },
        // FR-043 (spec 034): the committed start, and what decided it.
        "scheduled_start": wire(facts.slot.start),
        "starts_kind": facts.starts_kind,
        "sale_type": facts.sale_type,
        // The same handle `seller` has always carried, under the name every other v2 field uses.
        "seller_handle": facts.seller,
        // Kept for the shape and always null at sale: the buyer is named to the seller at the
        // exchange (`slot.contact_exchange_ready`), never before the capture has succeeded.
        "buyer_handle": null,
        "price": {
            "amount_minor": facts.amount.minor(),
            // The fee as charged — on the checkout lane the one quoted and frozen at checkout
            // (D115), because that is what `charged` was computed from.
            "buyer_fee_minor": facts.charged.minor() - facts.amount.minor(),
            "total_charge_minor": facts.charged.minor(),
            "seller_fee_minor": null,
            "net_minor": null,
            "list_price_minor": null,
            "discount_bps": null,
            "currency": facts.amount.currency().code(),
        },
        "settlement": "block",
        "block_hours": null,
        "pool_id": null,
        "pool_minutes": null,
        "expires_at": null,
        "billing_mode": null,
        "engagement_ref": null,
        "trial_application_id": null,
        "risk": null,
    });
    if let Some(auction) = facts.auction {
        data["auction"] = serde_json::Value::String(auction.to_owned());
    }
    data
}

/// Announces that a purchased block's time has begun (spec 033 FR-012).
///
/// The cross-plugin fields the spec names — `workspace_id`, `managed_by` — are added by the
/// composition root before the host applies this, for the reason [`slot_won_data`] gives.
#[must_use]
pub fn decide_slot_started(
    pending: &PendingRelease,
    started: OffsetDateTime,
    ends: OffsetDateTime,
) -> Effects {
    Effects::none().event(PendingEvent::new(
        format!("seller/{}", pending.seller),
        SLOT_STARTED,
        serde_json::json!({
            "schema_version": MARKET_SCHEMA_VERSION,
            "slot_id": pending.slot_id,
            "sale": pending.capture_ref,
            "seller": pending.seller,
            "seller_handle": pending.seller,
            "buyer": pending.buyer,
            "slot": { "start": wire(started), "end": wire(ends) },
            "scheduled_start": wire(started),
        }),
    ))
}

/// The buyer's refusal, recorded (spec 005; spec 033 FR-011).
///
/// Version 2 names the buyer, the sale and the charge beside the slot, so a seller's integration
/// can tell which sale is frozen and for how much without a second read. None of it reaches the
/// public stream: the escrow gate publishes nothing there (`PublicProjection::ever_now_defaults`).
#[must_use]
pub fn decide_dispute(pending: &PendingRelease) -> Effects {
    Effects::none().event(PendingEvent::new(
        format!("seller/{}", pending.seller),
        ESCROW_DISPUTED,
        serde_json::json!({
            "schema_version": SALE_SCHEMA_VERSION,
            "slot": pending.slot_id,
            "slot_id": pending.slot_id,
            "seller": pending.seller,
            "buyer": pending.buyer,
            "sale": pending.capture_ref,
            "charged_minor": pending.charged.minor(),
            "currency": pending.charged.currency().code(),
            "slot_window": pending.window(),
        }),
    ))
}

/// Announces that a purchased block's time has passed, and when the right to refuse it closes.
///
/// # Why this event exists
///
/// D79 gives the buyer a window to say the time was not given — two hours under an eight-hour
/// block, twenty-four at or above — and **silence inside it pays the seller**. The window was
/// disclosed once at checkout and then never again: the only surface stating the deadline is the
/// dashboard, which the buyer has to think to open inside those two hours. A right that is
/// mentioned at purchase and nowhere at the moment it becomes exercisable is, in practice, not a
/// right.
///
/// # What it carries, and why each field
///
/// Spec 015 FR-052 requires a notification to state the exact purchased window, the next step and
/// the deadline. So the payload names both ends of the block the buyer actually bought — not "your
/// slot", which a reader with several cannot tell apart — and `refusal_closes`, which is the same
/// instant `refusal_closes_at` already publishes to every other surface, carried rather than
/// recomputed so the mail and the dashboard cannot disagree about it.
///
/// `escrow` is here because the two lanes owe the seller different sentences: on one the money is
/// held until this deadline, on the other it was settled at the sale and the PAYOUT waits. Saying
/// the wrong one to a seller is telling them where their money is, wrongly.
#[must_use]
pub fn decide_slot_ended(
    pending: &PendingRelease,
    started: OffsetDateTime,
    ended: OffsetDateTime,
    refusal_closes: OffsetDateTime,
    escrow: bool,
) -> Effects {
    Effects::none().event(PendingEvent::new(
        format!("seller/{}", pending.seller),
        SLOT_ENDED,
        serde_json::json!({
            "schema_version": SALE_SCHEMA_VERSION,
            "slot_id": pending.slot_id,
            // The sale's identity and the fan-out's dedupe key (019 FR-004) — the same key the
            // win event publishes, so both mails about one sale agree on which sale it is.
            "sale": pending.capture_ref,
            "slot": { "start": wire(started), "end": wire(ended) },
            "seller": pending.seller,
            "buyer": pending.buyer,
            "charged_minor": pending.charged.minor(),
            "currency": pending.charged.currency().code(),
            "escrow": escrow,
            "refusal_closes": wire(refusal_closes),
        }),
    ))
}

/// Says on the end of a sale how many minutes it held: those of bought hours ran over weeks, so its
/// window is not the time that was given (spec 039).
#[must_use]
pub(crate) fn with_pool_minutes(effects: &Effects, minutes: i32) -> Effects {
    with_fact(effects, "pool_minutes", &serde_json::json!(minutes))
}

/// The same effects, with `key` on the body of each event among them.
pub(crate) fn with_fact(effects: &Effects, key: &str, value: &serde_json::Value) -> Effects {
    effects
        .as_slice()
        .iter()
        .cloned()
        .map(|effect| match effect {
            ever_now_plugin_api::Effect::Event(mut event) => {
                event.data[key] = value.clone();
                ever_now_plugin_api::Effect::Event(event)
            }
            other => other,
        })
        .collect()
}

fn transfer_job(seller: &str, capture_ref: &str, window_close: OffsetDateTime) -> JobSpec {
    JobSpec::at(
        TRANSFER_JOB,
        serde_json::json!({ "seller": seller, "capture_ref": capture_ref }),
        window_close,
    )
}

/// Decides a release — the buyer confirmed, or silence ran the window out (D40.1). The deferred
/// settle, plus the announcement, plus the transfer job (a release happens at or after the
/// refusal window's close, so the job is due now and the guard is what remains). Idempotency
/// keys derive from the slot, so a replayed release settles nothing twice.
#[must_use]
pub fn decide_release(pending: &PendingRelease, why: &str) -> Effects {
    Effects::none()
        .money(MoneyCommand::Settle {
            capture_id: pending.capture_ref.clone(),
            payer: pending.buyer.clone(),
            payee: pending.seller.clone(),
            bid: pending.amount,
            charged: pending.charged,
            idempotency_key: format!("{}:release-settle", pending.slot_id),
        })
        .job(JobSpec::now(
            TRANSFER_JOB,
            serde_json::json!({ "seller": pending.seller, "capture_ref": pending.capture_ref }),
        ))
        .event(PendingEvent::new(
            format!("seller/{}", pending.seller),
            ESCROW_RELEASED,
            serde_json::json!({
                "schema_version": SALE_SCHEMA_VERSION,
                "slot": pending.slot_id,
                "slot_id": pending.slot_id,
                "seller": pending.seller,
                "amount_minor": pending.amount.minor(),
                "currency": pending.amount.currency().code(),
                "why": why,
            }),
        ))
}

/// The refund a dispute resolved in the buyer's favour books, named as `ever_now_rail_call` names it.
///
/// Same reasoning as [`DisplacedMoney`], one lane over: the ruling's mail must state where the
/// buyer's money is, and it may not state it from the ruling alone — the refund is booked here and
/// dispatched to the rail later, so "upheld" is an intention and not a movement. The key is
/// composed beside the `MoneyCommand` it describes so a consumer never re-derives it.
#[must_use]
pub fn resolution_refund_money(pending: &PendingRelease) -> DisplacedMoney {
    DisplacedMoney::refund(&pending.capture_ref, &resolution_refund_key(pending))
}

/// The idempotency key of that refund — one composition, read by the command and by the key above.
fn resolution_refund_key(pending: &PendingRelease) -> String {
    format!("{}{DISPUTE_REFUND}", pending.slot_id)
}

/// What [`resolution_refund_key`] appends to the slot id.
const DISPUTE_REFUND: &str = ":dispute-refund";
/// What [`cancellation_refund_key`] appends to the slot id.
const CANCEL_REFUND: &str = ":buyer-cancel-refund";
/// What a money-back's key appends to the slot id.
const MONEY_BACK_REFUND: &str = ":money-back-refund";
/// What [`seller_cancellation_refund_key`] appends to the slot id.
const SELLER_CANCEL_REFUND: &str = ":seller-cancel-refund";

/// Why a refund returns the money of a SOLD slot — the refunds a seller is told of (spec 033
/// FR-013). A refund of money that never bought a slot (a displaced leader's charge, a refused
/// prepaid payment) has no reason here, because it has no seller to tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaleRefund {
    /// The sale was called off before it started: by the buyer (D74 §2.10), or a trial by its
    /// seller (spec 040 FR-016).
    Cancellation,
    /// The buyer's refusal refunded the charge by itself (D76). Not built: a refusal today
    /// freezes the gate and its resolution books the refund as [`Self::DisputeUpheld`] — see
    /// [`REFUSAL_REFUND_IS_AUTOMATIC`]. Published in the vocabulary so the day it lands an
    /// integrator's handler already knows the word.
    Refusal,
    /// The buyer's refusal was upheld and the whole charge refunded.
    DisputeUpheld,
    /// A pool's unused minutes returned to the buyer who asked for them in time (spec 039 FR-020).
    MoneyBack,
}

impl SaleRefund {
    /// The word the seller's copy carries as `reason`.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::Cancellation => "cancellation",
            Self::Refusal => "refusal",
            Self::DisputeUpheld => "dispute_upheld",
            Self::MoneyBack => "money_back",
        }
    }
}

/// The sold slot a refund this plugin booked returns the money of, and why — read off the refund's
/// own idempotency key, which [`cancellation_refund_key`] and [`resolution_refund_key`] compose as
/// `{slot id}{suffix}` — or `None` for every other refund this plugin books: a displaced leader's
/// (`bid:{key}:outbid-refund`) and a refused prepaid payment's (`bid:{key}:{payment}:refuse-refund`)
/// returned money that never bought a slot.
///
/// The inverse lives beside the compositions so the two cannot drift. A caller still confirms the
/// slot exists and is funded by the refunded capture (`store::sale_parties`): a key is a claim,
/// the slot row is the fact.
#[must_use]
pub fn sale_refund(idempotency_key: &str) -> Option<(&str, SaleRefund)> {
    let key = without_count(idempotency_key);
    [
        (CANCEL_REFUND, SaleRefund::Cancellation),
        (SELLER_CANCEL_REFUND, SaleRefund::Cancellation),
        (DISPUTE_REFUND, SaleRefund::DisputeUpheld),
        (MONEY_BACK_REFUND, SaleRefund::MoneyBack),
    ]
    .into_iter()
    .find_map(|(suffix, reason)| {
        key.strip_suffix(suffix)
            // A slot id is a ULID: never empty, never a `:`. Every bid-derived key starts `bid:`.
            .filter(|slot| !slot.is_empty() && !slot.contains(':'))
            .map(|slot| (slot, reason))
    })
}

/// The key a pool's refund is booked under: what [`sale_refund`] reads back. `times` is how many returns
/// of the same kind came before it, which only a money-back can have: a day its seller had not closed
/// yet is answered after the rest.
pub(crate) fn refund_key(slot_id: &str, reason: SaleRefund, times: i64) -> String {
    let suffix = match reason {
        SaleRefund::Cancellation => CANCEL_REFUND,
        SaleRefund::Refusal | SaleRefund::DisputeUpheld => DISPUTE_REFUND,
        SaleRefund::MoneyBack => MONEY_BACK_REFUND,
    };
    if times == 0 {
        format!("{slot_id}{suffix}")
    } else {
        format!("{slot_id}{suffix}-{}", times + 1)
    }
}

/// The key of the first money-back behind the key of a later one; any other key as it is.
fn without_count(key: &str) -> &str {
    match key.rsplit_once('-') {
        Some((first, count))
            if first.ends_with(MONEY_BACK_REFUND) && count.parse::<u32>().is_ok() =>
        {
            first
        }
        _ => key,
    }
}

/// The key the buyer's pre-start cancellation refunds under.
///
/// # Why this is its own key rather than the dispute's
///
/// It is a different operation with a different cause, and a shared key would make the two
/// indistinguishable at the rail — where "why did this buyer get their money back" is exactly the
/// question somebody asks later.
///
/// What stops both from ever running is not the key, it is the row lock plus the gate: both
/// branches read the slot `FOR UPDATE` and both require a gate that is still `pending` or `none`,
/// and whichever commits first moves it. They are also disjoint in time by construction —
/// cancellation admits only strictly BEFORE `start_at` and a refusal only at or after `end_at` —
/// so there is no instant at which both are admissible for the same slot.
fn cancellation_refund_key(pending: &PendingRelease) -> String {
    format!("{}{CANCEL_REFUND}", pending.slot_id)
}

/// The key a seller's cancellation of a trial refunds under: another cause, so another key, for the
/// reason [`cancellation_refund_key`] gives.
pub(crate) fn seller_cancellation_refund_key(pending: &PendingRelease) -> String {
    format!("{}{SELLER_CANCEL_REFUND}", pending.slot_id)
}

/// Where that refund's movement will be found, for a surface that wants to say where the money is.
///
/// Composed through [`DisplacedMoney`] exactly as [`resolution_refund_money`] is, rather than by
/// formatting a key here: the movement key is the ledger's composition (`entry_kind|reference`)
/// and a second hand-written copy of it would render "the refund has not been sent yet" about a
/// refund that had, the day either half of that format moved.
#[must_use]
pub fn cancellation_refund_money(pending: &PendingRelease) -> DisplacedMoney {
    DisplacedMoney::refund(&pending.capture_ref, &cancellation_refund_key(pending))
}

/// Decides the buyer's free cancellation before the slot starts (D74 §2.10, spec 015 FR015).
///
/// # The whole charge comes back, fee included
///
/// D74 §2.10 is *"free before slot start, none after"*, and "free" cannot mean a retained buyer
/// fee: nothing was delivered and nothing was consumed, so a fee kept here is revenue from a
/// booking that never happened. Same reasoning as the upheld refusal in [`decide_resolution`],
/// which refunds `charged` rather than `amount` for the same reason.
///
/// # What it does NOT do
///
/// It books no settle and no transfer. This is the one release-gate outcome where the seller is
/// owed nothing at all — the time was never held open past the point where anybody relied on it,
/// which is the entire basis of the ruling that the cancellation is free. The release job and the
/// transfer job both no-op once the gate has moved off `pending`, so neither needs cancelling:
/// `service::release_due` and `service::transfer_due` each check the gate first.
///
/// # What the event carries
///
/// Both parties need it, so it names both, and it carries `movement_key` for the same reason the
/// upheld branch does: the fan-out reads where the refund actually is from the movement, because
/// the ruling is a decision about the record and where the money stands belongs to the rail
/// (D97 §2, D76 c.3). `slot_window` names the hour that will not happen, for the mail to both sides
/// (catalogue N11): a slot id tells a person nothing.
#[must_use]
pub fn decide_buyer_cancellation(
    pending: &PendingRelease,
    started: OffsetDateTime,
    ended: OffsetDateTime,
) -> Effects {
    Effects::none()
        .money(MoneyCommand::Refund {
            capture_id: pending.capture_ref.clone(),
            payer: pending.buyer.clone(),
            amount: pending.charged,
            idempotency_key: cancellation_refund_key(pending),
        })
        .event(PendingEvent::new(
            format!("seller/{}", pending.seller),
            SLOT_CANCELLED,
            serde_json::json!({
                "schema_version": SALE_SCHEMA_VERSION,
                "slot": pending.slot_id,
                "slot_id": pending.slot_id,
                "seller": pending.seller,
                "buyer": pending.buyer,
                "charged_minor": pending.charged.minor(),
                "currency": pending.charged.currency().code(),
                "outcome": "cancelled",
                "why": "buyer_cancelled",
                "movement_key": cancellation_refund_money(pending).movement_key(),
                "slot_window": { "start": wire(started), "end": wire(ended) },
            }),
        ))
}

/// Decides the cancellation of a block whose capture the rail declined, failed for good or parked
/// (spec 033 FR-011, on its documented defaults).
///
/// `time.slot_cancelled` at version 2 with `why: "capture_declined"`: the same event the buyer's
/// own cancellation publishes (`why: "buyer_cancelled"`), because to everyone downstream it is the
/// same fact — the block will not happen. `outcome` stays `cancelled` for both: version 1 pinned it
/// to that one value, and a version 1 consumer must read every version 2 body unchanged (FR-002),
/// so the ruling's `capture_declined` rides the additive `why` rather than widening `outcome`. It
/// moves no money, and so it names the CAPTURE as its `movement_key` where the buyer's cancellation
/// names its refund: the movement whose position says where the money is, which here is "it never
/// left the buyer" (`failed`).
#[must_use]
pub fn decide_capture_declined(
    pending: &PendingRelease,
    started: OffsetDateTime,
    ended: OffsetDateTime,
) -> Effects {
    Effects::none().event(PendingEvent::new(
        format!("seller/{}", pending.seller),
        SLOT_CANCELLED,
        serde_json::json!({
            "schema_version": SALE_SCHEMA_VERSION,
            "slot": pending.slot_id,
            "slot_id": pending.slot_id,
            "seller": pending.seller,
            "buyer": pending.buyer,
            "charged_minor": pending.charged.minor(),
            "currency": pending.charged.currency().code(),
            "outcome": "cancelled",
            "why": "capture_declined",
            "movement_key": capture_movement_key(&pending.capture_ref),
            "slot_window": { "start": wire(started), "end": wire(ended) },
        }),
    ))
}

/// Dismisses a refusal on a sale that **already settled when it was made** — the non-escrow lane.
///
/// The same shape as [`decide_resolution`]'s dismissed branch with the settle taken out, because
/// on this lane there is no deferred settle to perform: the seller was credited at the moment of
/// sale and re-running [`decide_release`] would book a second one under `{slot}:release-settle`,
/// a key the first settle never used, so idempotency would not save it.
///
/// What the seller actually needs from a dismissal is the gate off `disputed`, since that is the
/// state [`crate::service::transfer_due`] refuses to pay out of; the caller writes `released` and
/// these effects re-run the transfer job, which then finds the credit the sale left and moves it.
#[must_use]
pub fn decide_dismissal_after_sale_settle(pending: &PendingRelease) -> Effects {
    Effects::none()
        .job(JobSpec::now(
            TRANSFER_JOB,
            serde_json::json!({ "seller": pending.seller, "capture_ref": pending.capture_ref }),
        ))
        .event(PendingEvent::new(
            format!("seller/{}", pending.seller),
            ESCROW_RESOLVED,
            serde_json::json!({
                "schema_version": SALE_SCHEMA_VERSION,
                "slot": pending.slot_id,
                "slot_id": pending.slot_id,
                "seller": pending.seller,
                "buyer": pending.buyer,
                "charged_minor": pending.charged.minor(),
                "currency": pending.charged.currency().code(),
                "outcome": "released",
                "slot_window": pending.window(),
            }),
        ))
}

/// Decides a dispute resolution (spec 005 scenario 5).
///
/// Upheld — the time was not given — refunds the buyer **the full charge including Ever Now's buyer
/// fee**: keeping a fee on time never given is revenue from nothing. Dismissed settles normally.
///
/// This is the ESCROW lane's resolution: it assumes the settle was deferred to the gate. The
/// non-escrow lane, which a buyer can also refuse (D92), resolves through
/// [`decide_dismissal_after_sale_settle`] — see `service::resolve_dispute` for the discriminator.
///
/// # What the event carries, and why
///
/// N20 mails **both** parties. With only `slot`, `seller` and `outcome`, the buyer's half could not
/// fire at all — `addressed_for` needs a buyer to address — and the seller's half would state the
/// money outcome from a hard-coded string. Both are money sentences, and
/// D97 §2 / D76 c.3 hold that the ruling is a decision about the RECORD; where the money actually
/// is belongs to the rail. So the payload names the buyer, the charge, and — on the upheld
/// branch, the only one that books a movement — the `movement_key` the fan-out reads that
/// movement's position from.
#[must_use]
pub fn decide_resolution(pending: &PendingRelease, upheld: bool) -> Effects {
    if upheld {
        Effects::none()
            .money(MoneyCommand::Refund {
                capture_id: pending.capture_ref.clone(),
                payer: pending.buyer.clone(),
                amount: pending.charged,
                idempotency_key: resolution_refund_key(pending),
            })
            .event(upheld_event(pending, pending.charged))
    } else {
        let resolved = serde_json::json!({
            "schema_version": SALE_SCHEMA_VERSION,
            "slot": pending.slot_id,
            "slot_id": pending.slot_id,
            "seller": pending.seller,
            "buyer": pending.buyer,
            "charged_minor": pending.charged.minor(),
            "currency": pending.charged.currency().code(),
            "outcome": "released",
            "slot_window": pending.window(),
        });
        // A dismissed dispute is a release with its own audit trail.
        decide_release(pending, "dispute dismissed").with(ever_now_plugin_api::Effect::Event(
            PendingEvent::new(
                format!("seller/{}", pending.seller),
                ESCROW_RESOLVED,
                resolved,
            ),
        ))
    }
}

/// `escrow.resolved` for a refusal that stood, with what of the charge goes back: all of it for a
/// block, and for a pool what its seller had not been sent.
///
/// Only an upheld refusal returns money, so only this one has a movement to point at. A dismissed one
/// carries none: a key that found no row would render as "the refund has not been sent yet" about a
/// refund nobody owes.
#[must_use]
pub fn upheld_event(pending: &PendingRelease, refunded: Money) -> PendingEvent {
    PendingEvent::new(
        format!("seller/{}", pending.seller),
        ESCROW_RESOLVED,
        serde_json::json!({
            "schema_version": SALE_SCHEMA_VERSION,
            "slot": pending.slot_id,
            "slot_id": pending.slot_id,
            "seller": pending.seller,
            "buyer": pending.buyer,
            "charged_minor": pending.charged.minor(),
            "refunded_minor": refunded.minor(),
            "currency": pending.charged.currency().code(),
            "outcome": "refunded",
            "slot_window": pending.window(),
            "movement_key": resolution_refund_money(pending).movement_key(),
        }),
    )
}

/// The money keys a refused prepaid bid was booked under, so the caller can find the refund's
/// movement later (the checkout flips to `refunded` only when the rail confirms that refund).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrepaidRefusal {
    /// The capture's idempotency key.
    pub capture_key: String,
    /// The refund's idempotency key.
    pub refund_key: String,
}

/// The books for a payment the rail already CAPTURED that the engine could not accept — a
/// capture-lane bid outbid between quote and confirm, a second payment for one checkout, a
/// payment on a checkout that had already closed. The money moved at the rail, so the ledger
/// must say so: adopt the capture, then return all of it (D76's shape: full charge, buyer fee
/// included). Never a silent drop.
///
/// `discriminator` keeps a second payment for one checkout apart from the first: the keys are
/// derived from the caller's key AND the rail's own id, so two captured payments book two
/// refunds rather than one replaying the other.
#[must_use]
pub fn refuse_prepaid(
    bidder: &str,
    charged: Money,
    idempotency_key: &str,
    discriminator: &str,
    rail_ref: &str,
) -> (Effects, PrepaidRefusal) {
    let stem = format!("{idempotency_key}:{discriminator}");
    let capture_key = caller_key(&stem, "prepaid-capture");
    let refund_key = caller_key(&stem, "refuse-refund");
    let effects = Effects::none()
        .money(MoneyCommand::Capture {
            hold_id: None,
            payer: bidder.to_owned(),
            amount: charged,
            idempotency_key: capture_key.clone(),
            rail_ref: Some(rail_ref.to_owned()),
        })
        .money(MoneyCommand::Refund {
            capture_id: capture_key.clone(),
            payer: bidder.to_owned(),
            amount: charged,
            idempotency_key: refund_key.clone(),
        });
    (
        effects,
        PrepaidRefusal {
            capture_key,
            refund_key,
        },
    )
}

/// A timestamp as it crosses the wire: RFC3339, always. `OffsetDateTime::to_string` is a
/// debug-ish format no standard parser accepts; sending it once already produced a page
/// rendering raw `+00:00:00` offsets to a buyer.
pub(crate) fn wire(ts: OffsetDateTime) -> String {
    ts.format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| ts.to_string())
}

fn reject(reason: impl Into<String>) -> Decision {
    Decision {
        effects: Effects::none(),
        outcome: BidOutcome::Rejected {
            reason: reason.into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use ever_now_core::{Currency, Money, MoneyCommand};
    use time::macros::datetime;

    use super::{
        PendingRelease, SaleRefund, bid_key_of, caller_key, decide_buyer_cancellation,
        decide_resolution, purchase_key, purchase_key_of, refuse_prepaid, sale_refund,
    };

    fn refund_key(effects: &ever_now_plugin_api::Effects) -> String {
        effects
            .as_slice()
            .iter()
            .find_map(|effect| match effect {
                ever_now_plugin_api::Effect::Money(MoneyCommand::Refund {
                    idempotency_key,
                    ..
                }) => Some(idempotency_key.clone()),
                _ => None,
            })
            .expect("a refund")
    }

    /// Spec 033 FR-013: the seller is told of a refund of their sale, and of no other. Read off the
    /// keys the deciders actually book under, so a renamed suffix fails here, not in a seller's
    /// missing webhook.
    #[test]
    fn a_sale_refund_names_its_slot_and_an_outbid_refund_names_none() {
        let usd = |minor| Money::from_minor(minor, Currency::Usd);
        let pending = PendingRelease {
            slot_id: "01JSLOT0000000000000000000".to_owned(),
            seller: "maria".to_owned(),
            buyer: "01JBUYER000000000000000000".to_owned(),
            amount: usd(6_000),
            charged: usd(6_300),
            capture_ref: "bid:k1:capture".to_owned(),
            start_at: datetime!(2026-09-01 15:00 UTC),
            end_at: datetime!(2026-09-01 16:00 UTC),
        };
        let start = time::macros::datetime!(2026-09-20 14:00 UTC);
        let end = start + time::Duration::hours(1);
        let cancelled = refund_key(&decide_buyer_cancellation(&pending, start, end));
        assert_eq!(
            sale_refund(&cancelled),
            Some((pending.slot_id.as_str(), SaleRefund::Cancellation))
        );
        let upheld = refund_key(&decide_resolution(&pending, true));
        assert_eq!(
            sale_refund(&upheld),
            Some((pending.slot_id.as_str(), SaleRefund::DisputeUpheld))
        );
        assert_eq!(SaleRefund::DisputeUpheld.token(), "dispute_upheld");

        // The controls: money that never bought a slot — even under a caller key chosen to look
        // like a sale's — names none.
        let (refused, _) = refuse_prepaid("01JB", usd(6_300), "k:dispute-refund", "pi_1", "pi_1");
        assert_eq!(sale_refund(&refund_key(&refused)), None);
        assert_eq!(sale_refund("bid:x:dispute-refund:outbid-refund"), None);
        assert_eq!(sale_refund("bid:x:dispute-refund"), None);
        assert_eq!(sale_refund(":dispute-refund"), None);
    }

    /// A money-back is returned in two goes when a day was still being counted, so its key may carry a
    /// count; the key of any other refund is used once.
    #[test]
    fn a_later_part_of_a_money_back_names_its_slot_too() {
        let slot = "01JSLOT0000000000000000000";
        for earlier in [0, 1, 11] {
            let key = super::refund_key(slot, SaleRefund::MoneyBack, earlier);
            assert_eq!(
                sale_refund(&key),
                Some((slot, SaleRefund::MoneyBack)),
                "{key}"
            );
        }
        assert_eq!(sale_refund(&format!("{slot}:dispute-refund-2")), None);
    }

    /// The close finds the winning request's key again from the
    /// references a bid stands on, and from nothing else.
    #[test]
    fn a_bid_s_money_reference_names_the_key_it_was_minted_from() {
        for purpose in ["hold", "capture"] {
            assert_eq!(bid_key_of(&caller_key("k-1", purpose)), Some("k-1"));
            // A key may carry `:` itself; the purpose is the last segment.
            assert_eq!(bid_key_of(&caller_key("a:b", purpose)), Some("a:b"));
        }
        // The controls: what the system mints, and a caller key under any other purpose.
        assert_eq!(bid_key_of("close:01JROUND:capture"), None);
        assert_eq!(bid_key_of(&caller_key("k-1", "outbid-refund")), None);
        assert_eq!(bid_key_of(&caller_key("k-1", "prepaid-capture")), None);
        assert_eq!(bid_key_of("bid::capture"), None);
        assert_eq!(bid_key_of("bid:capture"), None);
    }

    #[test]
    fn a_fixed_price_capture_names_the_key_it_was_minted_from() {
        for key in ["k-1", "a:b"] {
            assert_eq!(purchase_key_of(&purchase_key(key, "capture")), Some(key));
        }
        // The controls: a bid's capture, another purpose and no key at all.
        assert_eq!(purchase_key_of(&caller_key("k-1", "capture")), None);
        assert_eq!(purchase_key_of(&purchase_key("k-1", "refund")), None);
        assert_eq!(purchase_key_of(&purchase_key("", "capture")), None);
    }
}

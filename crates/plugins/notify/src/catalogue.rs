// SPDX-License-Identifier: Apache-2.0
//! The N-catalogue: the only way a notification workflow is enabled (019 FR-001).
//!
//! # Why a table and not a `match` arm
//!
//! Spec 019 requires a versioned `N1`–`N25` catalogue and requires enablement to run through it.
//! The reason is not bureaucracy. A notification lane grows by somebody adding an arm to a
//! dispatch `match`, and every property the spec asks for — one intent per source fact, a stated
//! audience, a stated legal basis for the copy, a dedupe tuple — then lives in that arm's author's
//! head. The table makes each of them a field that cannot be omitted, and
//! [`Entry::mentions_money`] in particular is what records which templates state money terms as a
//! catalogue fact instead of a reviewer's memory.
//!
//! # What is here, and what deliberately is not
//!
//! This build enables the subset of the catalogue whose **source event exists in this codebase**.
//! An entry whose source event nothing emits would be a workflow that is enabled and silent,
//! which is indistinguishable from a broken one. Entries for events this product does not yet
//! publish are therefore absent rather than present-and-disabled; `docs/architecture/notifications.md`
//! carries the full N1–N25 map and says which rows are waiting on which feature, so nothing is
//! lost by their absence from the code.
//!
//! Two catalogue ids are served by one source event: `time.slot_won` names both the buyer (N7,
//! the win) and the seller (N4, the sale). That is the shape FR-004's tuple was written for — one
//! source fact, two intents, distinguished by `audience_role`.

/// The catalogue's version, part of every dedupe tuple (019 FR-004).
///
/// Bumped when an entry's audience or dedupe key changes meaning — never for a wording change,
/// which is a template version and must NOT re-notify anybody.
pub const CATALOGUE_VERSION: &str = "2026-09-03";

/// One enabled notification workflow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// The catalogue id, `N1`–`N25`.
    pub id: &'static str,
    /// The outbox `event_type` that produces it.
    pub event_type: &'static str,
    /// Which party of that event this entry addresses. Part of the dedupe tuple, so two entries
    /// on one event never collide.
    pub role: Role,
    /// Whether the rendered copy states a sum of money or a money outcome.
    ///
    /// A property of the TEMPLATE, declared here so that adding a money sentence to a template
    /// without flipping this fails the catalogue's own test rather than shipping undeclared money
    /// copy. It drove D81's draft banner until the banner was lifted;
    /// `templates::render` appends nothing from it today, and the field stays because the fact it
    /// records is the one any future money footer — and every reviewer — needs.
    pub mentions_money: bool,
}

/// The audience of one entry, as a role rather than as an address (019 FR-011).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    /// The buyer of the slot, by account id.
    Buyer,
    /// The seller of the slot, by handle.
    Seller,
    /// The bidder a new leader displaced, by account id.
    DisplacedBidder,
    /// The payer of a refund, by account id.
    Payer,
    /// Whoever manages a Gauzy connection (spec 041): a workspace's owner and admins, or the seller
    /// that connected its own.
    ConnectionOwner,
}

impl Role {
    /// The stable token stored in the dedupe tuple.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::Buyer => "buyer",
            Self::Seller => "seller",
            Self::DisplacedBidder => "displaced_bidder",
            Self::Payer => "payer",
            Self::ConnectionOwner => "connection_owner",
        }
    }
}

/// The enabled catalogue.
pub const CATALOGUE: &[Entry] = &[
    // N7 — `auction.closed_won` in the spec's vocabulary. This codebase publishes the close as
    // `time.slot_won`, one event naming both parties.
    Entry {
        id: "N7",
        event_type: "time.slot_won",
        role: Role::Buyer,
        mentions_money: true,
    },
    // N4 — the seller's half of the same fact.
    Entry {
        id: "N4",
        event_type: "time.slot_won",
        role: Role::Seller,
        mentions_money: true,
    },
    // N5 — `auction.bid_displaced`. Published here as `auction.bid_leading` carrying a
    // `displaced` party: the one person the event is about who is no longer on the page.
    Entry {
        id: "N5",
        event_type: "auction.bid_leading",
        role: Role::DisplacedBidder,
        mentions_money: true,
    },
    // N2 — the rank claim the payer just made (019 FR-001).
    //
    // The claim is the product's most common purchase and the one that mailed NOBODY. It is
    // captured immediately, it is explicitly non-refundable, and under D34 it buys placement for
    // ONE UTC day — so its only in-product trace evaporates at the rollover. A first-time buyer
    // whose account the payment minted got a sign-in link and no statement of what they bought.
    //
    // 🔑 `Role::Seller`, and the reason is worth stating because it looks wrong. The recipient is
    // the PAYER, but `rank.claimed` deliberately carries no account id — the payload keeps the
    // handle, because that is the fact the board publishes (`ranks::lib.rs`). `Role::Seller`
    // resolves by handle, and on every lane that reaches `place_claim` the payer IS the handle's
    // owner: `claims::resolve_seller` takes both from one account, and the guest lane makes them
    // the same string. **If a lane is ever added that lets one account buy rank for another's
    // handle, this entry addresses the wrong person** and must move to a role resolved by the
    // payer's account id — which would need the emitter to carry one.
    Entry {
        id: "N2",
        event_type: "rank.claimed",
        role: Role::Seller,
        mentions_money: true,
    },
    // N10 — the purchased block has ENDED, one entry per side (019 FR-003; D5 rules a both-sides
    // prompt "at the end of each time slot").
    //
    // This is the instant the buyer's right to refuse OPENS, and silence inside the window pays
    // the seller. Every other post-sale clock in the product is set for the window's CLOSE, so the
    // moment the right became exercisable was the one moment nothing said anything — a right
    // disclosed at checkout and never mentioned again is, in practice, not a right.
    //
    // `mentions_money: true` on both: the buyer's copy names what happens to the money on silence
    // and the seller's names when theirs stops being held. Declaring it is what keeps a future
    // money footer honest about which mails carry money sentences.
    Entry {
        id: "N10",
        event_type: "time.slot_ended",
        role: Role::Buyer,
        mentions_money: true,
    },
    Entry {
        id: "N10",
        event_type: "time.slot_ended",
        role: Role::Seller,
        mentions_money: true,
    },
    // N11 — the block will not happen: the buyer cancelled it before it started, or its payment was
    // declined. Both parties. The seller is the one holding the hour free, and a buyer whose
    // payment was declined hears of it nowhere else: no refund is booked, so N8 never fires.
    Entry {
        id: "N11",
        event_type: "time.slot_cancelled",
        role: Role::Buyer,
        mentions_money: true,
    },
    Entry {
        id: "N11",
        event_type: "time.slot_cancelled",
        role: Role::Seller,
        mentions_money: true,
    },
    // N9 — the settlement window's contact exchange (D86), one entry per side.
    Entry {
        id: "N9",
        event_type: "slot.contact_exchange_ready",
        role: Role::Seller,
        mentions_money: false,
    },
    Entry {
        id: "N9",
        event_type: "slot.contact_exchange_ready",
        role: Role::Buyer,
        mentions_money: false,
    },
    // N8 — `money.release_failed` in the spec; this build's money facts are the refund's own
    // lifecycle, which is the same audience (`money.payer`) and the same obligation to be exact.
    Entry {
        id: "N8",
        event_type: "money.refund_started",
        role: Role::Payer,
        mentions_money: true,
    },
    Entry {
        id: "N8",
        event_type: "money.refund_settled",
        role: Role::Payer,
        mentions_money: true,
    },
    Entry {
        id: "N8",
        event_type: "money.refund_failed",
        role: Role::Payer,
        mentions_money: true,
    },
    // N19/N20 — a case opened against a subject, and its ruling. The refusal (D78) is what opens
    // the case the seller may appeal; the resolution is the ruling. Both sides are told the
    // ruling; only the seller is told it opened, because the buyer is the one who opened it.
    Entry {
        id: "N19",
        event_type: "escrow.disputed",
        role: Role::Seller,
        mentions_money: true,
    },
    Entry {
        id: "N20",
        event_type: "escrow.resolved",
        role: Role::Seller,
        mentions_money: true,
    },
    Entry {
        id: "N20",
        event_type: "escrow.resolved",
        role: Role::Buyer,
        mentions_money: true,
    },
    // The relay (D86 §2). Not an N-row: the catalogue's N-series is the fan-out from domain
    // facts, and this is one party addressing the other through Ever Now. It lives in the same table
    // because it needs the same dedupe tuple and the same delivery lane.
    Entry {
        id: "RELAY",
        event_type: "slot.relay_message",
        role: Role::Buyer,
        mentions_money: false,
    },
    Entry {
        id: "RELAY",
        event_type: "slot.relay_message",
        role: Role::Seller,
        mentions_money: false,
    },
    // Trial applications (spec 040). Each has a deadline its reader would otherwise find out about
    // only by opening the dashboard in time: the seller's to answer, the applicant's to pay.
    Entry {
        id: "TRIAL",
        event_type: "trial.applied",
        role: Role::Seller,
        mentions_money: false,
    },
    Entry {
        id: "TRIAL",
        event_type: "trial.approved",
        role: Role::Buyer,
        mentions_money: true,
    },
    Entry {
        id: "TRIAL",
        event_type: "trial.declined",
        role: Role::Buyer,
        mentions_money: false,
    },
    // The Gauzy connector (spec 041 FR-011). Not an N-row either: a seller's own integration
    // stopped, and the person who connected it is the one who can restart it. Without this mail the
    // backlog grows in silence until somebody wonders why the timesheets are empty.
    Entry {
        id: "GAUZY",
        event_type: "gauzy.needs_credentials",
        role: Role::ConnectionOwner,
        mentions_money: false,
    },
];

/// The entry for one event type and role, or `None` when the workflow is not enabled.
#[must_use]
pub fn entry(event_type: &str, role: Role) -> Option<&'static Entry> {
    CATALOGUE
        .iter()
        .find(|entry| entry.event_type == event_type && entry.role == role)
}

/// Whether this build handles the event type at all — the fan-out's cheap first question.
#[must_use]
pub fn handles(event_type: &str) -> bool {
    CATALOGUE.iter().any(|entry| entry.event_type == event_type)
}

#[cfg(test)]
mod tests {
    use super::{CATALOGUE, Role, entry, handles};

    /// One workflow per `(event_type, role)`. A duplicate would make [`entry`] return whichever
    /// came first and silently disable the other.
    #[test]
    fn every_event_type_and_role_pair_is_unique() {
        let mut seen = std::collections::HashSet::new();
        for row in CATALOGUE {
            assert!(
                seen.insert((row.event_type, row.role)),
                "{} / {:?} is declared twice",
                row.event_type,
                row.role
            );
        }
    }

    /// `handles` and `entry` must agree: an event the fan-out claims to handle must resolve to at
    /// least one entry, or the pass marks it done and mails nobody.
    #[test]
    fn a_handled_event_type_resolves_to_at_least_one_entry() {
        for row in CATALOGUE {
            assert!(handles(row.event_type));
            assert!(entry(row.event_type, row.role).is_some());
        }
    }

    /// **The control.** The two assertions above pass on any table, including one that claims to
    /// handle everything, so an event nobody declared must resolve to nothing.
    #[test]
    fn an_undeclared_event_type_is_not_handled() {
        assert!(!handles("auction.opened"));
        assert!(entry("auction.opened", Role::Buyer).is_none());
    }
}

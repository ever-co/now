// SPDX-License-Identifier: Apache-2.0
//! Where a booked money movement actually stands — and the one place that fact is worded.
//!
//! # The rule this module exists to hold
//!
//! A surface may never say money moved unless a rail fact says it did. A hand-worded sentence
//! breaks that rule in two ways at once: "your money was released back … nothing of yours is held"
//! is wrong under a lane that refunds rather than releases, and wrong under any lane while no
//! payment rail has been called — the ledger can discharge the obligation while the money sits
//! exactly where it was.
//!
//! So the answer is not better wording. It is to make the sentence a **function of a fact** — the
//! state of that movement's `ever_now_rail_call` row — so there is no way to write a claim about
//! money without having looked. [`MoneyPosition`] is that fact's vocabulary and
//! [`MoneyPosition::line`] is the only place the claim is worded, which is what lets the outbid
//! mail and the dashboard's bids panel say the same thing without either owning the other.
//!
//! # Why "unknown" is a value and not an error
//!
//! A movement is booked in the ledger seconds before a worker dispatches it, and a bid displaced
//! before the row that records this existed has no row at all. Both are honestly *unknown*, and
//! both must still produce a sentence: a surface that renders nothing where the money goes is a
//! surface that lets the reader assume. So the unknown case says what IS known — the obligation —
//! and refuses to say what is not.

use crate::money::Money;

/// Which mechanism makes a displaced bidder whole.
///
/// The two auction lanes return money differently and a buyer cares about the difference: a
/// released authorisation was never a charge and usually just disappears from a statement, while
/// a refund is a second entry that arrives days after the first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReturnKind {
    /// The hold lane: the authorisation is released; the card was never charged.
    HoldRelease,
    /// The capture lane: the charge was taken and is refunded.
    Refund,
}

/// Where a movement stands at the rail, as `ever_now_rail_call` records it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoneyPosition {
    /// No `ever_now_rail_call` row: booked but not yet dispatched, or booked before the row existed.
    Unknown,
    /// Dispatched, or waiting on a prerequisite. The rail has not answered.
    InFlight,
    /// The rail accepted the request. For a refund that is *sent*, not *arrived*.
    Accepted,
    /// A refund the rail confirmed reached the buyer (`RefundSettled`).
    Settled,
    /// A refund the rail could not deliver (`RefundFailed`), or a movement that failed terminally.
    Failed,
}

impl MoneyPosition {
    /// The exact money-state line for the person the money is owed BACK to.
    ///
    /// Two lanes read it — a displaced bidder and a buyer whose refusal was upheld — which is why
    /// no branch names the auction: what the money was for is the surrounding copy's business, and
    /// where it now is, is this function's. [`counterparty_refund_line`](Self::counterparty_refund_line)
    /// is the same fact for the other party.
    ///
    /// `charged` is what the buyer actually paid — the bid **plus** the buyer fee — because that
    /// is the sum that comes back. Quoting the bare bid here would understate a refund by the fee
    /// on the one surface a buyer checks against their statement.
    ///
    /// Every branch is a complete sentence about the money and nothing else; the copy around it
    /// says what happened to the *auction*. No branch asserts an arrival that its position does
    /// not carry, which is the property this whole module exists for.
    #[must_use]
    pub fn line(self, kind: ReturnKind, charged: Money) -> String {
        let sum = charged.to_display();
        match (kind, self) {
            (ReturnKind::HoldRelease, Self::Unknown) => format!(
                "Your card was never charged for this bid: {sum} was only held. We have not heard \
                 back that the hold was lifted; nothing further is owed either way."
            ),
            (ReturnKind::HoldRelease, Self::InFlight) => format!(
                "Your card was never charged for this bid: {sum} was only held, and we have asked \
                 your bank to lift that hold. It is not confirmed yet."
            ),
            (ReturnKind::HoldRelease, Self::Accepted | Self::Settled) => format!(
                "The {sum} hold on your card has been released. Your card was never charged for \
                 this bid; some banks take a few days to stop showing the hold."
            ),
            (ReturnKind::HoldRelease, Self::Failed) => format!(
                "Your card was never charged for this bid: {sum} was only held, but we could not \
                 lift that hold automatically. We are on it, and you owe nothing on this bid."
            ),
            // Deliberately not "for this bid", unlike the hold-release branches above. A released
            // authorisation only ever happens on the bidding lane, but a refund is owed on two —
            // a displaced bid AND a refusal ruled in the buyer's favour — and the surrounding copy
            // is what names which. The hold lane keeps the phrase because it cannot be wrong there.
            (ReturnKind::Refund, Self::Unknown) => format!(
                "You were charged {sum} and that full amount is owed back to you. The refund has \
                 not been sent yet."
            ),
            (ReturnKind::Refund, Self::InFlight) => format!(
                "Your refund of {sum} has been asked for and the payment provider has not answered \
                 yet. The full amount is owed back to you."
            ),
            (ReturnKind::Refund, Self::Accepted) => format!(
                "A refund of {sum} is on its way back to the card you paid with. Card refunds \
                 usually take a few days to appear."
            ),
            (ReturnKind::Refund, Self::Settled) => {
                format!("Your refund of {sum} has reached the card you paid with.")
            }
            (ReturnKind::Refund, Self::Failed) => format!(
                "Your refund of {sum} could not be returned to the card you paid with. The full \
                 amount is still owed to you and we are sorting it out."
            ),
        }
    }

    /// The same fact, worded for the party who is **not** the one being refunded.
    ///
    /// A refusal's ruling is mailed to the seller as well as to the buyer, and [`line`] is written
    /// in the second person about the reader's own card — "your refund", "the card you paid with".
    /// Sending that to a seller would tell them they are getting money back. The alternative that
    /// suggested itself first was to give the seller no money sentence at all, which is worse: the
    /// seller of a refused booking is asking exactly one question, and a mail that answers it with
    /// silence is answered by a guess.
    ///
    /// So it is the same map, the same five positions, the same discipline: **no branch claims an
    /// arrival its position does not carry**, and the two that do carry one say so in the same
    /// words `line` uses, so a grep for a claim finds both surfaces.
    ///
    /// [`line`]: Self::line
    #[must_use]
    pub fn counterparty_refund_line(self, charged: Money) -> String {
        let sum = charged.to_display();
        match self {
            Self::Unknown => format!(
                "The buyer is owed the full {sum} they paid, the Ever Now fee included. The refund has \
                 not been sent yet."
            ),
            Self::InFlight => format!(
                "The refund of {sum} to the buyer has been asked for and the payment provider has \
                 not answered yet."
            ),
            Self::Accepted => format!(
                "The refund of {sum} is on its way back to the buyer's card. Card refunds usually \
                 take a few days to appear."
            ),
            Self::Settled => format!("The refund of {sum} has reached the buyer's card."),
            Self::Failed => format!(
                "The refund of {sum} could not be returned to the buyer's card. They are still \
                 owed it and we are sorting it out."
            ),
        }
    }

    /// A stable machine token for the same fact, for a surface that wants to style the states.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::InFlight => "in_flight",
            Self::Accepted => "accepted",
            Self::Settled => "settled",
            Self::Failed => "failed",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{MoneyPosition, ReturnKind};
    use crate::money::{Currency, Money};

    const EVERY: [MoneyPosition; 5] = [
        MoneyPosition::Unknown,
        MoneyPosition::InFlight,
        MoneyPosition::Accepted,
        MoneyPosition::Settled,
        MoneyPosition::Failed,
    ];

    fn charged() -> Money {
        Money::from_minor(10_500, Currency::Usd)
    }

    /// The rule, as an assertion: no position without the fact claims an arrival.
    #[test]
    fn no_line_claims_money_arrived_without_a_fact_that_says_so() {
        for kind in [ReturnKind::HoldRelease, ReturnKind::Refund] {
            for position in [
                MoneyPosition::Unknown,
                MoneyPosition::InFlight,
                MoneyPosition::Failed,
            ] {
                let line = position.line(kind, charged());
                for claim in ["has been released", "has reached"] {
                    assert!(
                        !line.contains(claim),
                        "{position:?}/{kind:?} claims an arrival: {line}"
                    );
                }
            }
        }
    }

    /// **The control.** The assertion above would pass on an empty string, so the two positions
    /// that DO carry the fact must state the arrival in exactly those words.
    #[test]
    fn the_positions_that_have_the_fact_do_state_the_arrival() {
        assert!(
            MoneyPosition::Accepted
                .line(ReturnKind::HoldRelease, charged())
                .contains("has been released")
        );
        assert!(
            MoneyPosition::Settled
                .line(ReturnKind::Refund, charged())
                .contains("has reached")
        );
    }

    /// Every line quotes the CHARGE — the sum that comes back — and never the bare bid.
    #[test]
    fn every_line_quotes_the_charged_sum() {
        for kind in [ReturnKind::HoldRelease, ReturnKind::Refund] {
            for position in EVERY {
                let line = position.line(kind, charged());
                assert!(line.contains("$105.00"), "{position:?}/{kind:?}: {line}");
            }
        }
    }

    /// A released hold and a refund are different events for the reader and must never be worded
    /// as one: a hold was never a charge, a refund reverses one.
    #[test]
    fn a_release_is_never_described_as_a_refund() {
        for position in EVERY {
            let line = position.line(ReturnKind::HoldRelease, charged());
            assert!(!line.contains("refund"), "{position:?}: {line}");
            assert!(
                line.contains("never charged"),
                "the hold lane must say the card was never charged: {line}"
            );
        }
    }

    /// **The control for the one above**: the refund lane says the opposite, so the assertion is
    /// discriminating between the lanes rather than passing on wording nobody uses.
    #[test]
    fn the_refund_lane_does_name_the_refund() {
        for position in EVERY {
            let line = position.line(ReturnKind::Refund, charged());
            assert!(line.contains("refund"), "{position:?}: {line}");
            assert!(!line.contains("never charged"), "{position:?}: {line}");
        }
    }

    /// The seller's wording obeys the same rule as the buyer's: no arrival without a fact.
    #[test]
    fn no_counterparty_line_claims_an_arrival_without_a_fact_that_says_so() {
        for position in [
            MoneyPosition::Unknown,
            MoneyPosition::InFlight,
            MoneyPosition::Failed,
        ] {
            let line = position.counterparty_refund_line(charged());
            for claim in ["is on its way", "has reached"] {
                assert!(
                    !line.contains(claim),
                    "{position:?} claims an arrival: {line}"
                );
            }
        }
    }

    /// **The control.** The two positions that DO carry the fact state it in the same words
    /// [`MoneyPosition::line`] uses, so one grep finds every surface that makes the claim.
    #[test]
    fn the_counterparty_positions_that_have_the_fact_do_state_the_movement() {
        assert!(
            MoneyPosition::Accepted
                .counterparty_refund_line(charged())
                .contains("is on its way")
        );
        assert!(
            MoneyPosition::Settled
                .counterparty_refund_line(charged())
                .contains("has reached")
        );
    }

    /// It is the SELLER's mail: it never addresses the reader as the person being repaid.
    ///
    /// Without this, the honest-looking fix for the seller's half is to reuse `line`, which would
    /// tell a seller "your refund of $105.00 has reached the card you paid with" about their
    /// buyer's money.
    #[test]
    fn the_counterparty_line_never_calls_the_refund_the_readers_own() {
        for position in EVERY {
            let line = position.counterparty_refund_line(charged());
            assert!(line.contains("$105.00"), "{position:?}: {line}");
            assert!(line.contains("buyer"), "{position:?}: {line}");
            for mine in ["Your refund", "your refund", "you paid with", "Your card"] {
                assert!(
                    !line.contains(mine),
                    "{position:?} addresses the reader as the payer: {line}"
                );
            }
        }
    }
}

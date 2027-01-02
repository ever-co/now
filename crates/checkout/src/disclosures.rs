// SPDX-License-Identifier: Apache-2.0
//! The checkout copy, server-authored so no surface can drift it (the same discipline as the
//! auction's `release_question`).
//!
//! Five obligations queued under D81, each a thing the buyer must know BEFORE paying:
//!
//! - **D86** — the buyer's email goes to the seller at settlement.
//! - **D79** — the refusal window's length, computed from the block.
//! - **D89** — the block is the unit; unused time is not refunded.
//! - **D93** — the card is SAVED under an off-session mandate, and the activation charge is
//!   non-refundable.
//! - **D35** — Ever Now warrants nothing about the quality of a seller's work, on the SKU that buys
//!   somebody's working time.
//!
//! A claim carries one line: a claim is a purchase of a board position, final at once.
//!
//! # Every checkout saves the card, so every checkout says so
//!
//! `prepare::prepare` sets `save_instrument: true` unconditionally, which the rail turns into an
//! off-session `setup_future_usage`. D93(a) requires the first purchase to capture "the
//! off-session mandate" and AUP §7.3 requires "a saved method with an **explicit off-session
//! mandate**". "Saved for your future purchases" reads as on-session convenience and is not
//! mandate wording, and any of the three SKUs may be the purchase that captures it. So the mandate
//! is its own sentence on every kind, in the words the ruling asks for.

use ever_now_core::Money;
use ever_now_plugin_auction::engine::{REFUSAL_REFUND_IS_AUTOMATIC, release_window};
use ever_now_plugin_auction::pool;
use time::Duration;

use crate::LEGAL_VERSIONS;
use crate::store::{Kind, Lane};

/// The off-session mandate, stated once and shown on every kind of checkout.
///
/// One string rather than three: the rail is asked to save the instrument on every preparation,
/// so any of the three may be the purchase that captures the mandate. A per-kind variant would be
/// a place for one of them to quietly lose the sentence again.
const MANDATE: &str = "Your card is saved with our payment provider and you authorise Ever Now to \
                       charge it when you are not present: an off-session mandate, and what lets \
                       a bid you place become a purchase after you close the tab. Ever Now never sees \
                       or stores your card number.";

/// The disclosures for one checkout, as the page renders them verbatim.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Disclosures {
    /// The disclosures version displayed (D81).
    pub version: &'static str,
    /// D86: contact disclosure. `None` for kinds with no seller.
    pub contact: Option<String>,
    /// D79: the refusal window. `None` for kinds with no slot.
    pub refusal_window: Option<RefusalWindow>,
    /// D89: the block is the unit. `None` for kinds with no block.
    pub block_is_the_unit: Option<String>,
    /// D35: Ever Now warrants nothing about the quality of what a seller does in the time you bought.
    ///
    /// `None` on the kinds that buy no time — a rank claim buys a board position and the
    /// activation SKU buys an account, and warning about a seller's work on either would be
    /// boilerplate, which is the first failure mode of a disclosure.
    pub quality: Option<String>,
    /// What the card is authorised or charged for, and when.
    pub authorisation: String,
    /// D93 / AUP §7.3: the card is saved under an explicit off-session mandate.
    pub mandate: &'static str,
    /// Whether the charge can come back, in one line.
    pub refundability: String,
}

/// D79's window, stated to the buyer.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RefusalWindow {
    /// Hours after the slot ends.
    pub hours: i64,
    /// The sentence.
    pub text: String,
}

/// Dollars-and-cents for copy: `$68.25`.
#[must_use]
pub fn display(money: Money) -> String {
    let minor = money.minor();
    let sign = if minor < 0 { "-" } else { "" };
    let digits = format!("{:03}", minor.abs());
    let (whole, cents) = digits.split_at(digits.len() - 2);
    if money.currency().code() == "USD" {
        format!("{sign}${whole}.{cents}")
    } else {
        format!("{sign}{whole}.{cents} {}", money.currency().code())
    }
}

fn block_words(block: Duration) -> String {
    let minutes = block.whole_minutes();
    if minutes % 60 == 0 && minutes >= 60 {
        let hours = minutes / 60;
        if hours == 1 {
            "1-hour".to_owned()
        } else {
            format!("{hours}-hour")
        }
    } else {
        format!("{minutes}-minute")
    }
}

/// What a buyer is told a refusal produces — derived from whether the mechanism EXISTS.
///
/// # Why this is not a constant string
///
/// A constant "a refused slot is refunded in full, including the fee" — D76's ruling, word for
/// word, stated at the moment of payment — would promise a refund that is ruled and specified and
/// **not in force**:
/// `dispute_release` records the refusal and freezes the gate, and nothing moves the money yet
/// (`docs/architecture/ledger-and-money-path.md`, "Checkout and refusal"). A
/// promise of an automatic refund that nothing performs is the exact failure this repository's
/// rules name — copy that says money moves when no rail fact says it did.
///
/// So the sentence is chosen by `REFUSAL_REFUND_IS_AUTOMATIC`, which the auction owns because the
/// auction is where a refusal is handled. Neither branch of this is a lie today, and the day the
/// mechanism lands the copy follows it instead of waiting for somebody to remember.
fn refusal_copy() -> String {
    if REFUSAL_REFUND_IS_AUTOMATIC {
        "Tell us inside that window that the time was not given and the full charge, the fee \
         included, is returned to you automatically. Time you won and did not use is not refunded."
            .to_owned()
    } else {
        "Tell us inside that window that the time was not given and the seller is not paid: the \
         full charge, the fee included, is owed back to you and returned when the refusal is \
         settled. Time you won and did not use is not refunded."
            .to_owned()
    }
}

/// D35's no-quality-warranty disclosure, in the canonical words, naming this seller and this block.
///
/// The source of truth is D35 §B — "the short version, bid sheet,
/// above the pay button", which the ruling requires "shown every time, not once", not as a
/// checkbox, and never A/B-tested toward a weaker wording (D35.3: softening it takes a product
/// decision). It is reproduced here sentence for sentence; the only thing dropped is §B's markdown
/// emphasis and its trailing link, because these strings are written into the page as TEXT nodes
/// and the link is furniture the page owns.
///
/// It is here rather than in the web app for the reason every other sentence in this file is: the
/// checkout copy is server-authored so that no surface can drift it, and "no surface" includes the
/// API clients that are not our own page (`/docs/api`, the MCP server). A disclosure that only our
/// web app renders is a disclosure a different client silently drops.
///
/// The placeholders are filled from real data on purpose — the implementation notes in that file
/// call it out: "a disclosure that says 'this seller' reads like boilerplate; one that says a
/// person's name reads like it is about them".
fn no_quality_warranty(seller: &str, block: Duration) -> String {
    format!(
        "You're buying {} of {seller}'s time, not a result. Ever Now doesn't vet sellers or \
         guarantee the quality of their work. If they don't show up, you get your money back; if \
         you're disappointed, that's between you and them. Only buy time from people you've \
         checked out.",
        block_duration_words(block)
    )
}

/// "1 hour", "30 minutes" — the duration as §B's `{duration}` reads in a sentence.
///
/// Distinct from [`block_words`], which produces the ADJECTIVE D89 needs ("the whole 1-hour
/// block"). The same string cannot do both jobs: "You're buying 1-hour of maria's time" is not
/// English, and a disclosure a reader stumbles over is one they stop reading.
fn block_duration_words(block: Duration) -> String {
    let minutes = block.whole_minutes();
    if minutes % 60 == 0 && minutes >= 60 {
        let hours = minutes / 60;
        if hours == 1 {
            "1 hour".to_owned()
        } else {
            format!("{hours} hours")
        }
    } else if minutes == 1 {
        "1 minute".to_owned()
    } else {
        format!("{minutes} minutes")
    }
}

/// The disclosures for a bid on `seller`'s `block`, in `lane`, charged `charged`.
#[must_use]
pub fn for_bid(seller: &str, block: Duration, lane: Lane, charged: Money) -> Disclosures {
    let window = release_window(block);
    let hours = window.whole_hours();
    Disclosures {
        version: LEGAL_VERSIONS.disclosures,
        contact: Some(format!(
            "If you win, your email address is shared with {seller} so they can deliver the time \
             you bought. It is used for this booking only."
        )),
        refusal_window: Some(RefusalWindow {
            hours,
            text: format!(
                // "the refusal window", never "the window": D86 records the naming as a
                // constraint, because D25's settlement window and D79's refusal window are the
                // same number on opposite sides of the slot for the commonest block size.
                "After the slot ends you have {hours} hours to tell us the time was not given. \
                 Silence releases the payment to the seller, and the refusal window cannot be used \
                 before the slot ends."
            ),
        }),
        block_is_the_unit: Some(format!(
            "You are buying the whole {} block. Unused time is not refunded.",
            block_words(block)
        )),
        quality: Some(no_quality_warranty(seller, block)),
        authorisation: match lane {
            Lane::Hold => format!(
                "Your card is authorised for {} now. You are charged only if you win; if you are \
                 outbid the authorisation is released.",
                display(charged)
            ),
            Lane::Capture => format!(
                "Your card is charged {} now. If you are outbid, the full amount is refunded.",
                display(charged)
            ),
        },
        mandate: MANDATE,
        refundability: refusal_copy(),
    }
}

/// The disclosures for a fixed-price purchase of `length` of `seller`'s time, charged `charged`
/// (spec 037 FR-014): the same obligations as a bid — the contact, the refusal window sized by what
/// was bought, the block as the unit, the quality line — with an authorisation that has no outbid,
/// because a purchase is sold the moment it books. `unused` is the quote's own line on time nobody
/// uses; without one it is D89's.
#[must_use]
pub fn for_purchase(
    seller: &str,
    length: Duration,
    lane: Lane,
    charged: Money,
    unused: Option<&str>,
) -> Disclosures {
    let mut disclosures = for_bid(seller, length, lane, charged);
    disclosures.contact = Some(format!(
        "Your email address is shared with {seller} so they can deliver the time you bought. It \
         is used for this booking only."
    ));
    // D89's line, in the words FR-014 rules for the purchase quote.
    disclosures.block_is_the_unit = Some(format!(
        "You are buying the whole {} block. {}",
        block_words(length),
        unused.unwrap_or(ever_now_plugin_auction::fixed::BLOCK_IS_WHAT_YOU_BOUGHT)
    ));
    disclosures.authorisation = match lane {
        Lane::Hold => format!(
            "Your card is authorised for {} now and charged when the purchase is booked, which \
             is at once.",
            display(charged)
        ),
        Lane::Capture => format!("Your card is charged {} now.", display(charged)),
    };
    disclosures
}

/// The disclosures for hours that are used as they are needed (spec 039 FR-027): a purchase's, but for
/// what differs because the seller is paid as the hours are used. A problem can be reported from the
/// first day, a report returns what the seller has not been sent, and `unused` says which of the
/// unused hours come back and when the others expire.
#[must_use]
pub fn for_pool(
    seller: &str,
    length: Duration,
    lane: Lane,
    charged: Money,
    unused: &str,
) -> Disclosures {
    let mut disclosures = for_purchase(seller, length, lane, charged, Some(unused));
    // Its time runs for weeks, so it has the window of the longest blocks.
    let hours =
        release_window(Duration::days(i64::from(*pool::VALIDITY_DAYS.start()))).whole_hours();
    disclosures.refusal_window = Some(RefusalWindow {
        hours,
        text: format!(
            "You can tell us the time was not given from the day your hours start, and up to \
             {hours} hours after the last of them is used or expires. The seller is paid nothing \
             more until that is answered."
        ),
    });
    "The seller is paid for each day's hours after they are reported. If you tell us the time was \
     not given and that stands, everything the seller has not been sent yet is owed back to you, \
     with its part of the fee. What was already sent for hours worked is not refunded."
        .clone_into(&mut disclosures.refundability);
    disclosures
}

/// The disclosures for a trial's fee (spec 040 FR-011): `length` of `seller`'s time, charged
/// `charged`.
///
/// No refusal window, because there is none: the fee is not refundable (D124), and the one way it
/// comes back is the seller calling the trial off before it starts. So the quality line does not
/// borrow D35's "you get your money back" either, which would promise exactly what the line below it
/// says does not happen.
#[must_use]
pub fn for_trial(seller: &str, length: Duration, lane: Lane, charged: Money) -> Disclosures {
    Disclosures {
        version: LEGAL_VERSIONS.disclosures,
        contact: Some(format!(
            "Your email address is shared with {seller} so they can deliver the trial. It is used \
             for this booking only."
        )),
        refusal_window: None,
        block_is_the_unit: Some(format!(
            "You are paying for one {} trial. Unused time is not refunded.",
            block_words(length)
        )),
        quality: Some(format!(
            "You're trying {} of {seller}'s time, not buying a result. Ever Now doesn't vet \
             sellers or guarantee the quality of their work.",
            block_duration_words(length)
        )),
        authorisation: match lane {
            Lane::Hold => format!(
                "Your card is authorised for {} now and charged when the trial is booked, which is \
                 at once.",
                display(charged)
            ),
            Lane::Capture => format!("Your card is charged {} now.", display(charged)),
        },
        mandate: MANDATE,
        refundability: "Verification fee, non-refundable. If the seller cancels the trial before \
                        it starts, you get all of it back."
            .to_owned(),
    }
}

impl Disclosures {
    /// [`for_trial`] when the trial's hours are used as they are needed (spec 040 US5): the one thing
    /// that differs is how long they can be used, and that the others expire.
    #[must_use]
    pub fn for_trial_hours(mut self, length: Duration, days: i16) -> Self {
        self.block_is_the_unit = Some(format!(
            "You are paying for a trial of {}, to use within {days} days of its start. Hours you have \
             not used by then expire and are not refunded.",
            block_duration_words(length)
        ));
        self
    }
}

/// The disclosures for a rank claim.
///
/// `tag` is an `Option` because the checkout row's is: `CheckoutRow::tag` is nullable, and
/// filling the hole with the literal `"this"` before handing it to the sentence
/// `"...on the {tag} board."` would tell the buyer of a claim checkout without a tag that their
/// card was being charged "for today's position on the this board", one line above the pay button.
/// Naming the board is the good version and stays the default; the nameless version reads as
/// English, and the page around it names the board anyway.
#[must_use]
pub fn for_claim(tag: Option<&str>, charged: Money) -> Disclosures {
    let board = match tag {
        Some(tag) => format!("the {tag} board"),
        None => "this board".to_owned(),
    };
    Disclosures {
        version: LEGAL_VERSIONS.disclosures,
        contact: None,
        refusal_window: None,
        block_is_the_unit: None,
        // A claim buys a position on a board, not anybody's working time — there is no quality
        // to warrant here, and a sentence saying Ever Now warrants none would be noise on the one
        // purchase it cannot be about.
        quality: None,
        authorisation: format!(
            "Your card is charged {} now for today's position on {board}.",
            display(charged)
        ),
        mandate: MANDATE,
        refundability: "A claim is a purchase of a board position, final at once. It is not \
                        refunded."
            .to_owned(),
    }
}

/// The disclosures for the Account Activation SKU (D93).
#[must_use]
pub fn for_activation(charged: Money) -> Disclosures {
    Disclosures {
        version: LEGAL_VERSIONS.disclosures,
        contact: None,
        refusal_window: None,
        block_is_the_unit: None,
        // Ever Now's own charge, buying an account rather than a person's time — same reason as the
        // claim above.
        quality: None,
        authorisation: format!(
            "Your card is charged {} now to activate your account.",
            display(charged)
        ),
        mandate: MANDATE,
        refundability: "The activation charge is non-refundable.".to_owned(),
    }
}

/// The disclosures for a checkout of `kind`, from what its row records. `frozen` is the quote a purchase
/// was shown: it says how the sale reaches the seller and what becomes of time nobody uses.
#[must_use]
pub fn for_kind(
    kind: Kind,
    seller: Option<&str>,
    tag: Option<&str>,
    block: Option<Duration>,
    lane: Lane,
    charged: Money,
    frozen: Option<&serde_json::Value>,
) -> Disclosures {
    match kind {
        Kind::Bid => for_bid(
            seller.unwrap_or("the seller"),
            block.unwrap_or(Duration::hours(1)),
            lane,
            charged,
        ),
        Kind::Claim => for_claim(tag, charged),
        Kind::Activation => for_activation(charged),
        Kind::Purchase => {
            let seller = seller.unwrap_or("the seller");
            let length = block.unwrap_or(Duration::hours(1));
            let unused = frozen.and_then(|quote| quote["block_is_what_you_bought"].as_str());
            let is_pool = frozen.is_some_and(|quote| quote["settlement"] == "pool");
            match unused {
                Some(unused) if is_pool => for_pool(seller, length, lane, charged, unused),
                _ => for_purchase(seller, length, lane, charged, unused),
            }
        }
        Kind::Trial => for_trial(
            seller.unwrap_or("the seller"),
            block.unwrap_or(Duration::hours(1)),
            lane,
            charged,
        ),
    }
}

#[cfg(test)]
mod tests {
    use ever_now_core::{Currency, Money};
    use ever_now_plugin_auction::engine::REFUSAL_REFUND_IS_AUTOMATIC;
    use time::Duration;

    use super::{display, for_activation, for_bid, for_claim, for_kind};
    use crate::store::{Kind, Lane};

    #[test]
    fn money_renders_as_dollars_and_cents() {
        assert_eq!(display(Money::from_minor(6_825, Currency::Usd)), "$68.25");
        assert_eq!(display(Money::from_minor(5, Currency::Usd)), "$0.05");
        assert_eq!(display(Money::from_minor(500, Currency::Usd)), "$5.00");
    }

    /// D79: the window is computed from the block — 2 h under 8 h, 24 h at or above — and the
    /// sentence states the number.
    #[test]
    fn the_refusal_window_follows_the_block() {
        let charged = Money::from_minor(6_825, Currency::Usd);
        let hour = for_bid("maria", Duration::hours(1), Lane::Hold, charged);
        assert_eq!(hour.refusal_window.as_ref().map(|w| w.hours), Some(2));
        let day = for_bid("maria", Duration::hours(8), Lane::Capture, charged);
        assert_eq!(day.refusal_window.as_ref().map(|w| w.hours), Some(24));
        assert!(day.refusal_window.unwrap().text.contains("24 hours"));
        // D86: the seller is named; D89: the block is named.
        assert!(hour.contact.as_ref().unwrap().contains("maria"));
        assert!(hour.block_is_the_unit.as_ref().unwrap().contains("1-hour"));
        // D1: the lane decides whether the card is authorised or charged.
        assert!(hour.authorisation.contains("authorised for $68.25"));
        assert!(day.authorisation.contains("charged $68.25 now"));
    }

    /// D35: the no-quality-warranty disclosure is on every purchase of TIME, in the canonical
    /// words, naming this seller and this duration.
    ///
    /// Asserted clause by clause rather than by one `contains`, because the pressure this ruling
    /// anticipates is not deletion — it is softening. Somebody measuring
    /// conversion will one day ask to weaken it, and
    /// weakening it takes a product decision (D35.3). A test that only checked the sentence existed
    /// would stay green through "Ever Now cannot always ensure the quality of a seller's work".
    #[test]
    fn every_purchase_of_time_carries_the_no_quality_warranty() {
        let charged = Money::from_minor(6_825, Currency::Usd);
        let hour = for_bid("maria", Duration::hours(1), Lane::Hold, charged);
        let quality = hour.quality.expect("a bid buys someone's time");
        // §B, clause by clause.
        assert!(
            quality.contains("You're buying 1 hour of maria's time, not a result."),
            "got: {quality}"
        );
        assert!(
            quality
                .contains("Ever Now doesn't vet sellers or guarantee the quality of their work."),
            "got: {quality}"
        );
        assert!(
            quality.contains(
                "If they don't show up, you get your money back; if you're disappointed, that's \
                 between you and them."
            ),
            "got: {quality}"
        );
        assert!(
            quality.contains("Only buy time from people you've checked out."),
            "got: {quality}"
        );
        // The hedges the ruling forbids. "We do not guarantee" must not become "we cannot always
        // ensure" — the file names that exact softening as a mistranslation of the intent.
        for hedge in ["cannot always", "may not", "do our best", "try to"] {
            assert!(
                !quality.contains(hedge),
                "the disclosure has been softened with `{hedge}`: {quality}"
            );
        }

        // The duration reads as a duration, on every rung, because §B puts it inside a sentence.
        let day = for_bid("maria", Duration::hours(8), Lane::Capture, charged)
            .quality
            .expect("a bid buys someone's time");
        assert!(
            day.contains("You're buying 8 hours of maria's time"),
            "got: {day}"
        );
        let short = for_bid("maria", Duration::minutes(30), Lane::Hold, charged)
            .quality
            .expect("a bid buys someone's time");
        assert!(
            short.contains("You're buying 30 minutes of maria's time"),
            "got: {short}"
        );

        // And the control: the two SKUs that buy no seller's time carry none of it. Without this,
        // "the disclosure is present" would also be satisfied by pasting it onto everything, which
        // is the boilerplate the copy's implementation notes warn makes it stop being read.
        assert!(
            for_claim(Some("rust"), charged).quality.is_none(),
            "a rank claim buys a board position, not anyone's time"
        );
        assert!(
            for_activation(charged).quality.is_none(),
            "activation buys an account, not anyone's time"
        );
    }

    #[test]
    fn claims_and_activation_say_they_are_final() {
        let claim = for_claim(Some("rust"), Money::from_minor(2_625, Currency::Usd));
        assert!(claim.refundability.contains("final at once"));
        assert!(claim.contact.is_none(), "a claim reveals no buyer contact");
        let activation = for_activation(Money::from_minor(500, Currency::Usd));
        assert!(activation.refundability.contains("non-refundable"));
        assert!(activation.authorisation.contains("$5.00"));
    }

    /// D93(a) / AUP §7.3: the card is saved under an EXPLICIT off-session mandate, and every SKU
    /// says so — `save_instrument` is unconditional, so any of them may be the purchase that
    /// captures it.
    #[test]
    fn every_kind_states_the_off_session_mandate() {
        let charged = Money::from_minor(500, Currency::Usd);
        for disclosures in [
            for_bid("maria", Duration::hours(1), Lane::Hold, charged),
            for_claim(Some("rust"), charged),
            for_activation(charged),
        ] {
            assert!(
                disclosures.mandate.contains("off-session mandate"),
                "got: {}",
                disclosures.mandate
            );
            assert!(disclosures.mandate.contains("saved"));
        }
    }

    /// The refusal sentence must not promise an unattended refund while the mechanism that would
    /// perform one is not in force. This asserts the PAIRING rather than one branch of it, so the
    /// day `REFUSAL_REFUND_IS_AUTOMATIC` flips, the copy has to flip with it.
    #[test]
    fn the_refusal_copy_matches_the_mechanism_that_exists() {
        let bid = for_bid(
            "maria",
            Duration::hours(1),
            Lane::Hold,
            Money::from_minor(6_825, Currency::Usd),
        );
        if REFUSAL_REFUND_IS_AUTOMATIC {
            assert!(
                bid.refundability.contains("automatically"),
                "got: {}",
                bid.refundability
            );
        } else {
            assert!(
                !bid.refundability.contains("automatic"),
                "the copy promises an automatic refund and nothing performs one: {}",
                bid.refundability
            );
            assert!(
                bid.refundability.contains("the seller is not paid"),
                "got: {}",
                bid.refundability
            );
        }
    }

    /// A claim with no tag on its row still reads as English.
    ///
    /// `CheckoutRow::tag` is nullable. Plugging the hole with the literal `"this"` before
    /// interpolating it into `"...on the {tag} board."` would put "for today's position on the this
    /// board" one line above the pay button, on a page whose entire job is to be believed about
    /// money.
    ///
    /// Both forms are asserted, each the other's control: pinning only the nameless one would
    /// pass on a build that had stopped naming the board at all, which is the more common defect
    /// and the worse one.
    #[test]
    fn a_claim_names_its_board_and_still_reads_as_english_without_one() {
        let charged = Money::from_minor(500, Currency::Usd);

        let named = for_claim(Some("rust"), charged);
        assert_eq!(
            named.authorisation,
            "Your card is charged $5.00 now for today's position on the rust board."
        );

        let nameless = for_claim(None, charged);
        assert_eq!(
            nameless.authorisation,
            "Your card is charged $5.00 now for today's position on this board."
        );
        // The defect itself, named so a reintroduction fails on the sentence rather than on a
        // diff nobody reads.
        assert!(!nameless.authorisation.contains("the this"));
    }

    /// A block and hours used over weeks are different promises: what of the unused time comes back,
    /// when a problem can be reported, and what a report returns.
    #[test]
    fn a_purchase_says_what_becomes_of_time_nobody_uses() {
        let bought = |frozen: Option<serde_json::Value>| {
            for_kind(
                Kind::Purchase,
                Some("northwind"),
                None,
                Some(Duration::hours(10)),
                Lane::Capture,
                Money::from_minor(30_450, Currency::Usd),
                frozen.as_ref(),
            )
        };
        let line = "Unused hours of your first block are refundable within 30 days. Unused hours \
                    expire on 2027-04-04 and are paid to the seller.";
        let hours = bought(Some(serde_json::json!({
            "settlement": "pool", "block_is_what_you_bought": line,
        })));
        assert_eq!(
            hours.block_is_the_unit.unwrap(),
            format!("You are buying the whole 10-hour block. {line}")
        );
        let window = hours.refusal_window.unwrap();
        assert_eq!(window.hours, 24);
        assert!(window.text.contains("from the day your hours start"));
        assert!(!window.text.contains("cannot be used"), "{}", window.text);
        assert!(hours.refundability.contains("has not been sent yet"));
        assert!(!hours.refundability.contains("did not use is not refunded"));

        let block = bought(Some(serde_json::json!({
            "settlement": "block", "block_is_what_you_bought": "No refunds for unused time.",
        })));
        for block in [block, bought(None)] {
            let unit = block.block_is_the_unit.unwrap();
            assert!(unit.contains("No refunds for unused time"), "{unit}");
            assert!(
                block
                    .refusal_window
                    .unwrap()
                    .text
                    .contains("cannot be used")
            );
            assert!(block.refundability.contains("did not use is not refunded"));
        }
    }

    /// `for_kind` passes the row's `tag` through untouched — the seam the defect actually lived
    /// in. `for_claim` could be correct on its own while `for_kind` went on substituting a word
    /// that does not fit the sentence, and this is the only test that would notice.
    #[test]
    fn for_kind_hands_a_claim_its_tag_or_nothing_at_all() {
        let charged = Money::from_minor(500, Currency::Usd);
        let with = for_kind(
            Kind::Claim,
            None,
            Some("rust"),
            None,
            Lane::Capture,
            charged,
            None,
        );
        assert_eq!(
            with.authorisation,
            for_claim(Some("rust"), charged).authorisation
        );

        let without = for_kind(Kind::Claim, None, None, None, Lane::Capture, charged, None);
        assert_eq!(
            without.authorisation,
            for_claim(None, charged).authorisation
        );
        assert!(!without.authorisation.contains("the this"));
    }
}

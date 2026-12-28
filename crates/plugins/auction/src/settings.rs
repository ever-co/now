// SPDX-License-Identifier: Apache-2.0
//! The seller's governed settings matrix (spec 017 US3; D44, D47, D50).
//!
//! # Why this is a server-side projection rather than a form the browser assembles
//!
//! Three of the four rules on this page are rules a browser cannot be trusted with, and the
//! fourth is a rule a browser must not be *asked* to compute:
//!
//! - **Which rungs of the ladder are reachable** is arithmetic (`rate × block ≥ minimum sale`,
//!   D46), and D50's standing rule is that *if a seller-facing rule requires arithmetic to state,
//!   it is the wrong rule*. So the arithmetic happens here, once, and what crosses the wire is an
//!   availability flag with **one fixed reason** attached — the same sentence on every greyed
//!   rung, because a different sentence per rung is a formula in disguise.
//! - **Which fields an open round has frozen** is a fact about auction state (spec 017 US3.2 and
//!   FR-027), and a lock that lives only in a `disabled` attribute is a lock that a deleted
//!   attribute — or a `curl` — walks straight through. The matrix states the lock and
//!   [`refuse_frozen_rewrite`] enforces it on the write path; the disabled control is the
//!   courtesy, not the rule.
//! - **What state the seller's selling is in** (D47's *listed, not auctioned*; D43's *paused*) is
//!   read off the listing and the round together, so the page can never disagree with the market
//!   endpoint a buyer is looking at.
//! - **What each control decides** is D44's ruling in as many words: slot size is *"the seller
//!   choosing which business they are in"*, and it must be an explained choice at the point of
//!   choosing — not a `<select>` with a help page. The copy is server-authored for the same
//!   reason the release question is (`engine::release_question`): a sentence that drifts per
//!   surface is a different product on each surface.
//!
//! # What this module deliberately does NOT do
//!
//! It does not write anything, and it does not decide the *floor* rule — a floor under the
//! minimum sale is refused by both of the API's floor writers (spec 003 US1.3), through the one
//! comparison in [`crate::floor`], which is upstream of everything here. This module only
//! describes and gates.
//!
//! # ⚠️ One thing here is defensible under D50.5 and arguable under D50.6 — an open question
//!
//! The agent ladder's finest rung is six minutes, and it renders with `SlotPreset::label()` —
//! the words "6 minutes". **D50.5** licenses exactly that: *"sub-15-minute granularity available
//! only where the rate can reach [the minimum] — which is exactly the `T_min` finding expressed
//! as a greyed-out option rather than an equation."* **D50.6** says of `T_min` that *"it is never
//! shown as a number; it is the reason certain presets do not exist."* D89 then settled the
//! ladder itself: *"`SixMinutes` stays the agent/hardware-only finest rung."*
//!
//! What this file does is the reading those three support together: the rung **exists for agents
//! and never for humans**, and its consequence line does not state `T_min` as a mechanism limit
//! — there is no sentence "the finest block Ever Now can auction", because THAT would be `T_min`
//! shown as a number with its reason attached. If D50.6 is instead read as removing the
//! rung outright, the change is one entry in `SellerKind::Agent::presets()`.

use ever_now_core::{MinimumSale, Money, Rate, SellerKind, SlotDuration, SlotPreset};
use serde::Serialize;
use time::Duration;

use crate::engine::OpenAuction;
use crate::store::ListingRow;

/// What the seller's selling is doing right now.
///
/// The three states a seller can be in with a listing, plus the one before there is a listing at
/// all. `ListedNotAuctioned` is D47's shape — *"no auction, just a listing and a link"* — reached
/// here for the ordinary reason rather than the economic one: the listing is live and buyable and
/// **nobody has bid yet**, so there is no round. The seller's page, rank and links are live
/// throughout, which is the half of D47 worth saying out loud on a dashboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SaleState {
    /// No listing exists yet — nothing is on sale and nothing is frozen.
    Unlisted,
    /// Listed and buyable; no round is open. A first bid opens one on the next slot.
    ListedNotAuctioned,
    /// A round is open on the next slot and people may be bidding in it.
    Auctioned,
    /// D43: not selling right now. Rank, links and history stay live; the buy path is off.
    Paused,
}

impl SaleState {
    /// The sentence under the state name. Server-authored, for the reason the module note gives.
    #[must_use]
    pub const fn note(self) -> &'static str {
        match self {
            Self::Unlisted => {
                "You have not listed any time yet. Your page, rank and links work without one, \
                 but listing is what makes time buyable."
            }
            Self::ListedNotAuctioned => {
                "Listed, not auctioned. Your time is buyable and your page, rank and links are \
                 live; nobody has bid, so no round is running. The first bid opens a round on \
                 your next slot."
            }
            Self::Auctioned => {
                "A round is open on your next slot. Its terms are the ones its bidders were \
                 shown, and they stay that way until it closes."
            }
            Self::Paused => {
                "Paused. Nothing is buyable, and your page, rank, links and history stay exactly \
                 as they are."
            }
        }
    }
}

/// One rung of the fixed round ladder (D50), as the picker renders it.
#[derive(Debug, Clone, Serialize)]
pub struct Rung {
    /// The block length in whole minutes — the wire value the listing form posts back.
    pub minutes: i64,
    /// `SlotPreset::label()`, so the ladder is spelled one way everywhere.
    pub label: &'static str,
    /// Whether the seller's rate can lift this rung to the minimum sale.
    pub available: bool,
    /// The ONE fixed reason, present exactly when `available` is false (D50, D44.4 as replaced).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// D44: what choosing this rung does to the seller's business, in their own terms.
    pub explain: &'static str,
}

/// One governed field (spec 017 FR-023: value, edit capability, lock reason, effective time).
#[derive(Debug, Clone, Serialize)]
pub struct Field {
    /// The stable key a form and a test address it by.
    pub key: &'static str,
    /// What the seller reads above the control.
    pub label: &'static str,
    /// The current value, already in the shape the form posts back.
    pub value: serde_json::Value,
    /// Whether the seller may change it right now.
    pub editable: bool,
    /// Why not — present exactly when `editable` is false.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock_reason: Option<String>,
    /// When a change to this field takes effect. Never "immediately" for a term a round owns.
    pub effective: &'static str,
    /// D44: what this control decides. Never a bare label.
    pub explain: &'static str,
    /// The ladder, on the one field that has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rungs: Option<Vec<Rung>>,
}

/// The whole matrix for one seller.
#[derive(Debug, Clone, Serialize)]
pub struct Settings {
    /// Whose settings these are — the session's handle, never a path parameter.
    pub handle: String,
    /// The seller kind whose ladder was rendered (D54). Present so a reader can tell a human
    /// ladder from an agent one without inferring it from which rungs happen to be there.
    pub kind: SellerKind,
    /// What the selling is doing right now.
    pub sale_state: SaleState,
    /// The sentence under it.
    pub sale_state_note: &'static str,
    /// The floor every rung is measured against (D55's $5), in minor units.
    pub minimum_sale_minor: i64,
    /// The currency the values above are in.
    pub currency: &'static str,
    /// The governed fields.
    pub fields: Vec<Field>,
}

/// The lock reason a running round puts on its own terms.
///
/// One sentence, shared by every frozen field, for the same reason the greyed rungs share one:
/// four different sentences for one cause read as four different rules.
const ROUND_LOCK: &str = "a round is open on your next slot. Its block, floor, start delay and \
                          payment terms are the ones its bidders were shown, and they unlock when \
                          it closes";

/// D44's consequence line for each rung, written in the seller's own terms.
///
/// The three the ruling wrote down are quoted almost verbatim; the rest are written to the same
/// shape — what kind of market you are in, and what you are promising about starting.
const fn rung_explain(preset: SlotPreset) -> &'static str {
    match preset {
        SlotPreset::SixMinutes => {
            "6 minutes: constant, tiny transactions, priced per call rather than per \
             conversation. You must be able to start within six minutes, so this rung is for \
             agents and hardware that are genuinely always on."
        }
        SlotPreset::QuarterHour => {
            "15 minutes: quick answers, many of them. You stay near the top of the boards \
             because you transact often, and you must be able to start within a quarter hour."
        }
        SlotPreset::HalfHour => {
            "30 minutes: a real conversation, still frequent. Start within half an hour."
        }
        SlotPreset::Hour => {
            "Hour: many buyers, frequent auctions, you stay visible on the boards. You must be \
             able to start within an hour."
        }
        SlotPreset::Day => "Day: fewer, larger deals. Start within a day.",
        SlotPreset::Week => {
            "Week: a handful of substantial commitments a year. One buyer holds a working week \
             of your time, and you must be able to start within a week."
        }
        SlotPreset::Month => {
            "Month: a small number of big commitments. One buyer can hold you for months at a \
             time, and your profile will show as unavailable to everyone else while they do."
        }
        // `SlotPreset` is `#[non_exhaustive]`, so a rung can arrive from `ever_now_core` without
        // passing through this file. Saying so is better than a plausible generic sentence: D44
        // ruled that this control is an explained choice, and a rung explained by a placeholder
        // is exactly the `<select>` the ruling refuses. The text is deliberately conspicuous.
        _ => {
            "This block length has no consequence line written for it yet. Slot size decides \
             which market you are in and how fast you must start, so do not choose this one until \
             it says what it does."
        }
    }
}

/// Money as a person reads it: `$5.00`.
///
/// The reason string is built from the configured minimum rather than written out, so the day
/// D55's number moves the sentence moves with it. A literal "$5" here would be a ruling copied
/// into a string.
fn money(amount: Money) -> String {
    let minor = amount.minor();
    let sign = if minor < 0 { "-" } else { "" };
    let digits = format!("{:03}", minor.abs());
    let (whole, cents) = digits.split_at(digits.len() - 2);
    if amount.currency().code() == "USD" {
        format!("{sign}${whole}.{cents}")
    } else {
        format!("{sign}{whole}.{cents} {}", amount.currency().code())
    }
}

/// Whole minutes of a duration, saturating rather than panicking on a nonsense row.
fn minutes_of(duration: Duration) -> i64 {
    duration.whole_minutes()
}

/// The seller's implied rate: what they charge for the block they currently sell.
///
/// A listing stores a block and a floor, not a rate — the rate is the quote behind them (doc
/// `slots-and-pricing.md`: *pricing granularity is free; the purchasable block carries the
/// floor*). Deriving it here rather than storing a second number is what keeps the two from ever
/// disagreeing.
fn rate_of(listing: &ListingRow) -> Option<Rate> {
    let nanos = listing.block.whole_nanoseconds();
    let period = SlotDuration::from_nanos(nanos).ok()?;
    Rate::new(listing.floor, period).ok()
}

/// The ladder for a seller, greyed where their rate cannot reach the minimum sale.
///
/// With no listing there is no rate, and therefore nothing that could honestly be greyed: every
/// rung comes back available. That is not a loophole — the floor is enforced on the SALE at
/// listing time (spec 003 US1.3), so a first listing that cannot clear it is refused there with
/// its own reason. Greying a rung against a rate that does not exist would be inventing a fact.
///
/// # Why `kind` is here, and why it produces no refusal
///
/// D50 §1 lists **presets** first among the things a seller kind drives, and D89 settled the two
/// ends: `SixMinutes` is the agent/hardware rung, humans start at `QuarterHour`,
/// and week and month are the human end (`docs/product/slots-and-pricing.md`). Handing every
/// seller `SlotPreset::ALL` would offer a human a six-minute rung and an agent a working month,
/// both of which the doc table rules out.
///
/// What `kind` must never do is refuse: `market::upsert_listing` reads no kind at all, so a block
/// posted straight to the API is judged only by whether the sale reaches the minimum. That
/// asymmetry is the ruling, not an oversight, and `crates/api/tests/listing_rules.rs` pins it.
#[must_use]
pub fn ladder(kind: SellerKind, listing: Option<&ListingRow>, minimum: MinimumSale) -> Vec<Rung> {
    let rate = listing.and_then(rate_of);
    let reason = format!(
        "needs a higher rate to reach the {} minimum sale",
        money(minimum.amount())
    );
    kind.presets()
        .into_iter()
        .map(|preset| {
            // `clears` errors only on a currency mismatch or an overflow; either way the honest
            // answer for a picker is "we cannot say this is reachable", never a silent yes.
            let available =
                rate.is_none_or(|rate| minimum.clears(rate, preset.duration()).unwrap_or(false));
            Rung {
                // Nanoseconds to whole minutes. `try_from` rather than a cast: a rung whose
                // duration does not fit an `i64` is a bug in the ladder, and 0 is the value that
                // makes it visible instead of silently wrapping into a plausible number.
                minutes: i64::try_from(preset.duration().nanos() / 60_000_000_000).unwrap_or(0),
                label: preset.label(),
                available,
                reason: if available {
                    None
                } else {
                    Some(reason.clone())
                },
                explain: rung_explain(preset),
            }
        })
        .collect()
}

/// The matrix for one seller.
///
/// `round` is the seller's open round, if any — the same value `store::open_round` returns, so
/// this projection and the market endpoint a buyer reads are looking at one fact. `kind` is the
/// seller's declared kind (D54), which decides which rungs they are shown and nothing else.
#[must_use]
pub fn settings(
    handle: &str,
    kind: SellerKind,
    listing: Option<&ListingRow>,
    round: Option<&OpenAuction>,
    minimum: MinimumSale,
) -> Settings {
    let sale_state = match (listing, round) {
        (None, _) => SaleState::Unlisted,
        (Some(listing), _) if listing.paused => SaleState::Paused,
        (Some(_), Some(_)) => SaleState::Auctioned,
        (Some(_), None) => SaleState::ListedNotAuctioned,
    };
    Settings {
        handle: handle.to_owned(),
        kind,
        sale_state,
        sale_state_note: sale_state.note(),
        minimum_sale_minor: minimum.amount().minor(),
        currency: minimum.amount().currency().code(),
        fields: governed_fields(kind, listing, round.is_some(), minimum),
    }
}

/// The five governed fields, in the order the page renders them.
///
/// Split out of [`settings`] only for length; the two belong together and neither is meaningful
/// alone.
fn governed_fields(
    kind: SellerKind,
    listing: Option<&ListingRow>,
    frozen: bool,
    minimum: MinimumSale,
) -> Vec<Field> {
    let lock = |frozen: bool| {
        if frozen {
            Some(ROUND_LOCK.to_owned())
        } else {
            None
        }
    };
    // A term a round owns takes effect only once that round closes; otherwise the next slot.
    let term_effective = if frozen {
        "when the open round closes, on the slot after it"
    } else {
        "your next slot, never the one being bid on"
    };

    let block_minutes = listing.map_or(60, |listing| minutes_of(listing.block));
    let floor_minor = listing.map(|listing| listing.floor.minor());
    let lead_minutes = listing.map_or(0, |listing| minutes_of(listing.lead_offset));
    let escrow = listing.is_some_and(|listing| listing.escrow);
    let paused = listing.is_some_and(|listing| listing.paused);

    vec![
        Field {
            key: "block",
            label: "Block: how much time one sale is",
            value: serde_json::json!(block_minutes),
            editable: !frozen,
            lock_reason: lock(frozen),
            effective: term_effective,
            explain: "The single most consequential setting you have. It decides how fast you must be \
                 able to start after winning, which market you appear in and who you compete \
                 with, how often you transact and therefore how visible you stay, and whether one \
                 buyer can hold you for a long period. You are not picking a label here; you are \
                 picking which business you are in.",
            rungs: Some(ladder(kind, listing, minimum)),
        },
        Field {
            key: "floor",
            label: "Floor: the least a block may sell for",
            value: floor_minor.map_or(serde_json::Value::Null, |minor| serde_json::json!(minor)),
            editable: !frozen,
            lock_reason: lock(frozen),
            effective: term_effective,
            explain: const_str_floor(),
            rungs: None,
        },
        Field {
            key: "lead",
            label: "Start after: how long you get before a won slot begins",
            value: serde_json::json!(lead_minutes),
            editable: !frozen,
            lock_reason: lock(frozen),
            effective: term_effective,
            explain: "A ceiling on your own preparation time, never a target: a won slot starts this \
                 long after the auction closes and after the slots you have already sold. It \
                 cannot exceed one block: promising to start within an hour is what selling \
                 hours means.",
            rungs: None,
        },
        Field {
            key: "escrow",
            label: "Get paid after the work",
            value: serde_json::json!(escrow),
            editable: !frozen,
            lock_reason: lock(frozen),
            effective: term_effective,
            explain: "With this on, the buyer's money is held at the sale and settles to you once they \
                 confirm the time happened. It is the setting a cautious first-time buyer looks \
                 for, and it costs you the wait. With it off, a sale settles immediately.",
            rungs: None,
        },
        Field {
            key: "paused",
            label: "Not selling right now",
            value: serde_json::json!(paused),
            // Deliberately NOT frozen by a round: pausing does not rewrite a term anybody bid on.
            // An open round runs to its close either way — what pausing stops is the NEXT one.
            editable: listing.is_some(),
            lock_reason: if listing.is_some() {
                None
            } else {
                Some("there is nothing to pause until you list some time".to_owned())
            },
            effective: "immediately, for the next round. An open round still runs to its close",
            explain: "Turns off the buy path and nothing else. Your page, your rank on today's boards, \
                 your links and your history stay exactly where they are, and a visitor sees that \
                 you are not selling rather than that you are gone.",
            rungs: None,
        },
    ]
}

/// The floor field's D44 copy, kept out of the literal above only for line length.
const fn const_str_floor() -> &'static str {
    "The lowest price one block of your time can sell for, and the price a buy-now pays. It only \
     ever goes up on its own: a sale above it raises it for the next round, and lowering it again \
     is a decision you make deliberately. Every sale on Ever Now has a minimum, so a floor under it \
     is refused. Your page, rank and links stay live either way."
}

/// The terms an open round has frozen, compared against what a seller just submitted.
///
/// # Errors
/// [`ever_now_core::EverNowError::Invalid`] naming the open round, when a round is open **and** any
/// of its four terms would change. A submission that changes nothing is allowed through: a seller
/// who opens the form and presses save has not rewritten anything, and refusing that would be a
/// lock on the button rather than on the terms.
///
/// # Why the comparison is against the LISTING and not against the round
///
/// The round holds a snapshot; the listing holds what the seller last said. A seller editing
/// mid-round is editing the listing, so "did you change anything" is a question about the listing
/// row. Comparing against the round instead would refuse a seller who is merely re-saving an edit
/// they legitimately made before the round opened.
pub fn refuse_frozen_rewrite(
    listing: Option<&ListingRow>,
    round: Option<&OpenAuction>,
    block: Duration,
    floor: Money,
    lead: Duration,
    escrow: bool,
) -> ever_now_core::Result<()> {
    let (Some(round), Some(listing)) = (round, listing) else {
        return Ok(());
    };
    let unchanged = listing.block == block
        && listing.floor.minor() == floor.minor()
        && listing.floor.currency() == floor.currency()
        && listing.lead_offset == lead
        && listing.escrow == escrow;
    if unchanged {
        return Ok(());
    }
    Err(ever_now_core::EverNowError::invalid(format!(
        "{ROUND_LOCK} (round {})",
        round.id
    )))
}

/// Refuses a change of the listing's MODE or a fixed price's terms while a round is open (spec 037
/// FR-003, A5) — with the round's own lock sentence, because the switch would rewrite what the
/// round's bidders were shown: an auction they are bidding in. An identical re-save passes; after
/// the round closes the switch applies to the next sale.
///
/// # Errors
/// [`ever_now_core::EverNowError::Invalid`] naming the round, as [`refuse_frozen_rewrite`] does.
pub fn refuse_frozen_pricing(
    listing: Option<&ListingRow>,
    round: Option<&OpenAuction>,
    pricing: &crate::fixed::Pricing,
) -> ever_now_core::Result<()> {
    let (Some(round), Some(listing)) = (round, listing) else {
        return Ok(());
    };
    if &listing.pricing == pricing {
        return Ok(());
    }
    Err(ever_now_core::EverNowError::invalid(format!(
        "{ROUND_LOCK} (round {})",
        round.id
    )))
}

#[cfg(test)]
mod tests {
    use super::{ROUND_LOCK, ladder, money, rung_explain};
    use ever_now_core::{Currency, MinimumSale, Money, SellerKind, SlotPreset};

    #[test]
    fn the_greyed_reason_carries_the_configured_minimum_not_a_literal() {
        // The point of the format: move the ruling's number and the sentence follows. A hard-coded
        // "$5" would keep saying $5 on the day D55 is amended, which is the failure this shape
        // exists to prevent.
        let five = MinimumSale::new(Money::from_minor(500, Currency::Usd));
        let ten = MinimumSale::new(Money::from_minor(1_000, Currency::Usd));
        assert_eq!(money(five.amount()), "$5.00");
        assert_eq!(money(ten.amount()), "$10.00");
    }

    #[test]
    fn a_seller_without_a_listing_has_nothing_to_grey() {
        // There is no rate yet, so no rung can honestly be called out of reach. The floor is
        // enforced on the first listing instead, which is where the seller learns the number.
        let rungs = ladder(SellerKind::Human, None, MinimumSale::d55_usd());
        assert_eq!(
            rungs.len(),
            SellerKind::Human.presets().len(),
            "the ladder is the kind's fixed list, not derived from a rate"
        );
        assert!(
            rungs
                .iter()
                .all(|rung| rung.available && rung.reason.is_none())
        );
    }

    /// D50 §1 / D89: the rendered ladder is the seller kind's ladder, both ends of it.
    ///
    /// The control is that the two ladders are compared against each other rather than against a
    /// constant — a `ladder` that ignored its `kind` argument would return identical lists and
    /// fail here, and one that returned nothing would fail the `first()` assertions.
    #[test]
    fn each_kind_is_shown_its_own_ladder_and_not_the_whole_preset_list() {
        let minimum = MinimumSale::d55_usd();
        let human: Vec<_> = ladder(SellerKind::Human, None, minimum)
            .into_iter()
            .map(|rung| rung.minutes)
            .collect();
        let agent: Vec<_> = ladder(SellerKind::Agent, None, minimum)
            .into_iter()
            .map(|rung| rung.minutes)
            .collect();
        assert_eq!(
            human,
            vec![15, 30, 60, 480, 2_400, 10_560],
            "the human ladder (D53)"
        );
        assert_eq!(
            agent,
            vec![6, 15, 30, 60, 480],
            "the agent ladder (D50.5, D89)"
        );
        assert!(
            !human.contains(&6),
            "a human is never offered the six-minute rung"
        );
        assert!(
            !agent.contains(&10_560),
            "an agent is never offered a working month"
        );
    }

    /// D50.6: `T_min` is never shown as a number *with its reason attached*.
    ///
    /// The six-minute rung exists for agents (D50.5, D89), so its label is a block length like
    /// any other. What its consequence line must not do is state the auction-mechanism floor —
    /// "the finest block Ever Now can auction" was `T_min` published, which D50.6 forbids.
    #[test]
    fn the_finest_rung_does_not_publish_the_mechanism_floor() {
        let copy = rung_explain(SlotPreset::SixMinutes);
        for leak in ["finest", "shortest", "smallest", "cannot auction", "T_min"] {
            assert!(
                !copy.to_lowercase().contains(leak),
                "D50.6: the rung publishes the mechanism floor via `{leak}` — got: {copy}"
            );
        }
        // The control: it still SAYS something, and something specific to this rung. An empty
        // string would pass every assertion above and fail D44.
        assert!(
            copy.len() > 60,
            "D44: every rung explains what it decides — got: {copy}"
        );
        assert_ne!(copy, rung_explain(SlotPreset::Hour));
    }
    #[test]
    fn the_lock_sentence_names_all_four_frozen_terms() {
        // One sentence covers four fields, so it has to actually mention them — a lock that said
        // only "a round is open" would leave the seller guessing which control went grey.
        for term in ["block", "floor", "start delay", "payment terms"] {
            assert!(ROUND_LOCK.contains(term), "the lock omits `{term}`");
        }
    }
}

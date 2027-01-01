// SPDX-License-Identifier: Apache-2.0
//! Fixed-price listings (spec 037; ruling D122, which amends D9 for them).
//!
//! A listing is sold either by **auction** — the floor, the D9 ratchet, one open round per seller
//! — or at a **fixed price**: an hourly list price, the
//! one-block offer at that price, and up to five hour-block offers ("10 hours", "20 hours") each
//! with a discount the seller chooses. A buyer takes an offer; the price is the seller's,
//! never the buyer's.
//!
//! # The standard price beside a minimum bid (spec 049, D129)
//!
//! An auction listing may carry an hourly list price too. There it is the seller's **standard
//! price**: what an hour of their time normally costs, shown beside the floor so a buyer sees what a
//! bid is measured against. It sells nothing by itself. The floor, the ratchet and the rounds are the
//! auction's, untouched, and hour-block offers and billing modes still belong to a fixed price.
//!
//! # What a fixed price is NOT
//!
//! - It is not ratcheted. A fixed-price sale never writes the floor, the pending reset or the list
//!   price ([`crate::store::record_sale`] reads the mode off the row it updates). "Last sold at"
//!   stays the price of the last sale, as history (D9 rule 2).
//! - It is not an auction. No round opens on a fixed-price listing, so nothing closes one.
//! - It is not metered by itself. A purchase is ONE block sale — one capture, one slot whose length is
//!   the offer's hours (or the listing's block) — settled and transferred exactly as a buy-now (D89:
//!   the block is the unit). A listing that sells pools is paid out as its hours are reported
//!   ([`crate::pool`]).
//!
//! # Exact money
//!
//! Every derived price is computed in exact decimal (`rust_decimal`, D72), never in floating point:
//! an offer's price is `floor_to_minor(hours × list price × (1 − discount))` — rounded DOWN, so a
//! discount never costs the buyer more than its stated percentage (FR-008, OP-037-2) — and the
//! one-block offer is the same formula at the block's length with no discount. Fees are computed on
//! that price as on any sale (D115) and rounded UP (D72 2.6) by the fee schedule, never here.
//!
//! # Nothing here reads `kind`
//!
//! A team's billing mode is validated against the members' RATES, handed in by the composition
//! root (D50 §1): "Billed per member" is refused for missing rates or for the settlement it needs,
//! never because of what a member is. Concurrency is handed in the same way (FR-017): this plugin
//! reads no profile table (constitution I).

use ever_now_core::{Currency, EverNowError, MinimumSale, Money, Result};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;
use serde_json::{Value, json};
use time::Duration;

/// The most hour-block offers one listing carries, beside the one-block offer (OP-037-3).
pub const MAX_HOUR_OFFERS: usize = 5;
/// The largest discount a seller may set on an offer: 90 % (OP-037-3), in basis points.
pub const MAX_DISCOUNT_BPS: i32 = 9_000;
/// The longest hour block an offer may be.
pub const MAX_OFFER_HOURS: i32 = 1_000;
/// Basis points in one whole.
const BPS: i64 = 10_000;
/// Seconds in an hour: the list price's denominator.
const HOUR_SECONDS: i64 = 3_600;

/// D89's checkout line, on every purchase quote (FR-014).
pub const BLOCK_IS_WHAT_YOU_BOUGHT: &str =
    "No refunds for unused time; the block is what you bought.";

/// The sentence a `per_member` write is refused with until pool settlement exists (US4.2).
pub const PER_MEMBER_NOT_AVAILABLE: &str = "Billed per member charges each member's own minutes, \
                                            which needs usage reports — not available yet";

/// Whether a listing can be billed per member, which is metered by its own definition (Q-T2, FR-020).
/// It cannot yet: a pool settles at one rate ([`crate::pool`], spec 039), and a report over two
/// members' rates does not say how its minutes split between them.
pub const POOL_SETTLEMENT_AVAILABLE: bool = false;

/// How a listing is sold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ListingMode {
    /// Today's market: floor, ratchet, rounds (D9, D74 §2.11).
    #[default]
    Auction,
    /// A list price and its offers; no ratchet (D122), no rounds.
    FixedPrice,
}

impl ListingMode {
    /// The stored and wire spelling.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::Auction => "auction",
            Self::FixedPrice => "fixed_price",
        }
    }

    /// Parses the stored or wire spelling; `None` for anything else.
    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        [Self::Auction, Self::FixedPrice]
            .into_iter()
            .find(|mode| mode.token() == token)
    }
}

/// How a team's list price is meant (spec 037 FR-018, Q-T2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BillingMode {
    /// The list price is the sum of the members' own rates; pool settlement only (Feature 039).
    PerMember,
    /// The list price is one rate for the team.
    TeamRate,
}

impl BillingMode {
    /// The stored and wire spelling.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::PerMember => "per_member",
            Self::TeamRate => "team_rate",
        }
    }

    /// Parses the stored or wire spelling; `None` for anything else.
    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        [Self::PerMember, Self::TeamRate]
            .into_iter()
            .find(|mode| mode.token() == token)
    }

    /// The badge and its one sentence, identical on every surface (FR-021, D62, D73) — under the
    /// settlement the listing has. `None` for a mode that settlement cannot honour: "Billed per
    /// member" promises that idle members cost nothing, which only metering can keep.
    #[must_use]
    pub const fn badge(self, pool_settlement: bool) -> Option<(&'static str, &'static str)> {
        match (self, pool_settlement) {
            (Self::TeamRate, false) => Some((
                "Billed as a team",
                "One team rate per hour of the team's time you book.",
            )),
            (Self::TeamRate, true) => Some((
                "Billed as a team",
                "One team rate per hour; an hour counts whenever at least one member is working.",
            )),
            (Self::PerMember, true) => Some((
                "Billed per member",
                "Each member's own hourly rate, only for the minutes that member works; idle \
                 members cost nothing.",
            )),
            (Self::PerMember, false) => None,
        }
    }
}

/// A billing mode as every surface carries it (FR-021): `{mode, badge, sentence}`, with the badge
/// and sentence `null` where the settlement cannot honour the mode, and `null` for no mode at all.
/// One function, so the market, the frozen quote, the receipt and the board rows cannot drift.
///
/// `pool_settlement` is the settlement of what is described — the listing, or the purchase the
/// quote freezes — never [`POOL_SETTLEMENT_AVAILABLE`]: once pools exist, a block-settled purchase
/// still has to carry the block sentence, and a frozen quote carries it for good.
#[must_use]
pub fn billing_json(mode: Option<BillingMode>, pool_settlement: bool) -> Value {
    mode.map_or(Value::Null, |mode| {
        let badge = mode.badge(pool_settlement);
        json!({
            "mode": mode.token(),
            "badge": badge.map(|(label, _)| label),
            "sentence": badge.map(|(_, sentence)| sentence),
        })
    })
}

/// One hour-block offer as the seller sets it: so many hours at so much off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HourOffer {
    /// The block's length in whole hours (1–1000).
    pub hours: i32,
    /// The seller's discount, basis points (0–9000).
    pub discount_bps: i32,
}

/// A listing's pricing terms: its mode and, for a fixed price, the list price, offers and billing
/// mode. What the listing write stores wholesale (FR-023) and what an open round freezes (FR-003).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Pricing {
    /// How the listing is sold.
    pub mode: ListingMode,
    /// The hourly list price: what a fixed price sells at or, on an auction listing, the standard
    /// price shown beside the floor (spec 049). `None` on an auction that states none.
    pub list_price: Option<Money>,
    /// The hour-block offers, in the seller's order (fixed price only).
    pub offers: Vec<HourOffer>,
    /// How a team's list price is meant (fixed price only).
    pub billing_mode: Option<BillingMode>,
}

impl Pricing {
    /// An auction listing's pricing: nothing beyond the floor.
    #[must_use]
    pub fn auction() -> Self {
        Self::default()
    }
}

/// Which offer a buyer takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Offer {
    /// One block of the listing's own length at list price.
    Block,
    /// One of the hour-block offers, named by its hours.
    Hours(i32),
}

impl Offer {
    /// The wire spelling: `block` or `hours:<n>`.
    #[must_use]
    pub fn token(self) -> String {
        match self {
            Self::Block => "block".to_owned(),
            Self::Hours(hours) => format!("hours:{hours}"),
        }
    }

    /// Parses the wire spelling exactly; `None` for anything else.
    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        if token == "block" {
            return Some(Self::Block);
        }
        let hours = token.strip_prefix("hours:")?;
        // Digits only: `hours:+10` and `hours: 10` are not spellings anybody was shown.
        if hours.is_empty() || !hours.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let hours: i32 = hours.parse().ok()?;
        (1..=MAX_OFFER_HOURS)
            .contains(&hours)
            .then_some(Self::Hours(hours))
    }
}

/// One offer, priced: what a buyer would be charged for it before fees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PricedOffer {
    /// Which offer.
    pub offer: Offer,
    /// The hours, for an hour block; `None` for the one-block offer.
    pub hours: Option<i32>,
    /// How much time the buyer gets.
    pub length: Duration,
    /// The discount applied, basis points.
    pub discount_bps: i32,
    /// The hourly list price it was priced from.
    pub list_price: Money,
    /// The price, rounded down to the minor unit.
    pub price: Money,
}

impl PricedOffer {
    /// The offer as the market read, the listing read and MCP carry it.
    #[must_use]
    pub fn to_json(&self, minimum: MinimumSale) -> Value {
        let reachable = !crate::floor::below_minimum_sale(self.price.minor(), minimum);
        json!({
            "offer": self.offer.token(),
            "hours": self.hours,
            "block_minutes": self.length.whole_minutes(),
            "discount_bps": self.discount_bps,
            "price_minor": self.price.minor(),
            "currency": self.price.currency().code(),
            "available": reachable,
            // The one fixed sentence a greyed offer carries (D50, D55): never a computed minimum.
            "reason": (!reachable).then(|| below_minimum_sentence(minimum)),
        })
    }
}

/// D55's refusal for an offer that cannot reach the minimum sale, in the seller's words.
#[must_use]
pub fn below_minimum_sentence(minimum: MinimumSale) -> String {
    format!(
        "every offer must reach the {} minimum sale. Raise the list price, lengthen the block or \
         lower the discount, and save again. Your profile stays listed and your links stay live \
         in the meantime.",
        minimum.amount().to_display()
    )
}

/// `floor_to_minor(length/hour × list price × (1 − discount))`, exactly (FR-008).
///
/// Computed in `rust_decimal` on whole seconds: the block ladder has no sub-second rung, and a
/// month's 176 hours × the largest list price × 10 000 stays far inside the 96-bit mantissa. The
/// one division (by `3600 × 10 000`) can leave a repeating decimal; its error is in the 28th digit,
/// while the distance from any non-integer quotient to the next whole unit is at least
/// `1/36 000 000` — so rounding down lands on the exact floor.
///
/// # Errors
/// [`EverNowError::Money`] for a negative input or an arithmetic overflow; [`EverNowError::Invalid`] for
/// a length that is not a whole number of seconds.
pub fn offer_price(list_price: Money, length: Duration, discount_bps: i32) -> Result<Money> {
    if list_price.minor() <= 0 || length <= Duration::ZERO {
        return Err(EverNowError::money(
            "an offer needs a positive price and length",
        ));
    }
    if !(0..=MAX_DISCOUNT_BPS).contains(&discount_bps) {
        return Err(EverNowError::money(
            "a discount is between 0 and 90 percent",
        ));
    }
    if length.subsec_nanoseconds() != 0 {
        return Err(EverNowError::invalid("an offer's length is whole seconds"));
    }
    let overflow = || EverNowError::money("an offer's price overflows");
    let keep = BPS - i64::from(discount_bps);
    let numerator = Decimal::from(list_price.minor())
        .checked_mul(Decimal::from(length.whole_seconds()))
        .and_then(|value| value.checked_mul(Decimal::from(keep)))
        .ok_or_else(overflow)?;
    let price = numerator
        .checked_div(Decimal::from(HOUR_SECONDS * BPS))
        .ok_or_else(overflow)?
        .floor()
        .to_i64()
        .ok_or_else(overflow)?;
    Ok(Money::from_minor(price, list_price.currency()))
}

/// Prices one offer of a listing with list price `list_price`, block `block` and hour offers
/// `offers`. `Ok(None)` when the listing does not carry that offer.
///
/// # Errors
/// As [`offer_price`].
pub fn price_offer(
    list_price: Money,
    block: Duration,
    offers: &[HourOffer],
    offer: Offer,
) -> Result<Option<PricedOffer>> {
    match offer {
        Offer::Block => Ok(Some(PricedOffer {
            offer,
            hours: None,
            length: block,
            discount_bps: 0,
            list_price,
            price: offer_price(list_price, block, 0)?,
        })),
        Offer::Hours(hours) => {
            let Some(found) = offers.iter().find(|candidate| candidate.hours == hours) else {
                return Ok(None);
            };
            let length = Duration::hours(i64::from(hours));
            Ok(Some(PricedOffer {
                offer,
                hours: Some(hours),
                length,
                discount_bps: found.discount_bps,
                list_price,
                price: offer_price(list_price, length, found.discount_bps)?,
            }))
        }
    }
}

/// Every offer of a listing, the one-block offer first, then the hour blocks in the seller's order.
///
/// # Errors
/// As [`offer_price`].
pub fn priced_offers(
    list_price: Money,
    block: Duration,
    offers: &[HourOffer],
) -> Result<Vec<PricedOffer>> {
    let mut priced = Vec::with_capacity(offers.len() + 1);
    if let Some(one) = price_offer(list_price, block, offers, Offer::Block)? {
        priced.push(one);
    }
    for offer in offers {
        if let Some(found) = price_offer(list_price, block, offers, Offer::Hours(offer.hours))? {
            priced.push(found);
        }
    }
    Ok(priced)
}

/// What one block of `block` costs at the standard price of an auction listing (spec 049 FR-003):
/// the figure a floor or a minimum bid for that same block is compared with. `None` for a listing
/// that states no standard price.
///
/// # Errors
/// As [`offer_price`].
pub fn standard_block_price(pricing: &Pricing, block: Duration) -> Result<Option<Money>> {
    pricing
        .list_price
        .map(|list_price| offer_price(list_price, block, 0))
        .transpose()
}

/// The rules every list price obeys, whichever mode carries it: positive, and in the listing's
/// currency. `Some` is the sentence the seller reads.
fn list_price_refusal(list_price: Money, currency: Currency) -> Option<String> {
    if list_price.minor() <= 0 {
        return Some("the hourly list price must be positive".to_owned());
    }
    if list_price.currency() != currency {
        return Some(format!(
            "the list price is in {}, so it has to be in the listing's currency, {}",
            list_price.currency().code(),
            currency.code()
        ));
    }
    None
}

/// Validates a listing's pricing as written (FR-001–FR-008, FR-022): a fixed price has a positive
/// list price in the listing's currency, at most five distinct hour offers of 1–1000 hours at most
/// 90 % off, and every offer — the one-block offer included — reaches the minimum sale (D55). An
/// auction may state its standard price (spec 049) and carries none of a fixed price's other terms.
///
/// A standard price is NOT required to be above the floor. The ratchet (D9) can lift a floor past it,
/// and a seller re-saving an unrelated term must not be refused for what buyers did.
///
/// # Errors
/// The first rule broken, as the sentence a seller reads (`Err(String)`); [`EverNowError::Money`] only
/// on arithmetic overflow.
pub fn validate(
    pricing: &Pricing,
    block: Duration,
    currency: Currency,
    minimum: MinimumSale,
) -> Result<std::result::Result<(), String>> {
    match pricing.mode {
        ListingMode::Auction => {
            if !pricing.offers.is_empty() || pricing.billing_mode.is_some() {
                return Ok(Err(
                    "hour-block offers and a billing mode belong to a fixed-price listing. \
                     Choose mode `fixed_price`, or leave them out for an auction"
                        .to_owned(),
                ));
            }
            let refusal = pricing
                .list_price
                .and_then(|list_price| list_price_refusal(list_price, currency));
            if let Some(refusal) = refusal {
                return Ok(Err(refusal));
            }
            // Priced here so that a price no page could state is refused, not stored.
            standard_block_price(pricing, block)?;
            Ok(Ok(()))
        }
        ListingMode::FixedPrice => {
            let Some(list_price) = pricing.list_price else {
                return Ok(Err(
                    "a fixed-price listing needs its hourly list price".to_owned()
                ));
            };
            if let Some(refusal) = list_price_refusal(list_price, currency) {
                return Ok(Err(refusal));
            }
            if pricing.offers.len() > MAX_HOUR_OFFERS {
                return Ok(Err(format!(
                    "a listing carries at most {MAX_HOUR_OFFERS} hour-block offers beside its \
                     one-block offer"
                )));
            }
            let mut seen = std::collections::HashSet::new();
            for offer in &pricing.offers {
                if !(1..=MAX_OFFER_HOURS).contains(&offer.hours) {
                    return Ok(Err(format!(
                        "an hour-block offer is 1 to {MAX_OFFER_HOURS} hours"
                    )));
                }
                if !(0..=MAX_DISCOUNT_BPS).contains(&offer.discount_bps) {
                    return Ok(Err(
                        "a discount is between 0 and 90 percent (0 to 9000 basis points)"
                            .to_owned(),
                    ));
                }
                if !seen.insert(offer.hours) {
                    return Ok(Err(format!(
                        "the {}-hour offer is listed twice. Each length is one offer",
                        offer.hours
                    )));
                }
            }
            if block.subsec_nanoseconds() != 0 {
                return Ok(Err("the block is a whole number of seconds".to_owned()));
            }
            for priced in priced_offers(list_price, block, &pricing.offers)? {
                if crate::floor::below_minimum_sale(priced.price.minor(), minimum) {
                    return Ok(Err(below_minimum_sentence(minimum)));
                }
            }
            Ok(Ok(()))
        }
    }
}

/// Why a billing mode is refused for this listing, or `None` when it stands (FR-020).
///
/// `member_rates` are the PUBLISHED members' rates, read by the composition root from the profiles
/// plugin — one entry per member, `None` for a member with no rate. Nothing about a member's kind
/// is an input, so nothing about it can be a reason (D50 §1).
#[must_use]
pub fn billing_refusal(
    billing: Option<BillingMode>,
    pool_settlement: bool,
    currency: Currency,
    member_rates: &[Option<Money>],
) -> Option<String> {
    match billing {
        None | Some(BillingMode::TeamRate) => None,
        Some(BillingMode::PerMember) => {
            if !pool_settlement {
                return Some(PER_MEMBER_NOT_AVAILABLE.to_owned());
            }
            if member_rates.is_empty() {
                return Some(
                    "Billed per member lists the sum of the members' own rates, and this team \
                     lists no members yet"
                        .to_owned(),
                );
            }
            let complete = member_rates
                .iter()
                .all(|rate| rate.is_some_and(|rate| rate.currency() == currency));
            (!complete).then(|| {
                format!(
                    "Billed per member needs every listed member's own rate in {}. Add the \
                     missing rates and save again",
                    currency.code()
                )
            })
        }
    }
}

/// The team's per-member list price: the sum of its members' rates (FR-018), or `None` when a rate
/// is missing or in another currency.
///
/// # Errors
/// [`EverNowError::Money`] on overflow.
pub fn per_member_rate(
    currency: Currency,
    member_rates: &[Option<Money>],
) -> Result<Option<Money>> {
    let mut sum = Money::zero(currency);
    for rate in member_rates {
        match rate {
            Some(rate) if rate.currency() == currency => sum = sum.checked_add(*rate)?,
            _ => return Ok(None),
        }
    }
    Ok(sum.is_positive().then_some(sum))
}

/// The listing's lanes (FR-016): which of `0..concurrency` a new sale takes, and when it can start.
///
/// `tails` holds every stored lane tail, lane 0 being the listing's own `queue_until`; a lane under
/// the concurrency with no stored tail has never sold and is free now. Lanes at or above the
/// concurrency keep the sales they hold but take no new one (the concurrency was lowered). The
/// earliest tail wins; equal tails go to the lowest lane, so a listing selling one at a time always
/// sells on lane 0 — today's serial queue, byte for byte.
#[must_use]
pub fn earliest_lane(
    tails: &[(i16, time::OffsetDateTime)],
    concurrency: i32,
    now: time::OffsetDateTime,
) -> (i16, time::OffsetDateTime) {
    let lanes = i16::try_from(concurrency.clamp(1, i32::from(i16::MAX))).unwrap_or(1);
    (0..lanes)
        .map(|lane| {
            let tail = tails
                .iter()
                .find(|(stored, _)| *stored == lane)
                .map_or(now, |(_, tail)| core::cmp::max(*tail, now));
            (lane, tail)
        })
        .min_by_key(|(lane, tail)| (*tail, *lane))
        .unwrap_or((0, now))
}

#[cfg(test)]
mod tests {
    use ever_now_core::{Currency, MinimumSale, Money};
    use time::{Duration, OffsetDateTime};

    use super::*;

    fn usd(minor: i64) -> Money {
        Money::from_minor(minor, Currency::Usd)
    }

    /// A1's numbers (US1.1, US2.1, US2.2): $29/h × 10 h = $290.00, and at 10 % off $261.00.
    #[test]
    fn hour_blocks_price_at_list_price_less_their_discount() {
        let ten = Duration::hours(10);
        assert_eq!(offer_price(usd(2_900), ten, 0).unwrap(), usd(29_000));
        assert_eq!(offer_price(usd(2_900), ten, 1_000).unwrap(), usd(26_100));
        assert_eq!(
            offer_price(usd(2_900), Duration::hours(20), 0).unwrap(),
            usd(58_000)
        );
        assert_eq!(
            offer_price(usd(2_900), Duration::hours(40), 0).unwrap(),
            usd(116_000)
        );
    }

    /// FR-008 / OP-037-2: a discounted price rounds DOWN to the cent — the control is a price that
    /// is exact, which must come back unchanged.
    #[test]
    fn a_discounted_price_rounds_down_never_up() {
        // $19.99 × 3 h × 0.67 = $40.1799 → $40.17, not $40.18.
        assert_eq!(
            offer_price(usd(1_999), Duration::hours(3), 3_300).unwrap(),
            usd(4_017)
        );
        // $19.00 × 15 min = $4.75 exactly.
        assert_eq!(
            offer_price(usd(1_900), Duration::minutes(15), 0).unwrap(),
            usd(475)
        );
        // $0.07/h × 7 min = 0.8166… cents → 0.
        assert_eq!(
            offer_price(usd(7), Duration::minutes(7), 0).unwrap(),
            usd(0)
        );
    }

    /// A4 (US1.2): a $19/h list price with a 15-minute block makes a $4.75 one-block offer, under
    /// D55's $5 — refused with D55's sentence. The control: the same offer at $5.00 is accepted.
    #[test]
    fn an_offer_under_the_minimum_sale_is_refused_and_one_at_it_is_not() {
        let minimum = MinimumSale::d55_usd();
        let under = Pricing {
            mode: ListingMode::FixedPrice,
            list_price: Some(usd(1_900)),
            offers: vec![],
            billing_mode: None,
        };
        let refusal = validate(&under, Duration::minutes(15), Currency::Usd, minimum)
            .unwrap()
            .unwrap_err();
        assert!(refusal.contains("$5.00 minimum sale"), "{refusal}");
        let at = Pricing {
            list_price: Some(usd(2_000)),
            ..under.clone()
        };
        assert_eq!(
            offer_price(usd(2_000), Duration::minutes(15), 0).unwrap(),
            usd(500)
        );
        assert!(
            validate(&at, Duration::minutes(15), Currency::Usd, minimum)
                .unwrap()
                .is_ok()
        );
        // An hour block discounted under the minimum is refused the same way.
        let deep = Pricing {
            list_price: Some(usd(600)),
            offers: vec![HourOffer {
                hours: 1,
                discount_bps: 9_000,
            }],
            ..under
        };
        assert!(
            validate(&deep, Duration::hours(1), Currency::Usd, minimum)
                .unwrap()
                .is_err()
        );
    }

    #[test]
    fn the_offer_list_is_bounded_distinct_and_capped_at_ninety_percent() {
        let minimum = MinimumSale::d55_usd();
        let base = Pricing {
            mode: ListingMode::FixedPrice,
            list_price: Some(usd(2_900)),
            offers: vec![],
            billing_mode: None,
        };
        let hours = |list: &[i32]| Pricing {
            offers: list
                .iter()
                .map(|hours| HourOffer {
                    hours: *hours,
                    discount_bps: 0,
                })
                .collect(),
            ..base.clone()
        };
        let check = |pricing: &Pricing| {
            validate(pricing, Duration::hours(1), Currency::Usd, minimum).unwrap()
        };
        assert!(check(&hours(&[10, 20, 40, 80, 160])).is_ok());
        assert!(check(&hours(&[10, 20, 40, 80, 160, 320])).is_err());
        assert!(check(&hours(&[10, 10])).is_err());
        assert!(check(&hours(&[0])).is_err());
        assert!(check(&hours(&[1_001])).is_err());
        let over = Pricing {
            offers: vec![HourOffer {
                hours: 10,
                discount_bps: 9_001,
            }],
            ..base.clone()
        };
        assert!(check(&over).is_err());
        let ninety = Pricing {
            offers: vec![HourOffer {
                hours: 10,
                discount_bps: 9_000,
            }],
            ..base.clone()
        };
        assert!(check(&ninety).is_ok());
        // A fixed price needs its price; an auction carries none of a fixed price's terms.
        let unpriced = Pricing {
            list_price: None,
            ..base.clone()
        };
        assert!(check(&unpriced).is_err());
        let auction_with_offers = Pricing {
            mode: ListingMode::Auction,
            ..hours(&[10])
        };
        assert!(check(&auction_with_offers).is_err());
        assert!(check(&Pricing::auction()).is_ok());
    }

    #[test]
    fn offers_parse_exactly() {
        assert_eq!(Offer::parse("block"), Some(Offer::Block));
        assert_eq!(Offer::parse("hours:10"), Some(Offer::Hours(10)));
        assert_eq!(Offer::Hours(10).token(), "hours:10");
        for bad in [
            "",
            "Block",
            "hours:",
            "hours:0",
            "hours:+10",
            "hours: 10",
            "hours:1001",
        ] {
            assert_eq!(Offer::parse(bad), None, "{bad:?}");
        }
    }

    /// A7's pure half (FR-020): `per_member` is refused without pool settlement, whatever the
    /// rates; with pool settlement it is refused for a missing rate and accepted with every rate.
    /// The control: `team_rate` is accepted on the same team.
    #[test]
    fn per_member_needs_pool_settlement_and_every_rate() {
        let rates = [Some(usd(2_900)), Some(usd(3_900)), Some(usd(1_900))];
        assert_eq!(
            billing_refusal(Some(BillingMode::PerMember), false, Currency::Usd, &rates).as_deref(),
            Some(PER_MEMBER_NOT_AVAILABLE)
        );
        assert_eq!(
            billing_refusal(Some(BillingMode::TeamRate), false, Currency::Usd, &rates),
            None
        );
        assert_eq!(
            billing_refusal(Some(BillingMode::PerMember), true, Currency::Usd, &rates),
            None
        );
        let missing = [Some(usd(2_900)), None];
        assert!(
            billing_refusal(Some(BillingMode::PerMember), true, Currency::Usd, &missing)
                .is_some_and(|why| why.contains("own rate"))
        );
        // US5.1: three members at $29, $39 and $19 list $87/h.
        assert_eq!(
            per_member_rate(Currency::Usd, &rates).unwrap(),
            Some(usd(8_700))
        );
        assert_eq!(per_member_rate(Currency::Usd, &missing).unwrap(), None);
    }

    #[test]
    fn badges_say_only_what_the_settlement_does() {
        assert_eq!(
            BillingMode::TeamRate.badge(false),
            Some((
                "Billed as a team",
                "One team rate per hour of the team's time you book."
            ))
        );
        assert!(
            BillingMode::TeamRate
                .badge(true)
                .is_some_and(|(_, sentence)| sentence.contains("at least one member"))
        );
        assert_eq!(BillingMode::PerMember.badge(false), None);
        assert!(BillingMode::PerMember.badge(true).is_some());
    }

    /// US3.1 / US3.2's pure half: three lanes free now give three equal starts; one lane queues.
    #[test]
    fn the_earliest_lane_wins_and_ties_go_to_the_lowest() {
        let now = OffsetDateTime::UNIX_EPOCH + Duration::days(1);
        let later = now + Duration::hours(1);
        // Lane 0 busy for an hour, lanes 1 and 2 never used: lane 1 now.
        assert_eq!(earliest_lane(&[(0, later)], 3, now), (1, now));
        // Concurrency 1: lane 0 at its tail, whatever other lanes hold.
        assert_eq!(earliest_lane(&[(0, later), (1, now)], 1, now), (0, later));
        // A tail in the past is now.
        assert_eq!(
            earliest_lane(&[(0, now - Duration::hours(5))], 1, now),
            (0, now)
        );
        // All three busy: the earliest tail.
        let tails = [
            (0, later + Duration::hours(2)),
            (1, later),
            (2, later + Duration::hours(1)),
        ];
        assert_eq!(earliest_lane(&tails, 3, now), (1, later));
    }

    /// FR-021: the sentence follows the settlement of what is described, not a global flag. A
    /// block-settled team rate says the block sentence; a pool-settled one the pool sentence; per
    /// member under block settlement has no badge it could honour; no mode is `null`.
    #[test]
    fn the_billing_badge_follows_the_settlement_it_describes() {
        let block = billing_json(Some(BillingMode::TeamRate), false);
        assert_eq!(block["badge"], "Billed as a team");
        assert_eq!(
            block["sentence"],
            "One team rate per hour of the team's time you book."
        );
        let pool = billing_json(Some(BillingMode::TeamRate), true);
        assert_eq!(
            pool["sentence"],
            "One team rate per hour; an hour counts whenever at least one member is working."
        );
        let per_member = billing_json(Some(BillingMode::PerMember), false);
        assert_eq!(per_member["mode"], "per_member");
        assert!(per_member["badge"].is_null(), "{per_member}");
        assert!(billing_json(None, true).is_null());
    }
}

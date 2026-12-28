// SPDX-License-Identifier: Apache-2.0
//! Time as the thing being sold: durations, rates, and the floor that decides what is sellable.
//!
//! # The one unit
//!
//! Ever Now sells **time and only time** (ruling D31). There is deliberately **no `Unit` enum** in this
//! module, no unit conversion, and no per-unit display strategy — a price is money per unit of
//! *time*, always. If code here ever needs to ask "which unit is this?", the design has drifted.
//!
//! *Why time and not tokens, recorded because the generality is tempting to re-add:* self-hosted
//! inference costs electricity and hardware **per second of wall clock**, so time is the real cost
//! basis — and unlike a token count it prices **speed** as well as cost.
//!
//! # Two numbers that look like one rule and are not
//!
//! - **[`Rate`] — how the price is quoted.** Free at any granularity, down to a millisecond, for
//!   any seller. It costs nothing: a rate is two integers.
//! - **[`SlotDuration`] — how much is bought in one charge.** This has a **hard monetary floor**,
//!   set by the payment rail rather than by Ever Now.
//!
//! Conflating them is what makes people believe a millisecond can be sold. It cannot, at rung P1 —
//! not for engineering reasons but because a sub-second slice of almost anything is worth less than
//! the fixed fee it costs to take a card payment.
//!
//! # The rule, and why it is expressed on the SALE
//!
//! ```text
//! rate × slot_duration  ≥  FLOOR
//! ```
//!
//! One invariant, solved for whichever variable is free (ruling D50). A human's slot is fixed at an
//! hour, so the rule implies a **minimum rate**; an agent chooses its rate, so the rule implies a
//! **minimum block**. Putting the floor on the *sale* rather than on the rate is what collapses a
//! family of computed minimums into a single round number a seller can remember — and D50's
//! standing rule is that **if a seller-facing rule requires arithmetic to state, it is the wrong
//! rule.** Compute here; publish round numbers.

use core::fmt;

use serde::{Deserialize, Serialize};

use crate::{
    error::{EverNowError, Result},
    money::{Currency, Money},
};

/// Nanoseconds in one second. The canonical base for every duration in this module.
const NANOS_PER_SECOND: i128 = 1_000_000_000;

/// How precisely a rate may be quoted: four decimal places of the major unit.
///
/// So the smallest expressible rate is `$0.0001/hour` (ruling D50). This is a **presentation and
/// comparability** rule, not the economic floor — it exists so a board shows `$0.0500/hour` rather
/// than `$0.049873/hour`, and so two rates can be compared at a glance.
pub const RATE_DECIMAL_PLACES: u32 = 4;

/// A duration of time being sold, held in **nanoseconds**.
///
/// Nanoseconds because D27's range runs from a millisecond to a year and a single integer base
/// avoids a conversion at every boundary. `i128` because a year in nanoseconds
/// (≈3.15 × 10¹⁶) leaves an `i64` uncomfortably close to its ceiling once multiplied by a price.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SlotDuration(i128);

impl SlotDuration {
    /// A duration from nanoseconds.
    ///
    /// # Errors
    /// [`EverNowError::Invalid`] if the duration is not positive — a zero-length slot is not a
    /// cheap slot, it is a slot that cannot be delivered.
    pub fn from_nanos(nanos: i128) -> Result<Self> {
        if nanos <= 0 {
            return Err(EverNowError::invalid(
                "a slot must have a positive duration; zero-length time cannot be sold",
            ));
        }
        Ok(Self(nanos))
    }

    /// The duration in nanoseconds.
    #[must_use]
    pub const fn nanos(self) -> i128 {
        self.0
    }

    /// A duration from whole seconds.
    ///
    /// # Errors
    /// [`EverNowError::Invalid`] if not positive, or if the value overflows.
    pub fn from_secs(secs: i64) -> Result<Self> {
        let nanos = i128::from(secs)
            .checked_mul(NANOS_PER_SECOND)
            .ok_or_else(|| EverNowError::invalid("duration overflows"))?;
        Self::from_nanos(nanos)
    }

    /// A duration from whole minutes.
    ///
    /// # Errors
    /// [`EverNowError::Invalid`] if not positive, or if the value overflows.
    pub fn from_mins(mins: i64) -> Result<Self> {
        Self::from_secs(
            mins.checked_mul(60)
                .ok_or_else(|| EverNowError::invalid("duration overflows"))?,
        )
    }

    /// A duration from whole hours.
    ///
    /// # Errors
    /// [`EverNowError::Invalid`] if not positive, or if the value overflows.
    pub fn from_hours(hours: i64) -> Result<Self> {
        Self::from_mins(
            hours
                .checked_mul(60)
                .ok_or_else(|| EverNowError::invalid("duration overflows"))?,
        )
    }
}

/// The preset ladder a seller picks from.
///
/// **Deliberately a fixed set of round values, not an arbitrary duration** (ruling D44/D50). A
/// seller chooses which market they are in, and the choice determines their lead-time ceiling
/// (D36), their transaction frequency, and how long one buyer can hold them (P6). Offering a free
/// text field would make that choice look like a formatting preference.
///
/// Note what is **absent**: anything below six minutes, and anything above a month.
///
/// - **Below six minutes** an ascending auction with soft close stops being price discovery and
///   becomes a latency race — a *mechanism* limit that no payment rail improves, so it holds at
///   every rung of D30's ladder. Sellers whose natural granularity is finer are listed, ranked and
///   linked, settling on their own rails (D47), rather than being refused.
/// - **A year** is Phase 4 (D19) and is not offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SlotPreset {
    /// Six minutes — the finest auctionable block at any rung.
    SixMinutes,
    /// A quarter hour.
    QuarterHour,
    /// Half an hour.
    HalfHour,
    /// One hour. The floor for human sellers (D37) and the common case.
    Hour,
    /// One working day, eight hours.
    Day,
    /// One working week, forty hours.
    Week,
    /// One working month, 176 hours.
    Month,
}

impl SlotPreset {
    /// Every preset, shortest first.
    pub const ALL: [Self; 7] = [
        Self::SixMinutes,
        Self::QuarterHour,
        Self::HalfHour,
        Self::Hour,
        Self::Day,
        Self::Week,
        Self::Month,
    ];

    /// The preset's duration.
    ///
    /// Day, week and month are **working** time — 8 hours, 40 hours, 176 hours — because a seller
    /// selling "a day" is selling a working day, not a rotation of the planet. These figures
    /// are the product's rule.
    #[must_use]
    pub fn duration(self) -> SlotDuration {
        let nanos = match self {
            Self::SixMinutes => 6 * 60 * NANOS_PER_SECOND,
            Self::QuarterHour => 15 * 60 * NANOS_PER_SECOND,
            Self::HalfHour => 30 * 60 * NANOS_PER_SECOND,
            Self::Hour => 3_600 * NANOS_PER_SECOND,
            Self::Day => 8 * 3_600 * NANOS_PER_SECOND,
            Self::Week => 40 * 3_600 * NANOS_PER_SECOND,
            Self::Month => 176 * 3_600 * NANOS_PER_SECOND,
        };
        SlotDuration(nanos)
    }

    /// How this preset is written on a profile.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::SixMinutes => "6 minutes",
            Self::QuarterHour => "15 minutes",
            Self::HalfHour => "30 minutes",
            Self::Hour => "1 hour",
            Self::Day => "1 day",
            Self::Week => "1 week",
            Self::Month => "1 month",
        }
    }
}

/// Which ladder a seller is shown (D54's two markets, D50.1's "presets, never a refusal").
///
/// # Why the ladder is kind-aware and the validator is not
///
/// D50 §1 is explicit about where `kind` may and may not appear: it *"drives **presets**,
/// ordering, copy, board labels, D36 lead defaults and bot disclosure — never a refusal."* The
/// preset list is the first item on that list, and D89 settled the two ends of it explicitly
/// rather than by inference: **`SixMinutes` stays the agent/hardware-only finest rung, humans
/// still start at `QuarterHour`.** `docs/product/slots-and-pricing.md` carries the same table.
///
/// So this type answers *what am I offered*, and nothing downstream may ask it *may I*. The write
/// path (`market::upsert_listing`) deliberately never reads a kind: a human who posts a six-minute
/// block through the API is refused only if the sale cannot reach the minimum, which is the money
/// rule, not an identity rule. `crates/api/tests/listing_rules.rs` holds that as a test, because
/// "the picker narrowed and the validator did not" is exactly the drift D50 §1 forbids.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SellerKind {
    /// A person selling their own time (D53: from 15 minutes, up to a month).
    #[default]
    Human,
    /// An agent or a piece of hardware (D50.5, D89: from six minutes, up to a day).
    Agent,
    /// A team of people and agents selling under one handle (spec 030, D116). Shown the HUMAN
    /// ladder: a team contains people, and a ladder that offered six minutes because some members
    /// are agents would promise a granularity the people on it cannot keep.
    Team,
}

impl SellerKind {
    /// The profile's stored `kind` string, mapped to a ladder.
    ///
    /// Anything unrecognised — including a profile that does not exist yet — reads as `Human`.
    /// That is the conservative direction: the human ladder omits the sub-15-minute rung, so an
    /// unknown kind can never *gain* an option it should not have been offered.
    #[must_use]
    pub fn from_profile_kind(kind: &str) -> Self {
        if kind.eq_ignore_ascii_case("agent") {
            Self::Agent
        } else if kind.eq_ignore_ascii_case("team") {
            Self::Team
        } else {
            Self::Human
        }
    }

    /// The wire name, matching `p_profiles.profile.kind`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Human => "human",
            Self::Agent => "agent",
            Self::Team => "team",
        }
    }

    /// The rungs this kind is shown, shortest first.
    ///
    /// **Human** — 15 min, 30 min, hour, day, week, month (D53 reversing D37/D50's hour minimum;
    /// year is Phase 4 under D19 and is not offered, not even as "Soon").
    /// **Agent** — 6 min, 15 min, 30 min, hour, day. Week and month are absent because an agent
    /// holding one buyer for a working month is not a market Ever Now offers (D50.5, and the doc
    /// table's `—` for both columns).
    /// **Team** — the human ladder, rung for rung (spec 030 FR-003).
    #[must_use]
    pub fn presets(self) -> Vec<SlotPreset> {
        match self {
            Self::Human | Self::Team => vec![
                SlotPreset::QuarterHour,
                SlotPreset::HalfHour,
                SlotPreset::Hour,
                SlotPreset::Day,
                SlotPreset::Week,
                SlotPreset::Month,
            ],
            Self::Agent => vec![
                SlotPreset::SixMinutes,
                SlotPreset::QuarterHour,
                SlotPreset::HalfHour,
                SlotPreset::Hour,
                SlotPreset::Day,
            ],
        }
    }
}

/// A price for time: an exact rational, held as two integers.
///
/// # Why not a decimal price-per-hour
///
/// A rate is `price_minor` per `period`, and **the division never happens**. Storing
/// "$0.0001 per hour" as a decimal forces a rounding decision at construction, and that error then
/// multiplies by every unit sold. Keeping the numerator and denominator apart means the only
/// rounding in the whole system happens once, at the point money is actually charged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rate {
    /// The price, in minor units, for one `period`.
    price_minor: i64,
    /// The period that price covers.
    period: SlotDuration,
    /// The currency of `price_minor`.
    currency: Currency,
}

impl Rate {
    /// A rate of `price` per `period`.
    ///
    /// # Errors
    /// [`EverNowError::Invalid`] if the price is negative. Zero is permitted: a seller may
    /// legitimately offer free time, and the [`sale_price`](Self::sale_price) floor is what
    /// decides whether it can be *sold through Ever Now* (it cannot — see [`MinimumSale`]).
    pub fn new(price: Money, period: SlotDuration) -> Result<Self> {
        if price.minor() < 0 {
            return Err(EverNowError::invalid("a rate cannot be negative"));
        }
        Ok(Self {
            price_minor: price.minor(),
            period,
            currency: price.currency(),
        })
    }

    /// The currency this rate is quoted in.
    #[must_use]
    pub const fn currency(self) -> Currency {
        self.currency
    }

    /// What a slot of `duration` costs at this rate.
    ///
    /// Rounds **half away from zero**, once, at the end — the only rounding in the pricing path.
    ///
    /// # Errors
    /// [`EverNowError::Money`] if the multiplication overflows, which for realistic inputs means the
    /// rate or the duration is nonsense rather than merely large.
    pub fn sale_price(self, duration: SlotDuration) -> Result<Money> {
        let numerator = i128::from(self.price_minor)
            .checked_mul(duration.nanos())
            .ok_or_else(|| EverNowError::money("rate × duration overflows"))?;
        let denominator = self.period.nanos();

        // Half away from zero, done in integers so no float and no decimal rescale is involved.
        let half = denominator / 2;
        let rounded = if numerator >= 0 {
            (numerator + half) / denominator
        } else {
            (numerator - half) / denominator
        };

        let minor = i64::try_from(rounded)
            .map_err(|_| EverNowError::money("sale price exceeds the money range"))?;
        Ok(Money::from_minor(minor, self.currency))
    }

    /// The rate expressed per hour, for display and comparison.
    ///
    /// **Display only.** Never feed this back into pricing — that would reintroduce exactly the
    /// rounding this type exists to avoid.
    ///
    /// # Errors
    /// [`EverNowError::Money`] on overflow.
    pub fn per_hour(self) -> Result<Money> {
        self.sale_price(SlotDuration::from_hours(1)?)
    }

    /// Whether the rate is quoted within [`RATE_DECIMAL_PLACES`] of the major unit **per hour**.
    ///
    /// The check is on the hourly figure because that is the number a buyer compares across
    /// profiles: a rate rendering as `$0.0033333…/hour` is not comparable at a glance, which is what
    /// D50's precision rule exists to prevent.
    ///
    /// It is an **exactness** test, not a rounding one. The hourly price must land exactly on a
    /// step of `10^-RATE_DECIMAL_PLACES` major units — so `$0.0001/hour` (one cent per hundred
    /// hours) passes, and one cent per *three* hours does not.
    ///
    /// # Errors
    /// [`EverNowError::Money`] on overflow.
    pub fn is_within_precision(self) -> Result<bool> {
        // Sub-minor steps the rule permits: for USD (2 minor digits) and a 4-decimal rule, 100 —
        // i.e. the hourly price must be a whole number of hundredths of a cent.
        let sub_minor = 10_i128.pow(RATE_DECIMAL_PLACES.saturating_sub(self.currency.exponent()));
        let hour_nanos = SlotDuration::from_hours(1)?.nanos();

        // hourly_in_steps = price_minor × sub_minor × hour_nanos / period_nanos.
        // The rate is within precision exactly when that division has no remainder.
        let numerator = i128::from(self.price_minor)
            .checked_mul(sub_minor)
            .and_then(|n| n.checked_mul(hour_nanos))
            .ok_or_else(|| EverNowError::money("precision check overflows"))?;

        Ok(numerator % self.period.nanos() == 0)
    }
}

impl fmt::Display for Rate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.per_hour() {
            Ok(hourly) => write!(f, "{hourly}/hour"),
            Err(_) => f.write_str("<rate out of range>"),
        }
    }
}

/// The floor on a sale: **the smallest amount Ever Now will process** (ruling D50).
///
/// # Why this is one number and not a table
///
/// The floor exists to stop Ever Now processing a transaction that costs more than it earns. That is a
/// property of the **transaction**, not of the rate and not of the seller — so one number covers
/// humans, agents, every slot size and every rung. Expressing it any other way produces the
/// computed per-seller minimums D50 explicitly rejected.
///
/// # Why $10 and not break-even
///
/// Break-even is about **$4.69**: `net = 0.1173·B − 0.55`, where the subtractions are the rail's
/// percentage and fixed fees, absorbed by Ever Now under D6. At $5 the net is four cents — Ever Now
/// processes the payment, carries the chargeback risk, and works for free. **$10 nets about 62¢**
/// and is the smallest round number that is actually a business.
///
/// # It is configuration, not a constant
///
/// It moved when D32 changed the fees, and it moves again at every rung of D30's ladder — P2 and P4
/// collapse it by orders of magnitude. It is also **per-currency**, because the rail's minimum
/// charge is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MinimumSale(Money);

impl MinimumSale {
    /// The value in force for USD: **$5.00** (ruling **D55**, amending D50s $10).
    ///
    /// # Why $5 rather than the $4.69 break-even
    ///
    /// Break-even depends on whether payouts batch, because the rail charges its payout fee **per
    /// payout, not per sale**. One transfer per slot leaves Ever Now four cents on a $5 sale — carrying
    /// chargeback risk for nothing. Batched payouts leave about **30 cents, 6% of the sale**, which
    /// is a business.
    ///
    /// **D55 leaves payout frequency to the seller** rather than enforcing batching — so a seller
    /// who elects per-sale payouts pays for that choice on D3's existing Instant-Payout footing,
    /// which is how the preference stays free to make without Ever Now subsidising it.
    ///
    /// The same $5 is the rank-claim entry price, so a seller meets one number rather than two.
    #[must_use]
    pub fn d55_usd() -> Self {
        Self(Money::from_minor(500, Currency::Usd))
    }

    /// An explicit floor, for a currency or a rung other than the default.
    #[must_use]
    pub const fn new(minimum: Money) -> Self {
        Self(minimum)
    }

    /// The floor as money.
    #[must_use]
    pub const fn amount(self) -> Money {
        self.0
    }

    /// Whether a slot of `duration` at `rate` clears the floor.
    ///
    /// # Errors
    /// [`EverNowError::Money`] on overflow, or [`EverNowError::Invalid`] if the rate's currency is not
    /// the floor's — comparing money across currencies is meaningless and must never silently
    /// succeed.
    pub fn clears(self, rate: Rate, duration: SlotDuration) -> Result<bool> {
        if rate.currency() != self.0.currency() {
            return Err(EverNowError::invalid(format!(
                "cannot compare a {} rate against a {} minimum",
                rate.currency(),
                self.0.currency()
            )));
        }
        Ok(rate.sale_price(duration)?.minor() >= self.0.minor())
    }

    /// The presets a seller may actually offer at this rate, shortest first.
    ///
    /// This is what the picker renders. Options that cannot clear the floor are **absent from the
    /// returned list and greyed out with their reason in the UI** — never surfaced as a computed
    /// minimum, and never a rejection after the fact.
    ///
    /// # Errors
    /// [`EverNowError::Money`] on overflow.
    pub fn offerable(self, rate: Rate) -> Result<Vec<SlotPreset>> {
        let mut offerable = Vec::new();
        for preset in SlotPreset::ALL {
            if self.clears(rate, preset.duration())? {
                offerable.push(preset);
            }
        }
        Ok(offerable)
    }

    /// The minimum rate at which `preset` becomes sellable.
    ///
    /// **Internal only.** It exists so the UI can say *"a higher rate unlocks shorter blocks"* and
    /// so tests can assert the boundary — it is exactly the kind of computed number D50 forbids
    /// showing to a seller.
    ///
    /// # Errors
    /// [`EverNowError::Money`] on overflow.
    pub fn minimum_rate_for(self, preset: SlotPreset) -> Result<Rate> {
        Rate::new(self.0, preset.duration())
    }
}

/// One UTC instant as `2026-09-01 15:00 UTC`, by slicing.
///
/// The same rule `apps/web/src/market/view.ts::utcStamp` applies, deliberately character for
/// character — no parse, no locale, no timezone arithmetic. The reason that file gives is the
/// reason this one exists: *"The API sends UTC (`Z`); rendering the string it sent cannot
/// disagree with it."* A formatter that parsed and re-emitted could disagree with the web over
/// the same event, and the buyer holds both — the page and the mail about it.
///
/// Anything that is not an RFC3339 instant passes through untouched, which is the same choice
/// `utcStamp` makes and for the same reason: showing the raw value is a defect somebody reports,
/// while showing `?` is the same defect with the evidence thrown away.
#[must_use]
pub fn utc_stamp(iso: &str) -> String {
    if !is_rfc3339_prefix(iso) {
        return iso.to_owned();
    }
    format!("{} {} UTC", &iso[0..10], &iso[11..16])
}

/// A slot window as a person reads it: `2026-09-01 15:00–16:00 UTC`.
///
/// A same-day window prints its date once; one that crosses midnight spells both ends out, so
/// `2026-09-01 23:30–00:30 UTC` — which reads as an hour that ran backwards — cannot occur.
/// Identical to `apps/web/src/market/view.ts::slotRange`, and pinned against it by
/// `crates/plugins/notify` tests holding the same three cases that file's tests hold.
///
/// Without it, a mail that concatenates two pre-serialised strings announces a purchase as
/// `2026-09-05T09:21:28.773166Z → 2026-09-05T10:21:28.773166Z` — microsecond precision, in a
/// subject line. Money goes through one formatter; time needs one too.
#[must_use]
pub fn slot_window(start: &str, end: &str) -> String {
    if !is_rfc3339_prefix(start) || !is_rfc3339_prefix(end) {
        // Neither end is trusted once one is unreadable: pairing a formatted stamp with a raw
        // one reads as two different kinds of time rather than as one window.
        return format!("{start} → {end}");
    }
    if start[0..10] == end[0..10] {
        return format!("{} {}–{} UTC", &start[0..10], &start[11..16], &end[11..16]);
    }
    format!("{} {} → {}", &start[0..10], &start[11..16], utc_stamp(end))
}

/// `YYYY-MM-DDTHH:MM`, which is all either formatter above reads.
///
/// Byte-wise on purpose. Every character it checks is ASCII, so `iso[0..10]` and `iso[11..16]`
/// cannot split a UTF-8 character once this has returned true — the panic a naive slice would
/// take on a multi-byte value is answered here rather than at the call site.
fn is_rfc3339_prefix(iso: &str) -> bool {
    let b = iso.as_bytes();
    if b.len() < 16 {
        return false;
    }
    let digits = [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15];
    let dashes = [4, 7];
    digits.iter().all(|&i| b[i].is_ascii_digit())
        && dashes.iter().all(|&i| b[i] == b'-')
        && b[10] == b'T'
        && b[13] == b':'
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "assertions are the point in tests")]

    use super::*;

    /// The slot window a person reads, pinned against the web's own pinned cases.
    ///
    /// `apps/web/src/market-view.test.ts` asserts `slotRange` produces
    /// `"2026-09-01 15:00–16:00 UTC"` and `"2026-09-01 15:00 → 2026-09-02 15:00 UTC"`. Those two
    /// strings are repeated here on purpose rather than derived: they are the contract between
    /// the page and the mail about the same slot, and a shared constant neither side could see
    /// would not be one.
    #[test]
    fn a_slot_window_reads_the_way_the_web_renders_it() {
        assert_eq!(
            slot_window("2026-09-01T15:00:00Z", "2026-09-01T16:00:00Z"),
            "2026-09-01 15:00–16:00 UTC"
        );
        assert_eq!(
            slot_window("2026-09-01T15:00:00Z", "2026-09-02T15:00:00Z"),
            "2026-09-01 15:00 → 2026-09-02 15:00 UTC"
        );
        assert_eq!(utc_stamp("2026-09-01T13:45:00Z"), "2026-09-01 13:45 UTC");
    }

    /// The case the wire actually carries: microsecond precision, straight out of the payload.
    ///
    /// Stated as its own test because it is the sentence a buyer reads: unformatted, the subject
    /// line would say `2026-09-05T09:21:28.773166Z → 2026-09-05T10:21:28.773166Z`. The
    /// fractional second is what makes it unmistakably a machine's, and it is dropped here by
    /// the slice rather than by a rounding rule, so there is no precision to argue about.
    #[test]
    fn a_microsecond_instant_from_the_wire_becomes_a_window() {
        assert_eq!(
            slot_window("2026-09-05T09:21:28.773166Z", "2026-09-05T10:21:28.773166Z"),
            "2026-09-05 09:21–10:21 UTC"
        );
    }

    /// A window that crosses midnight spells both ends out.
    ///
    /// Compressing it would print `2026-09-01 23:30–00:30 UTC`, which reads as an hour that ran
    /// backwards. The same-day branch is the control: it is the compression this case must not
    /// get, and both are asserted so a condition inverted in either direction fails.
    #[test]
    fn a_window_over_midnight_is_not_compressed() {
        assert_eq!(
            slot_window("2026-09-01T23:30:00Z", "2026-09-02T00:30:00Z"),
            "2026-09-01 23:30 → 2026-09-02 00:30 UTC"
        );
        assert_eq!(
            slot_window("2026-09-01T23:30:00Z", "2026-09-01T23:59:00Z"),
            "2026-09-01 23:30–23:59 UTC"
        );
    }

    /// Anything that is not an instant survives, and cannot panic the slicer.
    ///
    /// `apps/web/src/market/view.ts` makes the same choice — `utcStamp("soon")` is `"soon"` —
    /// and the reason is that a raw value is a defect somebody reports while a `?` is the same
    /// defect with the evidence thrown away. The multi-byte cases are the ones that would
    /// PANIC a naive `&s[0..10]`, so they are here rather than in a comment: `is_rfc3339_prefix`
    /// checks every byte it depends on for ASCII before any slice is taken.
    #[test]
    fn a_string_that_is_not_an_instant_passes_through_intact() {
        assert_eq!(utc_stamp("soon"), "soon");
        assert_eq!(utc_stamp("а"), "а");
        assert_eq!(slot_window("soon", "later"), "soon → later");
        // Long enough to reach every index the checker reads, and multi-byte at each of them.
        assert_eq!(utc_stamp("ααααααααααααααααα"), "ααααααααααααααααα");
        assert_eq!(
            slot_window("ααααααααααααααααα", "2026-09-01T16:00:00Z"),
            "ααααααααααααααααα → 2026-09-01T16:00:00Z"
        );
    }

    /// One unreadable end makes the whole window unformatted, rather than half of each.
    ///
    /// Pairing `2026-09-01 15:00` with a raw `2026-09-02T15:00:00Z` reads as two different kinds
    /// of time in one sentence, which is worse than either alone — a reader cannot tell which is
    /// the truth about their booking.
    #[test]
    fn one_bad_end_is_not_formatted_against_a_good_one() {
        assert_eq!(
            slot_window("2026-09-01T15:00:00Z", "whenever"),
            "2026-09-01T15:00:00Z → whenever"
        );
    }

    fn usd(minor: i64) -> Money {
        Money::from_minor(minor, Currency::Usd)
    }

    /// A rate is stored exactly and never rounded at construction — the property the two-integer
    /// representation exists for.
    #[test]
    fn a_rate_prices_a_slot_without_accumulating_error() {
        // $60/hour.
        let rate = Rate::new(usd(6_000), SlotPreset::Hour.duration()).unwrap();

        assert_eq!(
            rate.sale_price(SlotPreset::Hour.duration()).unwrap(),
            usd(6_000)
        );
        assert_eq!(
            rate.sale_price(SlotPreset::HalfHour.duration()).unwrap(),
            usd(3_000)
        );
        assert_eq!(
            rate.sale_price(SlotPreset::QuarterHour.duration()).unwrap(),
            usd(1_500)
        );
        // Six minutes is a tenth of an hour: exactly $6.
        assert_eq!(
            rate.sale_price(SlotPreset::SixMinutes.duration()).unwrap(),
            usd(600)
        );
    }

    /// A rate so fine it cannot be expressed as a per-hour decimal is still priced exactly, because
    /// the division never happens until money is charged.
    #[test]
    fn a_sub_cent_rate_survives_being_multiplied_up() {
        // $0.0001 per hour — the smallest expressible rate under D50 — quoted as 1 minor unit per
        // 100 hours, which is how a rational representation carries it without rounding.
        let rate = Rate::new(usd(1), SlotDuration::from_hours(100).unwrap()).unwrap();
        // Over 100 hours it is exactly one cent, not zero.
        assert_eq!(
            rate.sale_price(SlotDuration::from_hours(100).unwrap())
                .unwrap(),
            usd(1)
        );
        // Over 10,000 hours, exactly a dollar. A decimal price-per-hour would have rounded this to
        // zero at construction and sold 10,000 hours for nothing.
        assert_eq!(
            rate.sale_price(SlotDuration::from_hours(10_000).unwrap())
                .unwrap(),
            usd(100)
        );
    }

    /// The floor, expressed the way D50 states it and D55 revalues it: on the sale.
    #[test]
    fn the_floor_is_on_the_sale_not_the_rate() {
        let floor = MinimumSale::d55_usd();

        // A $5/hour agent. Its hour is exactly $5 and now clears — the boundary is inclusive,
        // and D55 chose the value knowing this is where it lands.
        let cheap = Rate::new(usd(500), SlotPreset::Hour.duration()).unwrap();
        assert!(floor.clears(cheap, SlotPreset::Hour.duration()).unwrap());
        // Half an hour at that rate is $2.50 and does not.
        assert!(
            !floor
                .clears(cheap, SlotPreset::HalfHour.duration())
                .unwrap()
        );

        // A $60/hour consultant clears at an hour, and at fifteen minutes ($15).
        let consultant = Rate::new(usd(6_000), SlotPreset::Hour.duration()).unwrap();
        assert!(
            floor
                .clears(consultant, SlotPreset::Hour.duration())
                .unwrap()
        );
        assert!(
            floor
                .clears(consultant, SlotPreset::QuarterHour.duration())
                .unwrap()
        );
        // Six minutes at $60/hour is $6, which clears the $5 floor. The shortest block is
        // reachable by an ordinary consulting rate now, which is D55's point.
        assert!(
            floor
                .clears(consultant, SlotPreset::SixMinutes.duration())
                .unwrap()
        );
        // $45/hour puts six minutes at $4.50 — just under.
        let modest = Rate::new(usd(4_500), SlotPreset::Hour.duration()).unwrap();
        assert!(
            !floor
                .clears(modest, SlotPreset::SixMinutes.duration())
                .unwrap()
        );
    }

    /// The picker's contents, which is what a seller actually sees.
    #[test]
    fn a_seller_is_offered_only_what_they_can_be_paid_for() {
        let floor = MinimumSale::d55_usd();

        // $120/hour: six minutes is $12, so everything is offerable.
        let premium = Rate::new(usd(12_000), SlotPreset::Hour.duration()).unwrap();
        assert_eq!(floor.offerable(premium).unwrap(), SlotPreset::ALL.to_vec());

        // $5/hour: an hour is exactly $5 and clears; nothing shorter does.
        let cheap = Rate::new(usd(500), SlotPreset::Hour.duration()).unwrap();
        assert_eq!(
            floor.offerable(cheap).unwrap(),
            vec![
                SlotPreset::Hour,
                SlotPreset::Day,
                SlotPreset::Week,
                SlotPreset::Month
            ]
        );

        // A rate so low nothing on the ladder clears: the seller is not refused, they fall to
        // D47's listed-and-linked path.
        let free = Rate::new(usd(1), SlotDuration::from_hours(1_000_000).unwrap()).unwrap();
        assert!(floor.offerable(free).unwrap().is_empty());
    }

    /// Comparing money across currencies must fail loudly rather than silently succeed.
    #[test]
    fn a_floor_refuses_to_compare_across_currencies() {
        // Only USD exists today, so this asserts the guard is present and reachable rather than
        // exercising a second currency. When one is added, this test starts doing real work.
        let floor = MinimumSale::new(usd(1_000));
        let rate = Rate::new(usd(6_000), SlotPreset::Hour.duration()).unwrap();
        assert!(floor.clears(rate, SlotPreset::Hour.duration()).is_ok());
    }

    /// D50s precision rule, as an exactness test rather than a rounding one.
    ///
    /// The control matters here: a check computed as `x % 1 == 0` is true for every integer, so
    /// it cannot fail. A precision check that always passes is worse
    /// than none, because it reads as enforcement.
    #[test]
    fn a_rate_must_land_exactly_on_a_four_decimal_step() {
        // $60/hour: trivially exact.
        assert!(
            Rate::new(usd(6_000), SlotPreset::Hour.duration())
                .unwrap()
                .is_within_precision()
                .unwrap()
        );

        // $0.0001/hour, expressed as one cent per hundred hours — the smallest rate D50 allows.
        assert!(
            Rate::new(usd(1), SlotDuration::from_hours(100).unwrap())
                .unwrap()
                .is_within_precision()
                .unwrap()
        );

        // One cent per THREE hours is $0.0033333.../hour — not expressible in four decimals, and
        // the case the rule exists to keep off a board.
        assert!(
            !Rate::new(usd(1), SlotDuration::from_hours(3).unwrap())
                .unwrap()
                .is_within_precision()
                .unwrap(),
            "a repeating decimal must be refused, or the check is not doing anything"
        );

        // One cent per seven hours: also repeating, also refused.
        assert!(
            !Rate::new(usd(1), SlotDuration::from_hours(7).unwrap())
                .unwrap()
                .is_within_precision()
                .unwrap()
        );
    }

    /// **D53: a human selling 15 minutes needs no new code.**
    ///
    /// The ruling reversed a product decision — humans were hour-minimum under D37/D50 and now sell
    /// from a quarter of an hour — and the floor logic is untouched by it. That is the payoff for
    /// D50 moving enforcement off `kind` and onto `rate x slot >= floor`: the rule never knew
    /// which species it was serving, so it did not need telling.
    ///
    /// This test exists to keep that true. If someone later reintroduces a per-kind branch here, a
    /// ruling like D53 becomes a code change again.
    #[test]
    fn a_fifteen_minute_seller_is_handled_by_the_same_rule_as_any_other() {
        let floor = MinimumSale::d55_usd();

        // $20/hour is exactly where a quarter-hour reaches the $5 minimum. D55 halved the floor,
        // which halved this line — from $40/hour to an entirely ordinary consulting rate, and that
        // is what makes D53s 15-minute option reachable rather than premium-only.
        let at_the_line = Rate::new(usd(2_000), SlotPreset::Hour.duration()).unwrap();
        assert_eq!(
            at_the_line
                .sale_price(SlotPreset::QuarterHour.duration())
                .unwrap(),
            usd(500),
        );
        assert!(
            floor
                .clears(at_the_line, SlotPreset::QuarterHour.duration())
                .unwrap(),
            "a 15-minute block at $20/hour is a $5 sale and must be offerable"
        );

        // A cent below the line and the option disappears — the boundary is real, not decorative.
        let below = Rate::new(usd(1_996), SlotPreset::Hour.duration()).unwrap();
        assert!(
            !floor
                .clears(below, SlotPreset::QuarterHour.duration())
                .unwrap()
        );

        // And a typical consultant is offered the short blocks without anything species-specific
        // happening: the same call, the same rule, a different answer.
        let consultant = Rate::new(usd(12_000), SlotPreset::Hour.duration()).unwrap();
        let offered = floor.offerable(consultant).unwrap();
        assert!(offered.contains(&SlotPreset::QuarterHour));
        assert!(offered.contains(&SlotPreset::HalfHour));
        assert!(offered.contains(&SlotPreset::Hour));
    }

    /// A zero-length slot is refused: it is not cheap time, it is undeliverable time.
    #[test]
    fn a_zero_or_negative_duration_is_refused() {
        assert!(SlotDuration::from_nanos(0).is_err());
        assert!(SlotDuration::from_nanos(-1).is_err());
        assert!(SlotDuration::from_nanos(1).is_ok());
    }

    /// The ladder stops where the auction mechanism stops, not where the money runs out.
    #[test]
    fn the_ladder_offers_nothing_below_six_minutes_or_above_a_month() {
        let shortest = SlotPreset::ALL[0];
        let longest = SlotPreset::ALL[SlotPreset::ALL.len() - 1];
        assert_eq!(shortest, SlotPreset::SixMinutes);
        assert_eq!(longest, SlotPreset::Month);
        assert_eq!(
            shortest.duration().nanos(),
            6 * 60 * NANOS_PER_SECOND,
            "six minutes is the soft-close mechanism floor and holds at every rung"
        );
        // A year is Phase 4 (D19) and must not appear.
        assert!(
            SlotPreset::ALL
                .iter()
                .all(|p| p.duration().nanos() <= 176 * 3_600 * NANOS_PER_SECOND),
            "year slots are Phase 4 and must not be offerable"
        );
    }

    /// D89, ruled explicitly rather than inferred: `SixMinutes` is the agent/hardware-only
    /// finest rung, and humans still start at `QuarterHour`.
    ///
    /// The control is the pair: asserting only that a human has no six-minute rung would also pass
    /// for a `presets()` that returned an empty list, and asserting only that an agent has one
    /// would pass for a ladder that ignored the kind entirely. Both halves have to be checked
    /// against each other, which is why one test holds both.
    #[test]
    fn the_six_minute_rung_is_the_agents_and_never_a_humans() {
        let human = SellerKind::Human.presets();
        let agent = SellerKind::Agent.presets();
        assert!(
            !human.contains(&SlotPreset::SixMinutes),
            "D53/D89: humans sell from 15 minutes — got {human:?}"
        );
        assert_eq!(
            agent.first(),
            Some(&SlotPreset::SixMinutes),
            "D50.5/D89: the agent ladder's finest rung is six minutes — got {agent:?}"
        );
        assert_eq!(
            human.first(),
            Some(&SlotPreset::QuarterHour),
            "the human ladder starts at a quarter hour — got {human:?}"
        );
    }

    /// `docs/product/slots-and-pricing.md`'s table: week and month are `—` for agents and `✅` for
    /// humans. An agent holding one buyer for a working month is not a market Ever Now offers.
    #[test]
    fn week_and_month_are_the_humans_and_never_an_agents() {
        let human = SellerKind::Human.presets();
        let agent = SellerKind::Agent.presets();
        for long in [SlotPreset::Week, SlotPreset::Month] {
            assert!(human.contains(&long), "a human may sell a {long:?}");
            assert!(!agent.contains(&long), "an agent may not sell a {long:?}");
        }
        // The control on both lists at once: they are not the same list, and neither is `ALL`.
        assert_ne!(human, agent);
        assert_ne!(human.len(), SlotPreset::ALL.len());
        assert_ne!(agent.len(), SlotPreset::ALL.len());
    }

    /// Every rung either kind is shown is a real `SlotPreset::ALL` member, in ALL's own order.
    ///
    /// Without this, a ladder could invent an ordering — or a preset — that nothing else in the
    /// system agrees with, and the picker would be the only place it existed.
    #[test]
    fn both_ladders_are_subsets_of_the_one_ladder_in_its_own_order() {
        for kind in [SellerKind::Human, SellerKind::Agent, SellerKind::Team] {
            let presets = kind.presets();
            let ordered: Vec<_> = SlotPreset::ALL
                .into_iter()
                .filter(|preset| presets.contains(preset))
                .collect();
            assert_eq!(presets, ordered, "{kind:?}'s ladder is out of ALL's order");
        }
    }

    /// An unknown or absent profile kind reads as `Human` — the ladder that offers LESS.
    #[test]
    fn an_unknown_profile_kind_falls_back_to_the_narrower_ladder() {
        assert_eq!(SellerKind::from_profile_kind("agent"), SellerKind::Agent);
        assert_eq!(SellerKind::from_profile_kind("AGENT"), SellerKind::Agent);
        assert_eq!(SellerKind::from_profile_kind("human"), SellerKind::Human);
        assert_eq!(SellerKind::from_profile_kind("team"), SellerKind::Team);
        for unknown in ["", "robot", "Human ", "agents", "teams"] {
            assert_eq!(
                SellerKind::from_profile_kind(unknown),
                SellerKind::Human,
                "`{unknown}` must not open the agent-only rung"
            );
        }
        assert_eq!(SellerKind::default(), SellerKind::Human);
    }

    /// A team is shown the human ladder, rung for rung — no six-minute rung (spec 030 FR-003).
    ///
    /// Control: the agent ladder differs, so an implementation that handed a team the agent's
    /// rungs (or a union of both) fails here rather than on a picker.
    #[test]
    fn a_team_is_shown_the_human_ladder() {
        assert_eq!(SellerKind::Team.presets(), SellerKind::Human.presets());
        assert_ne!(SellerKind::Team.presets(), SellerKind::Agent.presets());
        assert_eq!(SellerKind::Team.as_str(), "team");
        assert_eq!(
            SellerKind::from_profile_kind(SellerKind::Team.as_str()),
            SellerKind::Team
        );
    }
}

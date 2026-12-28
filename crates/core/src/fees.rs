// SPDX-License-Identifier: Apache-2.0
//! Ever Now's fees: one marginal schedule per side, by calendar month (D115).
//!
//! # The rule (D115, amending D32 and D103)
//!
//! | | Up to the threshold in the month (**Starter**) | Above it (**Pro**) |
//! |---|---|---|
//! | Buyer, on top of the price | 5% | 3% |
//! | Seller, out of the price | 10% | 5% |
//!
//! The threshold is $1,000 of volume in a calendar month, UTC. The rates apply to the PART of a
//! price that falls in each band, like tax brackets, and the fee is rounded up ONCE over the whole
//! price, never per band, so the Rust, TypeScript and client-script copies agree to the cent
//! (FR-001, FR-002). Rank claims carry no fee at all (FR-009) and so never reach this module.
//!
//! # Why the volume is an input and not something this module reads
//!
//! The core holds no database driver. Which purchases count toward a buyer's month, and which
//! sales toward a seller's (FR-003, FR-007), is a question for the stores that hold them; this
//! module answers only "given that volume, what is the fee", which is the part three languages must
//! agree on.

use rust_decimal::Decimal;
use time::{Date, Month, OffsetDateTime, PrimitiveDateTime, Time};

use crate::{EverNowError, Money, Result};

/// One side's schedule: the monthly threshold and the two rates, in basis points.
///
/// Integers rather than [`Decimal`] rates because the fee is computed in integer arithmetic (one
/// ceiling over a sum of products), which is what the client script can also do exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FeeBand {
    /// The month's volume, minor units, that the Starter rate covers.
    pub threshold_minor: i64,
    /// The rate below the threshold, basis points (500 = 5%).
    pub starter_bps: i64,
    /// The rate above it, basis points.
    pub pro_bps: i64,
}

/// Basis points in one whole.
const BPS: i128 = 10_000;

impl FeeBand {
    /// D115's buyer side: 5% on the first $1,000 bought in the month, 3% above.
    pub const D115_BUYER: Self = Self {
        threshold_minor: 100_000,
        starter_bps: 500,
        pro_bps: 300,
    };

    /// D115's seller side: 10% on the first $1,000 of counted sales in the month, 5% above.
    pub const D115_SELLER: Self = Self {
        threshold_minor: 100_000,
        starter_bps: 1_000,
        pro_bps: 500,
    };

    /// The fee on `price` for someone whose volume already counted this month is `volume_minor`.
    ///
    /// `ceil((starter_part · starter_bps + pro_part · pro_bps) / 10_000)`, where `starter_part` is
    /// the part of the price still under the threshold and `pro_part` the rest (FR-001). A volume
    /// below zero (a month of refunds) counts as zero: nobody earns a band below Starter.
    ///
    /// # Errors
    /// [`EverNowError::Money`] on a negative price, a negative rate, or a result that does not fit.
    pub fn fee(self, price: Money, volume_minor: i64) -> Result<Money> {
        if price.minor() < 0 {
            return Err(EverNowError::money(
                "a fee is taken on a positive amount; reversing one is a separate operation",
            ));
        }
        if self.starter_bps < 0 || self.pro_bps < 0 || self.threshold_minor < 0 {
            return Err(EverNowError::money(
                "a fee schedule cannot hold a negative value",
            ));
        }
        let price_minor = i128::from(price.minor());
        let room = (i128::from(self.threshold_minor) - i128::from(volume_minor.max(0))).max(0);
        let starter_part = room.min(price_minor);
        let pro_part = price_minor - starter_part;
        let numerator =
            starter_part * i128::from(self.starter_bps) + pro_part * i128::from(self.pro_bps);
        // Ceiling division of a non-negative numerator.
        let fee = (numerator + BPS - 1) / BPS;
        let fee = i64::try_from(fee).map_err(|_| EverNowError::money("fee overflow"))?;
        Ok(Money::from_minor(fee, price.currency()))
    }

    /// The fee on `price` at the Starter rate throughout: someone with no volume this month.
    ///
    /// # Errors
    /// As [`Self::fee`].
    pub fn starter_fee(self, price: Money) -> Result<Money> {
        self.fee(price, 0)
    }

    /// The fee on `price` at the Pro rate throughout: someone already past the threshold.
    ///
    /// # Errors
    /// As [`Self::fee`].
    pub fn pro_fee(self, price: Money) -> Result<Money> {
        self.fee(price, self.threshold_minor)
    }

    /// Whether `fee` is one this schedule could have charged on `price`, at some volume.
    ///
    /// The fee falls as volume rises, so every legitimate fee lies between the all-Pro and the
    /// all-Starter figure. Settlement uses this to accept a fee frozen at quote time (FR-004,
    /// FR-008) while still refusing one built under a rate that was never in force.
    ///
    /// # Errors
    /// As [`Self::fee`], or on a currency mismatch.
    pub fn admits(self, price: Money, fee: Money) -> Result<bool> {
        let low = self.pro_fee(price)?;
        let high = self.starter_fee(price)?;
        Ok(fee.checked_cmp(low)? != core::cmp::Ordering::Less
            && fee.checked_cmp(high)? != core::cmp::Ordering::Greater)
    }

    /// Whether a month's volume earns the Pro tier: strictly MORE than the threshold (FR-010:
    /// $1,000 exactly is not Pro).
    #[must_use]
    pub const fn is_pro(self, volume_minor: i64) -> bool {
        volume_minor > self.threshold_minor
    }

    /// The Starter rate as a fraction, for the places that state a percentage.
    #[must_use]
    pub fn starter_rate(self) -> Decimal {
        Decimal::new(self.starter_bps, 4)
    }

    /// The Pro rate as a fraction.
    #[must_use]
    pub fn pro_rate(self) -> Decimal {
        Decimal::new(self.pro_bps, 4)
    }
}

/// Both sides' schedules: the fee configuration the host reads (D32 consequence 1, built by D115).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FeeSchedule {
    /// On top of the price, paid by the buyer.
    pub buyer: FeeBand,
    /// Out of the price, paid by the seller.
    pub seller: FeeBand,
}

impl FeeSchedule {
    /// The schedule as ruled by D115.
    ///
    /// A default, not the authority: deployments read the `fee_schedule` rows, and this is what a
    /// test or a database without them starts from. It equals the rows the migration seeds.
    pub const D115: Self = Self {
        buyer: FeeBand::D115_BUYER,
        seller: FeeBand::D115_SELLER,
    };
}

impl Default for FeeSchedule {
    fn default() -> Self {
        Self::D115
    }
}

/// Midnight UTC on the first day of `at`'s calendar month: where a month's volume starts.
#[must_use]
pub fn month_start(at: OffsetDateTime) -> OffsetDateTime {
    let at = at.to_offset(time::UtcOffset::UTC);
    first_of(at.year(), at.month())
}

/// Midnight UTC on the first day of the month BEFORE `at`'s: where the Pro badge's month starts.
#[must_use]
pub fn previous_month_start(at: OffsetDateTime) -> OffsetDateTime {
    let at = at.to_offset(time::UtcOffset::UTC);
    let (year, month) = match at.month() {
        Month::January => (at.year() - 1, Month::December),
        month => (at.year(), month.previous()),
    };
    first_of(year, month)
}

fn first_of(year: i32, month: Month) -> OffsetDateTime {
    // Day 1 exists in every month of every year `time` can represent.
    Date::from_calendar_date(year, month, 1).map_or(OffsetDateTime::UNIX_EPOCH, |date| {
        PrimitiveDateTime::new(date, Time::MIDNIGHT).assume_utc()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Currency;
    use time::macros::datetime;

    fn usd(minor: i64) -> Money {
        Money::from_minor(minor, Currency::Usd)
    }

    #[test]
    fn d115_acceptance_figures() {
        let buyer = FeeBand::D115_BUYER;
        // A buyer at $950 buying a $100 slot: 5% of $50 + 3% of $50 = $4.00.
        assert_eq!(buyer.fee(usd(10_000), 95_000).unwrap(), usd(400));
        assert_eq!(buyer.fee(usd(10_000), 0).unwrap(), usd(500));
        assert_eq!(buyer.fee(usd(10_000), 120_000).unwrap(), usd(300));

        let seller = FeeBand::D115_SELLER;
        // $600 then $500 in one month: $60, then 10% of $400 + 5% of $100 = $45.
        assert_eq!(seller.fee(usd(60_000), 0).unwrap(), usd(6_000));
        assert_eq!(seller.fee(usd(50_000), 60_000).unwrap(), usd(4_500));
        // The ruling's worked example: $5,000 in a month is $100 + $200.
        assert_eq!(seller.fee(usd(500_000), 0).unwrap(), usd(30_000));
    }

    #[test]
    fn one_round_up_over_the_whole_fee() {
        // $10.01 at 5%: 50.05 cents → 51, not a cent per band.
        assert_eq!(FeeBand::D115_BUYER.fee(usd(1_001), 0).unwrap(), usd(51));
        // Straddling: $0.30 under, $0.71 over → 1.5 + 2.13 = 3.63 → 4.
        assert_eq!(FeeBand::D115_BUYER.fee(usd(101), 99_970).unwrap(), usd(4));
        // A whole number stays whole.
        assert_eq!(FeeBand::D115_SELLER.fee(usd(6_000), 0).unwrap(), usd(600));
        assert_eq!(FeeBand::D115_BUYER.fee(usd(0), 0).unwrap(), usd(0));
    }

    #[test]
    fn negative_volume_counts_as_none_and_negative_price_is_refused() {
        assert_eq!(
            FeeBand::D115_BUYER.fee(usd(10_000), -50_000).unwrap(),
            usd(500)
        );
        assert!(FeeBand::D115_BUYER.fee(usd(-1), 0).is_err());
    }

    #[test]
    fn admits_every_fee_between_pro_and_starter_and_nothing_outside() {
        let band = FeeBand::D115_BUYER;
        assert!(band.admits(usd(10_000), usd(300)).unwrap());
        assert!(band.admits(usd(10_000), usd(400)).unwrap());
        assert!(band.admits(usd(10_000), usd(500)).unwrap());
        assert!(!band.admits(usd(10_000), usd(299)).unwrap());
        // D32's flat 10% buyer fee was never in D115's range.
        assert!(!band.admits(usd(10_000), usd(1_000)).unwrap());
    }

    #[test]
    fn pro_is_strictly_more_than_the_threshold() {
        assert!(!FeeBand::D115_SELLER.is_pro(100_000));
        assert!(FeeBand::D115_SELLER.is_pro(100_001));
    }

    #[test]
    fn months_are_utc_calendar_months() {
        assert_eq!(
            month_start(datetime!(2026-10-21 13:45 UTC)),
            datetime!(2026-10-01 0:00 UTC)
        );
        // 23:30 on the 31st in UTC-2 is already the 1st in UTC.
        assert_eq!(
            month_start(datetime!(2026-10-31 23:30 -2)),
            datetime!(2026-11-01 0:00 UTC)
        );
        assert_eq!(
            previous_month_start(datetime!(2026-01-15 0:00 UTC)),
            datetime!(2025-12-01 0:00 UTC)
        );
        assert_eq!(
            previous_month_start(datetime!(2026-10-21 0:00 UTC)),
            datetime!(2026-09-01 0:00 UTC)
        );
    }

    /// The fixed table the TypeScript and client-script copies are parity-tested against
    /// (`apps/web/src/money-input.test.ts`): `(price, volume, buyer fee, seller fee)`.
    #[test]
    fn parity_table() {
        for &(price, volume, buyer_fee, seller_fee) in PARITY {
            assert_eq!(
                FeeBand::D115_BUYER.fee(usd(price), volume).unwrap().minor(),
                buyer_fee,
                "buyer {price} at {volume}"
            );
            assert_eq!(
                FeeBand::D115_SELLER
                    .fee(usd(price), volume)
                    .unwrap()
                    .minor(),
                seller_fee,
                "seller {price} at {volume}"
            );
        }
    }

    const PARITY: &[(i64, i64, i64, i64)] = &[
        (500, 0, 25, 50),
        (10_000, 0, 500, 1_000),
        (10_000, 95_000, 400, 750),
        (10_000, 120_000, 300, 500),
        (1_001, 0, 51, 101),
        (101, 99_970, 4, 7),
        (123_457, 0, 5_704, 11_173),
        (123_457, 50_000, 4_704, 8_673),
        (99_999, 1, 5_000, 10_000),
        (2_000_000, 100_000, 60_000, 100_000),
    ];
}

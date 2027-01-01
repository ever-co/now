// SPDX-License-Identifier: Apache-2.0
//! What this deployment charges for a trial, and its deadlines (spec 040 FR-002).

use ever_now_core::{Currency, EverNowError, MinimumSale, Money, Result};
use time::Duration;

/// The verification fee, in minor units.
pub const FEE_ENV: &str = "EVER_NOW_TRIAL_FEE_MINOR";
/// The fee's ISO-4217 code. A listing in another currency cannot offer a trial.
pub const CURRENCY_ENV: &str = "EVER_NOW_TRIAL_FEE_CURRENCY";
/// The longest trial a listing may offer, in minutes.
pub const MAX_MINUTES_ENV: &str = "EVER_NOW_TRIAL_MAX_MINUTES";
/// How long a paid trial stays usable after its scheduled start, in days.
pub const VALIDITY_ENV: &str = "EVER_NOW_TRIAL_VALIDITY_DAYS";
/// How long an approved applicant has to pay, in hours.
pub const PAY_BY_ENV: &str = "EVER_NOW_TRIAL_PAY_BY_HOURS";
/// How long a seller has to decide, in days.
pub const DECIDE_BY_ENV: &str = "EVER_NOW_TRIAL_DECIDE_BY_DAYS";

/// The most minutes any deployment may allow (D124's cap, and the schema's four hours).
const MINUTES_CAP: i64 = 240;

/// A deployment's trial terms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrialPolicy {
    /// The flat verification fee, charged only after an approval.
    pub fee: Money,
    /// The longest trial, in minutes.
    pub max_minutes: i64,
    /// How long a paid trial stays usable, from its scheduled start.
    pub validity: Duration,
    /// How long an approval waits for its payment.
    pub pay_within: Duration,
    /// How long an application waits for a decision.
    pub decide_within: Duration,
}

impl TrialPolicy {
    /// D124's terms: $9, up to 240 minutes, valid 30 days, 48 hours to pay, 14 days to decide.
    #[must_use]
    pub const fn defaults() -> Self {
        Self {
            fee: Money::from_minor(900, Currency::Usd),
            max_minutes: MINUTES_CAP,
            validity: Duration::days(30),
            pay_within: Duration::hours(48),
            decide_within: Duration::days(14),
        }
    }

    /// The terms the environment states, each on its default when unset.
    ///
    /// # Errors
    /// As [`Self::from_lookup`].
    pub fn from_env(minimum: MinimumSale) -> Result<Self> {
        Self::from_lookup(&|name| std::env::var(name).ok(), minimum)
    }

    /// [`Self::from_env`] over any source of names.
    ///
    /// # Errors
    /// [`EverNowError::Invalid`] naming the key: a value that is not a number or is out of its
    /// range, an unknown currency, or a fee under the minimum sale — the smallest charge this
    /// deployment may take at all (D55).
    pub fn from_lookup(get: &dyn Fn(&str) -> Option<String>, minimum: MinimumSale) -> Result<Self> {
        let defaults = Self::defaults();
        let currency = match set(get, CURRENCY_ENV) {
            None => defaults.fee.currency(),
            Some(code) => Currency::from_code(&code)
                .map_err(|error| EverNowError::invalid(format!("{CURRENCY_ENV}: {error}")))?,
        };
        let fee = whole(get, FEE_ENV, defaults.fee.minor(), 1, 1_000_000)?;
        let floor = minimum.amount().minor();
        if fee < floor {
            return Err(EverNowError::invalid(format!(
                "{FEE_ENV}={fee} is under the minimum sale of {floor}, and no charge may be"
            )));
        }
        Ok(Self {
            fee: Money::from_minor(fee, currency),
            max_minutes: whole(get, MAX_MINUTES_ENV, defaults.max_minutes, 60, MINUTES_CAP)?,
            validity: Duration::days(whole(
                get,
                VALIDITY_ENV,
                defaults.validity.whole_days(),
                1,
                365,
            )?),
            pay_within: Duration::hours(whole(
                get,
                PAY_BY_ENV,
                defaults.pay_within.whole_hours(),
                1,
                720,
            )?),
            decide_within: Duration::days(whole(
                get,
                DECIDE_BY_ENV,
                defaults.decide_within.whole_days(),
                1,
                90,
            )?),
        })
    }

    /// [`Self::validity`] in days, as an approval writes it down.
    #[must_use]
    pub fn valid_days(&self) -> i16 {
        i16::try_from(self.validity.whole_days()).unwrap_or(i16::MAX)
    }

    /// Why a listing priced in `currency` cannot offer a trial of `hours`, or `None` when it can.
    #[must_use]
    pub fn refuses_offer(&self, hours: i16, currency: Currency) -> Option<String> {
        let longest = self.max_minutes / 60;
        if !(1..=longest).contains(&i64::from(hours)) {
            return Some(format!("a trial lasts 1 to {longest} whole hours"));
        }
        if currency != self.fee.currency() {
            return Some(format!(
                "the trial fee is charged in {}, so a listing priced in {} cannot offer a trial",
                self.fee.currency().code(),
                currency.code()
            ));
        }
        None
    }
}

/// A key's value, or `None` when it is unset or empty.
fn set(get: &dyn Fn(&str) -> Option<String>, name: &str) -> Option<String> {
    get(name)
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

/// A whole number between `low` and `high`, or `default` when the key is unset.
fn whole(
    get: &dyn Fn(&str) -> Option<String>,
    name: &str,
    default: i64,
    low: i64,
    high: i64,
) -> Result<i64> {
    let Some(raw) = set(get, name) else {
        return Ok(default);
    };
    raw.parse::<i64>()
        .ok()
        .filter(|value| (low..=high).contains(value))
        .ok_or_else(|| {
            EverNowError::invalid(format!(
                "{name} must be a whole number from {low} to {high}, not `{raw}`"
            ))
        })
}

#[cfg(test)]
mod tests {
    use super::{
        CURRENCY_ENV, Currency, DECIDE_BY_ENV, Duration, FEE_ENV, MAX_MINUTES_ENV, MinimumSale,
        Money, PAY_BY_ENV, TrialPolicy, VALIDITY_ENV,
    };

    fn read(pairs: &[(&str, &str)]) -> ever_now_core::Result<TrialPolicy> {
        TrialPolicy::from_lookup(
            &|name| {
                pairs
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| (*value).to_owned())
            },
            MinimumSale::d55_usd(),
        )
    }

    #[test]
    fn nothing_set_is_nine_dollars_and_the_ruled_deadlines() {
        let policy = read(&[]).unwrap();
        assert_eq!(policy, TrialPolicy::defaults());
        assert_eq!(policy.fee, Money::from_minor(900, Currency::Usd));
        assert_eq!(policy.pay_within, Duration::hours(48));
        assert_eq!(policy.decide_within, Duration::days(14));
        // An empty value is an unset one: a chart that templates every key sends these.
        assert_eq!(read(&[(FEE_ENV, " ")]).unwrap(), policy);
    }

    #[test]
    fn every_key_is_read() {
        let policy = read(&[
            (FEE_ENV, "1200"),
            (CURRENCY_ENV, "USD"),
            (MAX_MINUTES_ENV, "120"),
            (VALIDITY_ENV, "10"),
            (PAY_BY_ENV, "24"),
            (DECIDE_BY_ENV, "7"),
        ])
        .unwrap();
        assert_eq!(policy.fee, Money::from_minor(1_200, Currency::Usd));
        assert_eq!(policy.max_minutes, 120);
        assert_eq!(policy.validity, Duration::days(10));
        assert_eq!(policy.pay_within, Duration::hours(24));
        assert_eq!(policy.decide_within, Duration::days(7));
    }

    #[test]
    fn a_fee_under_the_minimum_sale_stops_the_boot_and_the_minimum_itself_does_not() {
        let refused = read(&[(FEE_ENV, "499")]).unwrap_err().to_string();
        assert!(refused.contains(FEE_ENV), "{refused}");
        assert!(refused.contains("500"), "{refused}");
        assert_eq!(read(&[(FEE_ENV, "500")]).unwrap().fee.minor(), 500);
    }

    #[test]
    fn a_malformed_value_names_its_key() {
        for (name, value) in [
            (FEE_ENV, "nine"),
            (CURRENCY_ENV, "ZZZ"),
            (MAX_MINUTES_ENV, "241"),
            (VALIDITY_ENV, "0"),
            (PAY_BY_ENV, "-1"),
            (DECIDE_BY_ENV, "1.5"),
        ] {
            let refused = read(&[(name, value)]).unwrap_err().to_string();
            assert!(refused.contains(name), "{name}={value}: {refused}");
        }
    }

    #[test]
    fn an_offer_keeps_to_the_cap() {
        let policy = TrialPolicy::defaults();
        assert_eq!(policy.refuses_offer(4, Currency::Usd), None);
        assert!(policy.refuses_offer(5, Currency::Usd).is_some());
        assert!(policy.refuses_offer(0, Currency::Usd).is_some());
        let shorter = read(&[(MAX_MINUTES_ENV, "120")]).unwrap();
        assert_eq!(shorter.refuses_offer(2, Currency::Usd), None);
        let refused = shorter.refuses_offer(3, Currency::Usd).unwrap();
        assert!(refused.contains("1 to 2"), "{refused}");
    }
}

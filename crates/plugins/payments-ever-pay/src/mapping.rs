// SPDX-License-Identifier: Apache-2.0
//! Pure translation between Ever Now's sale and Ever Pay's flow — no I/O, so every rule here has a
//! unit test.
//!
//! # A rate is the slot's price per the slot's length
//!
//! Ever Now sells a block of time for a price (time is the only unit, D31). Ever Pay accrues a
//! rate. The exact bridge is to state the rate **per the slot's own length**: `$30.00 per PT15M` is
//! the 15-minute slot, to the nanominor, with no division anywhere — Ever Pay accepts an ISO-8601
//! duration as `per` from one second to one week. Only a slot outside that range (shorter than a
//! second, not a whole number of seconds, or longer than a week) is restated per second or per
//! week, rounded DOWN at Ever Pay's nine decimals; the `cap` (= the price) is what keeps the total
//! exact there.
//!
//! # Fees are rates, never percentages
//!
//! The seller fee is the flow's `fees.application` leg and the buyer fee its `fees.surcharge` leg,
//! each stated in money per the same period as the rate — `$3.00 per PT15M` beside `$30.00 per
//! PT15M`, which Ever Pay shows as `$12.00/h` — and never as a percentage, in any field or string.

use ever_now_core::Money;
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::client::{Charge, Flow};
use crate::sale::Sale;

/// The `to` of both fee legs: the fees are Ever Now's.
pub const FEE_ACCOUNT: &str = "ever-now";

/// The prefix of every flow's `reference`.
pub const REFERENCE_PREFIX: &str = "ever-now:slot:";

/// Ever Pay's `per` range: one second to one week.
const MIN_PER_NS: i128 = 1_000_000_000;
const MAX_PER_NS: i128 = 7 * 86_400 * 1_000_000_000;
/// Ever Pay's default session limit for a clock flow; a longer slot states its own.
const DEFAULT_SESSION_NS: i128 = 24 * 3_600 * 1_000_000_000;
/// Ever Pay's longest session (`time_source.max_session` ≤ seven days).
const MAX_SESSION_NS: i128 = MAX_PER_NS;
/// How much shorter than the time left a running slot is priced, so its cap is reached before
/// `ends_at` although the flow starts after the price was decided: the decision, the rail's own
/// bookkeeping, the open and Ever Pay's start of accrual. Two seconds proved too thin on a loaded
/// host (the contract test's retried running slot accrued $1.86 and $1.91 of $2.00); the cap is
/// the price, so a wider margin only collects the same price a few seconds sooner.
const RUNNING_MARGIN_SECONDS: i64 = 5;
/// Ever Pay reads at most this many decimals on a rate amount (nanominor for a two-decimal
/// currency).
const RATE_DECIMALS: u32 = 9;

/// A mapping the sale cannot be expressed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unmappable(pub String);

impl std::fmt::Display for Unmappable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Minor units as a decimal string in major units: `12345` → `"123.45"`.
#[must_use]
pub fn decimal(minor: i64, exponent: u32) -> String {
    scaled_decimal(i128::from(minor), exponent)
}

fn scaled_decimal(value: i128, decimals: u32) -> String {
    let sign = if value < 0 { "-" } else { "" };
    let magnitude = value.unsigned_abs();
    if decimals == 0 {
        return format!("{sign}{magnitude}");
    }
    let unit = 10_u128.pow(decimals);
    format!(
        "{sign}{}.{:0width$}",
        magnitude / unit,
        magnitude % unit,
        width = decimals as usize
    )
}

/// Parses a decimal money string to minor units, refusing more precision than the currency has.
///
/// # Errors
/// [`Unmappable`] for anything that is not a plain decimal at the currency's precision.
pub fn minor_of(amount: &str, exponent: u32) -> Result<i64, Unmappable> {
    let bad = || Unmappable(format!("`{amount}` is not a money amount"));
    let (negative, digits) = match amount.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, amount),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    if whole.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
        || fraction.len() > exponent as usize
    {
        return Err(bad());
    }
    let mut padded = fraction.to_owned();
    while padded.len() < exponent as usize {
        padded.push('0');
    }
    let whole: i64 = whole.parse().map_err(|_| bad())?;
    let fraction: i64 = if padded.is_empty() {
        0
    } else {
        padded.parse().map_err(|_| bad())?
    };
    let scale = 10_i64.pow(exponent);
    let minor = whole
        .checked_mul(scale)
        .and_then(|w| w.checked_add(fraction))
        .ok_or_else(bad)?;
    Ok(if negative { -minor } else { minor })
}

/// A whole number of seconds as an ISO-8601 duration without months or years: `PT15M`, `PT1H30M`,
/// `P1DT2H`.
#[must_use]
pub fn iso_duration(seconds: i64) -> String {
    use std::fmt::Write as _;
    let mut rest = seconds.max(0);
    let days = rest / 86_400;
    rest %= 86_400;
    let hours = rest / 3_600;
    rest %= 3_600;
    let minutes = rest / 60;
    let secs = rest % 60;
    let mut out = String::from("P");
    // Writing to a `String` cannot fail.
    if days > 0 {
        let _ = write!(out, "{days}D");
    }
    if hours > 0 || minutes > 0 || secs > 0 || days == 0 {
        out.push('T');
        if hours > 0 {
            let _ = write!(out, "{hours}H");
        }
        if minutes > 0 {
            let _ = write!(out, "{minutes}M");
        }
        if secs > 0 || (hours == 0 && minutes == 0) {
            let _ = write!(out, "{secs}S");
        }
    }
    out
}

/// A rate as Ever Pay reads it: `{"amount", "currency", "per"}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RateSpec {
    /// Decimal major units.
    pub amount: String,
    /// ISO code.
    pub currency: &'static str,
    /// `second`, `week`, or an ISO-8601 duration.
    pub per: String,
}

impl RateSpec {
    /// The JSON Ever Pay takes.
    #[must_use]
    pub fn json(&self) -> Value {
        json!({ "amount": self.amount, "currency": self.currency, "per": self.per })
    }
}

/// `amount` spread over `window`, as a rate.
///
/// # Errors
/// [`Unmappable`] for an empty window, a negative amount, or a rate too small for Ever Pay's
/// nine decimals.
pub fn per_window(amount: Money, window: time::Duration) -> Result<RateSpec, Unmappable> {
    let window_ns = window.whole_nanoseconds();
    if window_ns <= 0 {
        return Err(Unmappable("the slot has no length".to_owned()));
    }
    if amount.minor() < 0 {
        return Err(Unmappable("a rate cannot be negative".to_owned()));
    }
    let currency = amount.currency();
    let exponent = currency.exponent();
    if window_ns % MIN_PER_NS == 0 && (MIN_PER_NS..=MAX_PER_NS).contains(&window_ns) {
        let seconds = i64::try_from(window_ns / MIN_PER_NS)
            .map_err(|_| Unmappable("the slot is too long".to_owned()))?;
        return Ok(RateSpec {
            amount: decimal(amount.minor(), exponent),
            currency: currency.code(),
            per: iso_duration(seconds),
        });
    }
    // Restated per second (short or fractional slots) or per week (long ones), rounded down.
    let (unit_ns, per) = if window_ns > MAX_PER_NS {
        (MAX_PER_NS, "week")
    } else {
        (MIN_PER_NS, "second")
    };
    let extra = RATE_DECIMALS.saturating_sub(exponent);
    let scaled = i128::from(amount.minor())
        .checked_mul(10_i128.pow(extra))
        .and_then(|v| v.checked_mul(unit_ns))
        .ok_or_else(|| Unmappable("the rate overflows".to_owned()))?
        / window_ns;
    if amount.minor() > 0 && scaled == 0 {
        return Err(Unmappable(format!(
            "{} over this slot is below Ever Pay's smallest rate",
            decimal(amount.minor(), exponent)
        )));
    }
    Ok(RateSpec {
        amount: scaled_decimal(scaled, exponent + extra),
        currency: currency.code(),
        per: per.to_owned(),
    })
}

fn rfc3339(at: OffsetDateTime) -> Result<String, Unmappable> {
    at.format(&Rfc3339)
        .map_err(|error| Unmappable(format!("unformattable instant: {error}")))
}

/// The `POST /v1/flows` body for a sale — decided ONCE, stored, and resent unchanged by every retry
/// (`store::decide_opening`).
///
/// A slot still ahead is scheduled: Ever Pay's reserve cadence authorizes its block on the
/// seller's account at `starts_at`. A slot already running opens at once — its block is authorized
/// now, which is also when a decline is learnt synchronously — and is priced over the time left.
///
/// # Errors
/// [`Unmappable`] when the slot is over, longer than Ever Pay's longest session, or its rate cannot
/// be stated.
pub fn flow_request(
    sale: &Sale,
    buyer: &str,
    seller: &str,
    now: OffsetDateTime,
    reservation: Option<&str>,
    movement: &str,
) -> Result<Value, Unmappable> {
    if sale.ends_at <= now {
        return Err(Unmappable(format!(
            "slot `{}` ended at {} before its capture reached Ever Pay; a flow accrues time as it \
             passes and cannot charge for time already gone",
            sale.slot_id,
            rfc3339(sale.ends_at)?
        )));
    }
    // The time the flow can still accrue in. A slot already running when its capture arrives (a
    // buy-now whose block starts at the sale, a capture retried late) is priced over the time LEFT,
    // a little shorter than it so the cap — the price — is reached before `ends_at` despite the
    // round trip: the buyer is charged the price Ever Now booked, never a fraction of it.
    let window = if sale.starts_at < now {
        let left = (sale.ends_at - now).whole_seconds() - RUNNING_MARGIN_SECONDS;
        time::Duration::seconds(left.max(1))
    } else {
        sale.ends_at - sale.starts_at
    };
    let window_ns = window.whole_nanoseconds();
    if window_ns > MAX_SESSION_NS {
        return Err(Unmappable(format!(
            "slot `{}` is longer than seven days, Ever Pay's longest session",
            sale.slot_id
        )));
    }
    let rate = per_window(sale.price, window)?;
    // The cap is the price (spec 008): Ever Pay authorizes a capped block for what the cap leaves
    // plus the payer's surcharge on it, so the buyer fee rides on top without widening the cap.
    let cap = sale.price;
    let mut body = json!({
        "payer": buyer,
        "payee": seller,
        "rate": rate.json(),
        "ends_at": rfc3339(sale.ends_at)?,
        "cap": {
            "amount": decimal(cap.minor(), cap.currency().exponent()),
            "currency": cap.currency().code(),
        },
        "reference": format!("{REFERENCE_PREFIX}{}", sale.slot_id),
        // One open flow per slot, enforced by Ever Pay as well: a second open for the
        // same reference while one is unclosed answers `409 flow_reference_in_use`, naming it.
        "unique_reference": true,
        "metadata": { "ever_now_slot": sale.slot_id, "ever_now_movement": movement },
    });
    // Always sent, so the body does not depend on the clock it was built at: Ever Pay starts a
    // flow whose `starts_at` is past at once, and a retry resends this body unchanged.
    body["starts_at"] = json!(rfc3339(sale.starts_at)?);
    let mut fees = serde_json::Map::new();
    if sale.seller_fee.is_positive() {
        let mut leg = per_window(sale.seller_fee, window)?.json();
        leg["to"] = json!(FEE_ACCOUNT);
        fees.insert("application".to_owned(), leg);
    }
    if sale.buyer_fee.is_positive() {
        let mut leg = per_window(sale.buyer_fee, window)?.json();
        leg["to"] = json!(FEE_ACCOUNT);
        fees.insert("surcharge".to_owned(), leg);
    }
    if !fees.is_empty() {
        body["fees"] = Value::Object(fees);
    }
    if window_ns > DEFAULT_SESSION_NS {
        // A clock flow pauses at its session limit (24 h by default); a longer slot states its own,
        // rounded up to the hour.
        let hour = 3_600 * MIN_PER_NS;
        let session = (window_ns + hour - 1) / hour * hour;
        let seconds = i64::try_from(session.min(MAX_SESSION_NS) / MIN_PER_NS)
            .map_err(|_| Unmappable("the slot is too long".to_owned()))?;
        body["time_source"] = json!({ "kind": "clock", "max_session": iso_duration(seconds) });
    }
    if let Some(reservation) = reservation {
        body["funding"] = json!({ "reservation": reservation });
    }
    Ok(body)
}

/// How long Ever Pay may still be running a request it was sent: it takes over an unanswered
/// `Idempotency-Key` after five minutes (its `idempotency::claim`), so an
/// opening last sent under a key longer ago than this that left no flow cannot open one any more.
/// Kept past Pay's own window rather than relying on `unique_reference` alone: the reference
/// guard refuses a second OPEN flow, and this keeps a new key from racing an old one at all.
pub const IN_FLIGHT_WINDOW: time::Duration = time::Duration::minutes(6);

/// How old a refund leg whose outcome is unknown may be and still be sent again blind.
/// Ever Pay replays a key's stored answer for 24 h; past that, the same key may
/// make the refund a second time, or be refused as exceeding what is left. An hour short of the
/// window, for clock and queue slack.
pub const REPLAY_WINDOW_GUARD: time::Duration = time::Duration::hours(23);

/// The key a retried opening — one that left no flow at Ever Pay — is sent under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryKey {
    /// The same key and body: Ever Pay replays, answers `in_flight`, or runs it if it never landed.
    Same,
    /// The same key with the body decided now. If the first send never landed, this one runs;
    /// if it did, Ever Pay refuses the other body (`idempotency_key_reused`) — never two flows.
    SameNewBody,
    /// A new key (`<key>#<attempt>`) with the body decided now: nothing sent under the old key can
    /// still be running, and it opened no flow, so a new key cannot make a second one.
    New,
}

/// Which key a retried opening goes under, from how long ago anything sent under its current key
/// could last have started RUNNING at Ever Pay (`None`: nothing was ever sent under it) and
/// whether pricing it now changed its body.
///
/// A new key only once nothing under the old one can be running: Ever Pay checks a body against
/// its key BEFORE it says a request is in flight, so a new body under a new key while an earlier
/// send is still running would open the slot's flow twice. The age is measured from the LAST send
/// that may have run — never from when the key was first used, which a same-key resend with a new
/// body does not move (sends at 0/15/45 s lost, the 105 s one running, "older than the
/// window" at 225 s by the key's age, and a second flow opened beside the first).
#[must_use]
pub fn retry_key(since_sent: Option<time::Duration>, body_changed: bool) -> RetryKey {
    if since_sent.is_some_and(|age| age > IN_FLIGHT_WINDOW) {
        RetryKey::New
    } else if body_changed {
        RetryKey::SameNewBody
    } else {
        RetryKey::Same
    }
}

/// Whether a flow came back refused: its block's authorization was declined.
#[must_use]
pub fn declined(flow: &Flow) -> bool {
    flow.status == "paused" && flow.paused_reason.as_deref() == Some("charge_failed")
}

/// The decline code of a refused flow, from its newest failed authorization or capture.
///
/// `charges` come in Ever Pay's order: `GET /v1/flows/{id}/charges` lists a flow's charges by
/// `created_at`, ascending — oldest first — and unpaged, so the newest is the LAST that matches.
#[must_use]
pub fn decline_code(charges: &[Charge]) -> String {
    charges
        .iter()
        .rev()
        .find(|c| {
            matches!(c.kind.as_str(), "authorize" | "capture" | "charge") && c.status == "failed"
        })
        .and_then(|c| c.failure.as_ref())
        .map_or_else(|| "charge_failed".to_owned(), |f| f.code.clone())
}

/// One refund to make: which charge, how much.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefundLeg {
    /// `chg_…`
    pub charge: String,
    /// Minor units.
    pub minor: i64,
}

/// Splits a refund across a flow's captures, newest first, never taking more from a charge than is
/// left on it. Returns the legs and the part no capture covers — money that was never taken from
/// the buyer's card (the slot ran short, or never started), so returning it moves nothing.
///
/// `captures` come in Ever Pay's order — oldest first, as `GET /v1/flows/{id}/charges` lists them
/// (by `created_at`, ascending, unpaged) — so the plan walks them from the end.
#[must_use]
pub fn refund_plan(captures: &[(String, i64)], amount: i64) -> (Vec<RefundLeg>, i64) {
    let mut left = amount.max(0);
    let mut legs = Vec::new();
    for (charge, remaining) in captures.iter().rev() {
        if left == 0 {
            break;
        }
        let take = (*remaining).min(left);
        if take > 0 {
            legs.push(RefundLeg {
                charge: charge.clone(),
                minor: take,
            });
            left -= take;
        }
    }
    (legs, left)
}

/// How much of a refund may be "money never taken" — returned without a capture to take it from.
///
/// Only on a flow that is OVER (a running flow may still capture it), only what the sale charged
/// beyond what was captured, and less whatever earlier refunds already returned that way.
#[must_use]
pub fn never_taken(closed: bool, sale_charged: i64, captured: i64, already: i64) -> i64 {
    if closed {
        ((sale_charged - captured).max(0) - already).max(0)
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FEE_ACCOUNT, IN_FLIGHT_WINDOW, RefundLeg, RetryKey, decimal, decline_code, declined,
        flow_request, iso_duration, minor_of, never_taken, per_window, refund_plan, retry_key,
    };
    use crate::client::{Accrued, Charge, Flow};
    use crate::sale::Sale;
    use ever_now_core::{Currency, Money};
    use time::macros::datetime;
    use time::{Duration, OffsetDateTime};

    fn usd(minor: i64) -> Money {
        Money::from_minor(minor, Currency::Usd)
    }

    fn sale(start: OffsetDateTime, length: Duration, price: i64) -> Sale {
        Sale {
            slot_id: "slot_1".into(),
            seller_account: "01SELLER".into(),
            starts_at: start,
            ends_at: start + length,
            price: usd(price),
            // 5% buyer fee, 10% seller fee (the Starter band).
            buyer_fee: usd(price / 20),
            seller_fee: usd(price / 10),
        }
    }

    #[test]
    fn decimals_round_trip_at_the_currency_precision() {
        assert_eq!(decimal(12_000, 2), "120.00");
        assert_eq!(decimal(5, 2), "0.05");
        assert_eq!(decimal(-150, 2), "-1.50");
        assert_eq!(minor_of("120.00", 2).unwrap(), 12_000);
        assert_eq!(minor_of("0.5", 2).unwrap(), 50);
        assert_eq!(minor_of("7", 2).unwrap(), 700);
        // Controls: more precision than the currency has, and junk, are refused.
        assert!(minor_of("0.001", 2).is_err());
        assert!(minor_of("1,00", 2).is_err());
        assert!(minor_of("", 2).is_err());
    }

    #[test]
    fn durations_are_iso_8601_without_months() {
        assert_eq!(iso_duration(1), "PT1S");
        assert_eq!(iso_duration(900), "PT15M");
        assert_eq!(iso_duration(3_600), "PT1H");
        assert_eq!(iso_duration(5_400), "PT1H30M");
        assert_eq!(iso_duration(86_400), "P1D");
        assert_eq!(iso_duration(93_600), "P1DT2H");
        assert_eq!(iso_duration(604_800), "P7D");
        assert_eq!(iso_duration(0), "PT0S");
    }

    /// The spec's own worked example: a 1-hour slot at $120 is `$120.00 per PT1H`, the seller fee
    /// `$12.00 per PT1H`, the buyer fee `$6.00 per PT1H` — rates, never percentages.
    #[test]
    fn the_one_hour_slot_at_120_dollars_maps_to_rates_per_its_own_length() {
        let start = datetime!(2026-11-06 12:00 UTC);
        let body = flow_request(
            &sale(start, Duration::hours(1), 12_000),
            "pyr_1",
            "pye_1",
            start - Duration::minutes(10),
            None,
            "ever-pay:01ENTRY",
        )
        .unwrap();
        assert_eq!(body["payer"], "pyr_1");
        assert_eq!(body["payee"], "pye_1");
        assert_eq!(body["rate"]["amount"], "120.00");
        assert_eq!(body["rate"]["per"], "PT1H");
        assert_eq!(body["cap"]["amount"], "120.00");
        assert_eq!(body["fees"]["application"]["amount"], "12.00");
        assert_eq!(body["fees"]["application"]["per"], "PT1H");
        assert_eq!(body["fees"]["application"]["to"], FEE_ACCOUNT);
        assert_eq!(body["fees"]["surcharge"]["amount"], "6.00");
        assert_eq!(body["reference"], "ever-now:slot:slot_1");
        assert_eq!(body["starts_at"], "2026-11-06T12:00:00Z");
        assert_eq!(body["ends_at"], "2026-11-06T13:00:00Z");
        assert!(body.get("funding").is_none());
        assert!(
            body.get("time_source").is_none(),
            "an hour is inside the default session"
        );
        // No field anywhere states a percentage.
        assert!(!body.to_string().contains('%'));
    }

    #[test]
    /// A slot already running is priced over the time LEFT, so the buyer is charged the
    /// whole price Ever Now booked — not the share of it that the remaining minutes would accrue at
    /// the full slot's rate. The cap stays the price.
    fn a_slot_already_running_is_priced_over_the_time_left() {
        let start = datetime!(2026-11-06 12:00 UTC);
        let body = flow_request(
            &sale(start, Duration::minutes(15), 3_000),
            "pyr_1",
            "pye_1",
            start + Duration::minutes(1),
            Some("rsv_1"),
            "k",
        )
        .unwrap();
        // 14 minutes left, less the margin: the whole $30.00 accrues in 13 m 55 s.
        assert_eq!(body["rate"]["per"], "PT13M55S");
        assert_eq!(body["rate"]["amount"], "30.00");
        assert_eq!(body["cap"]["amount"], "30.00");
        assert_eq!(body["fees"]["application"]["per"], "PT13M55S");
        assert_eq!(body["funding"]["reservation"], "rsv_1");
        // The control: the same sale before its start is priced over its own length.
        let ahead = flow_request(
            &sale(start, Duration::minutes(15), 3_000),
            "pyr_1",
            "pye_1",
            start - Duration::minutes(1),
            None,
            "k",
        )
        .unwrap();
        assert_eq!(ahead["rate"]["per"], "PT15M");
    }

    /// `starts_at` is sent whether or not the slot has begun, so the body a retry
    /// resends never differs from the first by what the clock said.
    #[test]
    fn starts_at_is_always_sent() {
        let start = datetime!(2026-11-06 12:00 UTC);
        for now in [start - Duration::minutes(5), start + Duration::minutes(5)] {
            let body = flow_request(
                &sale(start, Duration::hours(1), 12_000),
                "p",
                "q",
                now,
                None,
                "k",
            )
            .unwrap();
            assert_eq!(body["starts_at"], "2026-11-06T12:00:00Z", "at {now}");
        }
    }

    #[test]
    fn a_slot_that_is_over_or_too_long_is_refused() {
        let start = datetime!(2026-11-06 12:00 UTC);
        let over = flow_request(
            &sale(start, Duration::hours(1), 12_000),
            "p",
            "q",
            start + Duration::hours(2),
            None,
            "k",
        )
        .unwrap_err();
        assert!(over.0.contains("cannot charge for time already gone"));
        let long = flow_request(
            &sale(start, Duration::days(8), 12_000),
            "p",
            "q",
            start,
            None,
            "k",
        )
        .unwrap_err();
        assert!(long.0.contains("seven days"));
    }

    #[test]
    fn a_multi_day_slot_states_its_session_limit() {
        let start = datetime!(2026-11-06 12:00 UTC);
        let body = flow_request(
            &sale(start, Duration::hours(36), 360_000),
            "p",
            "q",
            start - Duration::hours(1),
            None,
            "k",
        )
        .unwrap();
        assert_eq!(body["time_source"]["max_session"], "P1DT12H");
        assert_eq!(body["rate"]["per"], "P1DT12H");
    }

    #[test]
    fn a_fractional_slot_is_restated_per_second_and_rounded_down() {
        // $5.00 over 1.5 s is $3.333333333… per second; Ever Pay reads nine decimals.
        let rate = per_window(usd(500), Duration::milliseconds(1_500)).unwrap();
        assert_eq!(rate.per, "second");
        assert_eq!(rate.amount, "3.333333333");
        // A sub-second slot too.
        let rate = per_window(usd(500), Duration::milliseconds(250)).unwrap();
        assert_eq!(rate.amount, "20.000000000");
        // The control: a whole-second slot inside the range is stated exactly, per itself.
        let rate = per_window(usd(500), Duration::seconds(90)).unwrap();
        assert_eq!(
            (rate.amount.as_str(), rate.per.as_str()),
            ("5.00", "PT1M30S")
        );
    }

    #[test]
    fn refunds_take_newest_captures_first_and_report_what_was_never_taken() {
        // In Ever Pay's order: oldest first.
        let captures = vec![("chg_old".to_owned(), 500), ("chg_new".to_owned(), 300)];
        let (legs, uncovered) = refund_plan(&captures, 600);
        assert_eq!(
            legs,
            vec![
                RefundLeg {
                    charge: "chg_new".into(),
                    minor: 300
                },
                RefundLeg {
                    charge: "chg_old".into(),
                    minor: 300
                },
            ]
        );
        assert_eq!(uncovered, 0);
        // A slot cancelled before it started: nothing was captured, everything is uncovered.
        let (legs, uncovered) = refund_plan(&[], 12_600);
        assert!(legs.is_empty());
        assert_eq!(uncovered, 12_600);
        // A charge already fully refunded contributes nothing.
        let (legs, uncovered) = refund_plan(&[("chg".to_owned(), 0)], 100);
        assert!(legs.is_empty());
        assert_eq!(uncovered, 100);
    }

    /// Ever Pay lists a flow's charges oldest first, so the newest refusal
    /// — the one that paused or ended the flow — is the LAST in the list.
    #[test]
    fn the_decline_code_is_the_newest_refusals() {
        let refused = |id: &str, code: &str| -> Charge {
            serde_json::from_value(serde_json::json!({
                "id": id,
                "kind": "authorize",
                "status": "failed",
                "amount": { "amount": "2.10", "currency": "USD", "minor": 210 },
                "application_fee": { "amount": "0.00", "currency": "USD", "minor": 0 },
                "failure": { "code": code },
            }))
            .expect("a charge as Ever Pay writes it")
        };
        assert_eq!(
            decline_code(&[
                refused("chg_old", "expired_card"),
                refused("chg_new", "insufficient_funds"),
            ]),
            "insufficient_funds"
        );
    }

    /// "never taken" is bounded by what the sale charged less what was captured, is
    /// shared by every refund of the flow, and is nothing at all while the flow can still capture.
    #[test]
    fn money_never_taken_is_bounded_by_what_was_not_captured() {
        // A $31.50 sale that captured $20.00 before its card refused: $11.50 was never taken.
        assert_eq!(never_taken(true, 3_150, 2_000, 0), 1_150);
        // An earlier refund already returned $10.00 of it: $1.50 is left to return that way.
        assert_eq!(never_taken(true, 3_150, 2_000, 1_000), 150);
        // Everything captured: none of a refund may be "never taken".
        assert_eq!(never_taken(true, 3_150, 3_150, 0), 0);
        // Still running, or its final capture pending: none — the money may yet be taken.
        assert_eq!(never_taken(false, 3_150, 0, 0), 0);
        // Never negative, whatever the inputs.
        assert_eq!(never_taken(true, 3_150, 2_000, 5_000), 0);
    }

    #[test]
    fn only_a_charge_failed_pause_is_a_decline() {
        let flow = |status: &str, reason: Option<&str>| Flow {
            id: "flow_1".into(),
            status: status.into(),
            paused_reason: reason.map(str::to_owned),
            accrued: Accrued {
                amount: "0.00".into(),
                minor: None,
            },
            charged: Accrued {
                amount: "0.00".into(),
                minor: None,
            },
            reference: None,
            payer: None,
            metadata: serde_json::Value::Null,
            sync: serde_json::Value::Null,
            rate_exact: serde_json::Value::Null,
            fees: serde_json::Value::Null,
        };
        assert!(declined(&flow("paused", Some("charge_failed"))));
        assert!(!declined(&flow("paused", Some("requested"))));
        assert!(!declined(&flow("scheduled", None)));
        assert!(!declined(&flow("active", None)));
    }

    #[test]
    fn a_retry_takes_a_new_key_only_once_nothing_under_the_old_one_can_be_running() {
        let minute = time::Duration::minutes(1);
        // Sent recently: that send may still be running at Ever Pay — same key, whatever the body.
        assert_eq!(retry_key(Some(minute), false), RetryKey::Same);
        assert_eq!(retry_key(Some(minute), true), RetryKey::SameNewBody);
        assert_eq!(
            retry_key(Some(IN_FLIGHT_WINDOW), true),
            RetryKey::SameNewBody
        );
        // Never sent under this key: nothing can be running, and the key is free — kept.
        assert_eq!(retry_key(None, true), RetryKey::SameNewBody);
        assert_eq!(retry_key(None, false), RetryKey::Same);
        // Last sent long ago and no flow: nothing under the key can still open one — a new key.
        let old = IN_FLIGHT_WINDOW + time::Duration::seconds(1);
        assert_eq!(retry_key(Some(old), true), RetryKey::New);
        assert_eq!(retry_key(Some(old), false), RetryKey::New);
        assert!(
            IN_FLIGHT_WINDOW > 5 * minute,
            "past Ever Pay's own five-minute takeover of an unanswered key"
        );
    }
}

// SPDX-License-Identifier: Apache-2.0
//! The board filters this plugin answers (spec 036): `rate` and `starts`.
//!
//! A board filter narrows a READ: nothing on the sale path calls this module, and nothing here
//! writes, locks or decides (D50 §1). Each function takes the board's whole pool at once and reads
//! it in a fixed number of batched queries — never one per row (FR-016) — from this plugin's own
//! tables only; the API intersects the answer with the profiles plugin's (constitution I).
//!
//! # The market read's numbers, not a second opinion of them
//!
//! A row matches on what `GET /v1/sellers/{seller}/market` would state for that seller now
//! ([`crate::service::market_state`]): the floor and block of the open round when one is open and of
//! the listing otherwise ("book now from", D9 rule 2), and the concrete start the read commits to
//! (D36). The start is computed from the same pieces in the same order — [`ListingRow::as_idle`],
//! [`operator::first_start`] over the seller's windows with the open round's own hold set aside
//! (spec 034 FR-039/FR-040), and [`engine::slot_commitment`] — and
//! `crates/plugins/auction/tests/matching.rs` holds the two level on a fixture of every branch.
//! The market read itself is not called per seller: it takes the listing lock and reads per row,
//! which is the shape FR-016 rules out.
//!
//! # The rate is exact
//!
//! `floor × 3600 / block seconds`, compared against a band's bounds by cross-multiplying in `i128`
//! rather than dividing (D72: no float, and no rounding either) — so a $50.00 hour is in `50-100`,
//! never in `25-50`, whatever the block length. USD only: a listing in another currency matches no
//! band, because nothing converts (D72 2.4).

use std::collections::{HashMap, HashSet};

use ever_now_core::{Currency, Money, Result};
use sqlx::{PgConnection, Row as _};
use time::{Duration, OffsetDateTime};

use crate::engine;
use crate::fixed::{ListingMode, Pricing};
use crate::operator::{self, StartRule, Window};
use crate::store::{ListingRow, upstream};

/// The one currency a rate band is stated in (D72 2.4).
const BAND_CURRENCY: &str = "USD";

/// Nanoseconds in an hour: the rate's denominator.
const HOUR_NANOS: i128 = 3_600_000_000_000;

/// An hourly-rate band, in US dollars (spec 036 OP-036-2). Half-open: `[25, 50)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RateBand {
    /// Under $25 an hour.
    Under25,
    /// $25 up to, not including, $50.
    From25To50,
    /// $50 up to, not including, $100.
    From50To100,
    /// $100 an hour and over.
    From100,
}

impl RateBand {
    /// Every band, cheapest first — the order a refusal lists them.
    pub const ALL: [Self; 4] = [
        Self::Under25,
        Self::From25To50,
        Self::From50To100,
        Self::From100,
    ];

    /// The query spelling.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::Under25 => "lt25",
            Self::From25To50 => "25-50",
            Self::From50To100 => "50-100",
            Self::From100 => "100-plus",
        }
    }

    /// Parses the query spelling, exactly; `None` for anything else.
    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|band| band.token() == token)
    }

    /// The band's bounds in USD minor units per hour: inclusive below, exclusive above.
    const fn bounds(self) -> (Option<i128>, Option<i128>) {
        match self {
            Self::Under25 => (None, Some(2_500)),
            Self::From25To50 => (Some(2_500), Some(5_000)),
            Self::From50To100 => (Some(5_000), Some(10_000)),
            Self::From100 => (Some(10_000), None),
        }
    }

    /// Whether `floor_minor` for a block of `block_nanos` is an hourly rate inside this band.
    ///
    /// `rate = floor × HOUR / block`, so `lower ≤ rate` is `lower × block ≤ floor × HOUR` and
    /// `rate < upper` is `floor × HOUR < upper × block`: exact in integers, no division at all. A
    /// block that is not positive has no rate and is in no band.
    #[must_use]
    pub fn holds(self, floor_minor: i64, block_nanos: i64) -> bool {
        if block_nanos <= 0 {
            return false;
        }
        let scaled = i128::from(floor_minor) * HOUR_NANOS;
        let block = i128::from(block_nanos);
        let (lower, upper) = self.bounds();
        lower.is_none_or(|lower| lower * block <= scaled)
            && upper.is_none_or(|upper| scaled < upper * block)
    }
}

/// How soon a start must be for `starts` (spec 036 *The facets*).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum StartsWithin {
    /// Within 24 hours.
    Day,
    /// Within 7 days.
    Week,
}

impl StartsWithin {
    /// Every value, sooner first.
    pub const ALL: [Self; 2] = [Self::Day, Self::Week];

    /// The query spelling.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::Day => "24h",
            Self::Week => "7d",
        }
    }

    /// Parses the query spelling, exactly; `None` for anything else.
    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|within| within.token() == token)
    }

    /// The window a start must fall in, from the request's instant.
    #[must_use]
    pub const fn duration(self) -> Duration {
        match self {
            Self::Day => Duration::hours(24),
            Self::Week => Duration::days(7),
        }
    }
}

/// The open round's terms, as far as the market read's floor and start use them.
#[derive(Debug, Clone)]
struct RoundTerms {
    id: String,
    block: Duration,
    floor_minor: i64,
    currency: String,
    lead_offset: Duration,
    scheduled_close: OffsetDateTime,
}

/// One seller's listing and open round, read together.
#[derive(Debug, Clone)]
struct Terms {
    listing: ListingRow,
    currency: String,
    round: Option<RoundTerms>,
}

impl Terms {
    /// The next slot's floor, its currency and its block: the round's when one is open, the
    /// listing's otherwise — exactly the `floor_minor`, `currency` and `block_nanos` the market
    /// read sends on each branch.
    ///
    /// A fixed-price listing has no floor a buyer pays and no round (spec 037): its live price is
    /// the hourly list price, stated per one hour.
    fn next_slot(&self) -> (i64, &str, Duration) {
        if self.listing.is_fixed_price()
            && let Some(list_price) = self.listing.pricing.list_price
        {
            return (
                list_price.minor(),
                self.currency.as_str(),
                Duration::hours(1),
            );
        }
        self.round.as_ref().map_or(
            (
                self.listing.floor.minor(),
                self.currency.as_str(),
                self.listing.block,
            ),
            |round| (round.floor_minor, round.currency.as_str(), round.block),
        )
    }
}

/// The listings and open rounds of `sellers`, in one query. A seller with no listing is absent;
/// so is a row this build cannot read (an unknown currency or start rule), which the market read
/// could not render either — a filter matches it on nothing rather than failing the whole board.
async fn read_terms(conn: &mut PgConnection, sellers: &[String]) -> Result<HashMap<String, Terms>> {
    if sellers.is_empty() {
        return Ok(HashMap::new());
    }
    // `status = 'open'` admits at most one round per seller (the partial unique index, D74 §2.11).
    let rows = sqlx::query(
        "SELECT l.seller, l.block_nanos, l.floor_minor, l.currency, l.pending_floor_minor,
                l.paused, l.escrow, l.lead_offset_nanos, l.start_rule,
                COALESCE(r.queue_until, l.queue_until) AS queue_until,
                l.mode, l.list_price_minor,
                r.id AS round_id, r.block_nanos AS round_block_nanos,
                r.floor_minor AS round_floor_minor, r.currency AS round_currency,
                r.lead_offset_nanos AS round_lead_offset_nanos, r.scheduled_close
           FROM p_auction.listing l
           LEFT JOIN p_auction.round r ON r.seller = l.seller AND r.status = 'open'
          WHERE l.seller = ANY($1)",
    )
    .bind(sellers)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    let mut out = HashMap::with_capacity(rows.len());
    for row in &rows {
        let seller: String = row.try_get("seller").map_err(upstream)?;
        let currency: String = row.try_get("currency").map_err(upstream)?;
        let start_rule: String = row.try_get("start_rule").map_err(upstream)?;
        let mode: String = row.try_get("mode").map_err(upstream)?;
        let (Ok(money), Some(start_rule), Some(mode)) = (
            Currency::from_code(&currency),
            StartRule::parse(&start_rule),
            ListingMode::parse(&mode),
        ) else {
            continue;
        };
        let listing = ListingRow {
            // The rate a row is filtered by is the list price on a fixed-price listing (spec 037
            // FR-025); the offers and billing mode are not read here, nothing below uses them.
            pricing: Pricing {
                mode,
                list_price: row
                    .try_get::<Option<i64>, _>("list_price_minor")
                    .map_err(upstream)?
                    .map(|minor| Money::from_minor(minor, money)),
                ..Pricing::default()
            },
            // Not read here either: no filter asks about trials.
            trial_hours: None,
            settlement: crate::pool::Settlement::Block,
            seller: seller.clone(),
            block: Duration::nanoseconds(row.try_get("block_nanos").map_err(upstream)?),
            floor: Money::from_minor(row.try_get("floor_minor").map_err(upstream)?, money),
            pending_floor: row
                .try_get::<Option<i64>, _>("pending_floor_minor")
                .map_err(upstream)?
                .map(|minor| Money::from_minor(minor, money)),
            paused: row.try_get("paused").map_err(upstream)?,
            escrow: row.try_get("escrow").map_err(upstream)?,
            lead_offset: Duration::nanoseconds(row.try_get("lead_offset_nanos").map_err(upstream)?),
            queue_until: row.try_get("queue_until").map_err(upstream)?,
            start_rule,
        };
        let round = match row
            .try_get::<Option<String>, _>("round_id")
            .map_err(upstream)?
        {
            None => None,
            Some(id) => Some(RoundTerms {
                id,
                block: Duration::nanoseconds(row.try_get("round_block_nanos").map_err(upstream)?),
                floor_minor: row.try_get("round_floor_minor").map_err(upstream)?,
                currency: row.try_get("round_currency").map_err(upstream)?,
                lead_offset: Duration::nanoseconds(
                    row.try_get("round_lead_offset_nanos").map_err(upstream)?,
                ),
                scheduled_close: row.try_get("scheduled_close").map_err(upstream)?,
            }),
        };
        out.insert(
            seller,
            Terms {
                listing,
                currency,
                round,
            },
        );
    }
    Ok(out)
}

/// Of `sellers`, the ones whose next slot's hourly rate is in `band` (FR-008). Paused sellers are
/// matched — a pause is not a price — and a seller with no listing never is.
///
/// # Errors
/// [`ever_now_core::EverNowError::Upstream`] on storage failure.
pub async fn matching_rate(
    conn: &mut PgConnection,
    sellers: &[String],
    band: RateBand,
) -> Result<HashSet<String>> {
    let terms = read_terms(conn, sellers).await?;
    Ok(terms
        .into_iter()
        .filter(|(_, terms)| {
            let (floor_minor, currency, block) = terms.next_slot();
            currency == BAND_CURRENCY
                && i64::try_from(block.whole_nanoseconds())
                    .is_ok_and(|block_nanos| band.holds(floor_minor, block_nanos))
        })
        .map(|(seller, _)| seller)
        .collect())
}

/// What the market read would commit one seller to now, as `starts` reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NextStart {
    /// The concrete start (D36), or `None` when the market read offers none — an operator-slot
    /// listing with no free window in the horizon (spec 034 FR-042).
    pub start: Option<OffsetDateTime>,
    /// The listing's own pause (D43): a paused seller is matched by no start.
    pub paused: bool,
}

/// The start [`crate::service::market_state`] commits to now, for every seller of `sellers` with a
/// listing, from two batched reads beside the listing's: the open rounds' operator holds and, for
/// the sellers that start in windows, the at most two windows each that can decide the start.
///
/// # Errors
/// [`ever_now_core::EverNowError::Upstream`] on storage failure.
pub async fn next_starts(
    conn: &mut PgConnection,
    sellers: &[String],
    now: OffsetDateTime,
) -> Result<HashMap<String, NextStart>> {
    starts_until(conn, sellers, now, now + operator::HORIZON).await
}

/// Of `sellers`, the ones whose next start is within `within` of `now` and whose listing is not
/// paused (FR-009). A seller with no listing, or with no start to offer, never matches.
///
/// # Errors
/// [`ever_now_core::EverNowError::Upstream`] on storage failure.
pub async fn matching_start(
    conn: &mut PgConnection,
    sellers: &[String],
    within: StartsWithin,
    now: OffsetDateTime,
) -> Result<HashSet<String>> {
    let horizon = now + within.duration();
    Ok(starts_until(conn, sellers, now, horizon)
        .await?
        .into_iter()
        .filter(|(_, next)| !next.paused && next.start.is_some_and(|start| start <= horizon))
        .map(|(seller, _)| seller)
        .collect())
}

/// [`next_starts`], reading no free window that starts after `until`: a start from such a window
/// would be after `until` too, so a caller asking "within `until`?" gets the same answer, and the
/// read is bounded by the question rather than by the 14-day horizon. A round's
/// held window is read whatever its start, because the round prefers it to any other.
async fn starts_until(
    conn: &mut PgConnection,
    sellers: &[String],
    now: OffsetDateTime,
    until: OffsetDateTime,
) -> Result<HashMap<String, NextStart>> {
    let terms = read_terms(conn, sellers).await?;
    let holds = round_holds(conn, &terms).await?;
    let earliest: Vec<(String, OffsetDateTime)> = terms
        .iter()
        .filter_map(|(seller, terms)| {
            window_earliest(terms, holds.get(seller).copied(), now)
                .map(|earliest| (seller.clone(), earliest))
        })
        .collect();
    let windows = deciding_windows(conn, &earliest, &holds, now, until).await?;
    Ok(terms
        .iter()
        .map(|(seller, terms)| {
            let own = windows.get(seller).map(Vec::as_slice).unwrap_or_default();
            let start = committed_start(terms, own, holds.get(seller).copied(), now);
            (
                seller.clone(),
                NextStart {
                    start,
                    paused: terms.listing.paused,
                },
            )
        })
        .collect())
}

/// The window each open round holds, keyed by seller — `operator::live_hold` for every round at
/// once.
async fn round_holds(
    conn: &mut PgConnection,
    terms: &HashMap<String, Terms>,
) -> Result<HashMap<String, OffsetDateTime>> {
    let rounds: Vec<String> = terms
        .values()
        .filter_map(|terms| terms.round.as_ref().map(|round| round.id.clone()))
        .collect();
    if rounds.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = sqlx::query(
        "SELECT seller, holder_id, start_at FROM p_auction.operator_hold
          WHERE holder_kind = 'round' AND holder_id = ANY($1) AND state = 'held'",
    )
    .bind(&rounds)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    let mut out = HashMap::new();
    for row in &rows {
        let seller: String = row.try_get("seller").map_err(upstream)?;
        let holder: String = row.try_get("holder_id").map_err(upstream)?;
        // The hold must be THIS seller's open round's, as `live_hold` asks it by seller and holder.
        let ours = terms
            .get(&seller)
            .and_then(|terms| terms.round.as_ref())
            .is_some_and(|round| round.id == holder);
        if ours {
            out.insert(seller, row.try_get("start_at").map_err(upstream)?);
        }
    }
    Ok(out)
}

/// The instant a window start is sought from, for a seller whose start comes from windows — an idle
/// operator-slot listing (`idle_terms`: `max(now + lead, queue tail)`) or a round holding a window
/// (`round_terms`: `max(close + lead, queue tail)`) — and `None` when the queue decides the start.
fn window_earliest(
    terms: &Terms,
    round_hold: Option<OffsetDateTime>,
    now: OffsetDateTime,
) -> Option<OffsetDateTime> {
    let listing = &terms.listing;
    match &terms.round {
        None => (listing.start_rule == StartRule::OperatorSlots).then(|| {
            let idle = listing.as_idle(now);
            core::cmp::max(now + idle.lead_offset, idle.queue_until)
        }),
        Some(round) => round_hold.map(|_| {
            core::cmp::max(
                round.scheduled_close + round.lead_offset,
                listing.queue_until,
            )
        }),
    }
}

/// The windows that can decide each seller's start, at most two per seller:
///
/// - the FIRST window by start that `operator::first_start` could pick from `earliest` — free
///   (`booked + held < capacity`), ending after `earliest`, inside the horizon and starting no later
///   than `until`. `first_start`'s start is `max(earliest, window start)`, which never decreases as
///   the window start grows, so among the windows it could pick the first by start is the one it
///   does pick, and no window after it can change the answer;
/// - the window the seller's open round holds, whatever its start or stored capacity: `round_terms`
///   prefers it, and sets the round's own unit aside before judging it free ([`committed_start`]).
///
/// One query with a `LATERAL … LIMIT 1` per seller, so a seller with hundreds of windows costs one
/// row, not hundreds.
async fn deciding_windows(
    conn: &mut PgConnection,
    earliest: &[(String, OffsetDateTime)],
    holds: &HashMap<String, OffsetDateTime>,
    now: OffsetDateTime,
    until: OffsetDateTime,
) -> Result<HashMap<String, Vec<Window>>> {
    if earliest.is_empty() {
        return Ok(HashMap::new());
    }
    let (sellers, from): (Vec<String>, Vec<OffsetDateTime>) = earliest.iter().cloned().unzip();
    let (held_sellers, held_starts): (Vec<String>, Vec<OffsetDateTime>) = holds
        .iter()
        .map(|(seller, start)| (seller.clone(), *start))
        .unzip();
    let rows = sqlx::query(
        "SELECT e.seller, w.start_at, w.end_at, w.capacity, w.booked, w.held
           FROM UNNEST($1::text[], $2::timestamptz[]) AS e(seller, earliest)
           CROSS JOIN LATERAL (
                SELECT s.start_at, s.end_at, s.capacity, s.booked, s.held
                  FROM p_auction.operator_slot s
                 WHERE s.seller = e.seller AND s.end_at > $3 AND s.start_at < $4
                   AND s.start_at <= $5 AND s.end_at > e.earliest
                   AND s.booked + s.held < s.capacity
                 ORDER BY s.start_at
                 LIMIT 1) w
         UNION
         SELECT s.seller, s.start_at, s.end_at, s.capacity, s.booked, s.held
           FROM UNNEST($6::text[], $7::timestamptz[]) AS h(seller, start_at)
           JOIN p_auction.operator_slot s ON s.seller = h.seller AND s.start_at = h.start_at
          WHERE s.end_at > $3 AND s.start_at < $4",
    )
    .bind(&sellers)
    .bind(&from)
    .bind(now)
    .bind(now + operator::HORIZON)
    .bind(until)
    .bind(&held_sellers)
    .bind(&held_starts)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    let mut out: HashMap<String, Vec<Window>> = HashMap::new();
    for row in &rows {
        let seller: String = row.try_get("seller").map_err(upstream)?;
        out.entry(seller).or_default().push(Window {
            start_at: row.try_get("start_at").map_err(upstream)?,
            end_at: row.try_get("end_at").map_err(upstream)?,
            capacity: row.try_get("capacity").map_err(upstream)?,
            booked: row.try_get("booked").map_err(upstream)?,
            held: row.try_get("held").map_err(upstream)?,
        });
    }
    Ok(out)
}

/// The concrete start the market read states, from what [`next_starts`] read: `market_state`'s two
/// branches, `idle_terms` and `round_terms` with `lock = false`, step for step.
fn committed_start(
    terms: &Terms,
    windows: &[Window],
    round_hold: Option<OffsetDateTime>,
    now: OffsetDateTime,
) -> Option<OffsetDateTime> {
    let listing = &terms.listing;
    let earliest = window_earliest(terms, round_hold, now);
    let Some(round) = &terms.round else {
        // No round open: `idle_terms(now, own = None)`.
        let idle = listing.as_idle(now);
        let Some(earliest) = earliest else {
            return Some(
                engine::slot_commitment(now, idle.queue_until, idle.lead_offset, idle.block).start,
            );
        };
        return operator::first_start(windows, earliest).map(|(_, start)| {
            engine::slot_commitment(now, start - idle.lead_offset, idle.lead_offset, idle.block)
                .start
        });
    };
    // A round open: `round_terms` — the queue's start unless the round holds a window.
    let queue = engine::slot_commitment(
        round.scheduled_close,
        listing.queue_until,
        round.lead_offset,
        round.block,
    )
    .start;
    let (Some(held), Some(earliest)) = (round_hold, earliest) else {
        return Some(queue);
    };
    // `operator::windows(except = the round)`: the round's own unit is capacity it already has.
    let windows: Vec<Window> = windows
        .iter()
        .map(|window| Window {
            held: window.held - i32::from(window.start_at == held),
            ..*window
        })
        .collect();
    // `preferred_start`: the window the round holds first, then any.
    let mine: Vec<Window> = windows
        .iter()
        .filter(|window| window.start_at == held)
        .copied()
        .collect();
    let found = operator::first_start(&mine, earliest)
        .or_else(|| operator::first_start(&windows, earliest));
    Some(found.map_or(queue, |(_, start)| {
        engine::slot_commitment(
            round.scheduled_close,
            start - round.lead_offset,
            round.lead_offset,
            round.block,
        )
        .start
    }))
}

#[cfg(test)]
mod tests {
    use super::{RateBand, StartsWithin};

    const HOUR: i64 = 3_600_000_000_000;

    /// Spec 036 A4's arithmetic, and OP-036-2's half-open bands: the bound itself belongs to the
    /// band above it. The control is the cent either side of each bound.
    #[test]
    fn the_bands_are_half_open_and_exact() {
        let band_of = |floor_minor: i64, block: i64| -> Vec<RateBand> {
            RateBand::ALL
                .into_iter()
                .filter(|band| band.holds(floor_minor, block))
                .collect()
        };
        // A $40 hour, and a $29 hour.
        assert_eq!(band_of(4_000, HOUR), [RateBand::From25To50]);
        assert_eq!(band_of(2_900, HOUR), [RateBand::From25To50]);
        // $50.00 is in 50-100, not 25-50; a cent under is in 25-50.
        assert_eq!(band_of(5_000, HOUR), [RateBand::From50To100]);
        assert_eq!(band_of(4_999, HOUR), [RateBand::From25To50]);
        assert_eq!(band_of(2_500, HOUR), [RateBand::From25To50]);
        assert_eq!(band_of(2_499, HOUR), [RateBand::Under25]);
        assert_eq!(band_of(10_000, HOUR), [RateBand::From100]);
        assert_eq!(band_of(9_999, HOUR), [RateBand::From50To100]);
        // Per hour whatever the block: $10 for six minutes is $100 an hour; $4.99 for a quarter
        // hour is $19.96. A day block (8 working hours) at $400 is $50 an hour exactly.
        assert_eq!(band_of(1_000, HOUR / 10), [RateBand::From100]);
        assert_eq!(band_of(499, HOUR / 4), [RateBand::Under25]);
        assert_eq!(band_of(40_000, 8 * HOUR), [RateBand::From50To100]);
        // An hour and a half at $75 is exactly $50 an hour — a division would have to round to
        // get this right, and the cross-multiplication does not divide.
        assert_eq!(band_of(7_500, 3 * HOUR / 2), [RateBand::From50To100]);
        assert_eq!(band_of(7_499, 3 * HOUR / 2), [RateBand::From25To50]);
        // No block, no rate.
        assert!(band_of(4_000, 0).is_empty());
        // Every rate is in exactly one band.
        for floor in [0, 1, 2_499, 2_500, 4_999, 5_000, 9_999, 10_000, i64::MAX] {
            assert_eq!(band_of(floor, HOUR).len(), 1, "{floor}");
        }
    }

    /// The vocabularies are closed and exact.
    #[test]
    fn the_vocabularies_are_closed() {
        for band in RateBand::ALL {
            assert_eq!(RateBand::parse(band.token()), Some(band));
        }
        for within in StartsWithin::ALL {
            assert_eq!(StartsWithin::parse(within.token()), Some(within));
        }
        for near in ["25-49", "lt-25", "100+", "100plus", " 25-50", ""] {
            assert_eq!(RateBand::parse(near), None, "{near:?}");
        }
        for near in ["1d", "24H", "7days", "week", ""] {
            assert_eq!(StartsWithin::parse(near), None, "{near:?}");
        }
    }
}

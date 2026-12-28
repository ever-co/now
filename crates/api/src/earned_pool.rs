// SPDX-License-Identifier: Apache-2.0
//! D114's earned sections, computed once and kept until earnings move.
//!
//! A global board's earned section is every seller of the market with counted earnings settled in
//! the span. Finding them means aggregating the span's settle credits across the whole ledger, and
//! on a large ledger that is the most expensive read on the busiest page in the product: run per
//! request, two boards at a time, it took seconds and exhausted Postgres's shared memory for
//! parallel workers (the 64 MB `/dev/shm` a container gets), which answered 503 and blanked `/`.
//!
//! So it is computed once per span — today, all time, or one closed UTC day — for every market
//! together, one computation at a time, and served from memory until it can have changed. An open
//! span can only change when earnings move, and every such move publishes `earnings.settled`
//! through this process's own hub (`ever_now_plugin_host::EARNINGS_SETTLED`, dispatched from the
//! outbox); the API's boot subscribes to it and calls [`EarnedPools::invalidate`]. The cache is
//! exact, not merely fresh: nothing it holds outlives the event that would contradict it.
//!
//! The same pass computes the span's TIME SOLD (the "Time sold" tile beside
//! "earned"), because the same event moves it: a slot's `settled_at` is stamped in the transaction
//! that credits the seller, so a slot settling and `earnings.settled` are one moment, and a time
//! figure cached beside the earnings goes stale exactly when they do. See [`Pool::seconds_sold`]
//! for what it counts.
//!
//! The tag index's per-seller lifetime figures are kept here too ([`EarnedPools::lifetimes`]),
//! under the same generation: a seller's lifetime time sold and earnings move exactly when their
//! earnings do, and `/tags` sums them over thousands of rank holders per page.
//!
//! A closed day cannot change at all — its span is bounded above, and a credit is dated by the
//! moment it was posted — so its pool is kept without a generation and outlives every
//! invalidation (FR-040: a closed day's board is frozen). Closed days live in their own map, under
//! their own lock: one archive day computes at a time beside at most one open span, an archive
//! page computing an old day never holds the front page's board waiting, and today's retention
//! never evicts an archive day it has nothing to do with.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use time::{Date, Duration, OffsetDateTime};

/// How many earners a span's pool is drawn from, across every market — the earned counterpart of
/// the boards' re-sort pool, and the same bound for the same reason: the partition runs over the
/// pool, not over the page.
pub(crate) const EARNED_POOL: i64 = crate::board::RESORT_POOL;

/// How many closed days are kept — the `/v1/days` archive's own window, so a crawl of the archive
/// spine computes each day once. Past it the OLDEST day goes first: recent days are the ones read.
const CLOSED_DAYS: usize = 90;

/// How long after a span's end it is still treated as open.
///
/// A ledger entry is dated by its transaction's START (`occurred_at DEFAULT now()`), so a posting
/// that began at 23:59:59 and committed a moment after midnight belongs to the closed day yet was
/// invisible to a read at 00:00:00. Inside this window the span is served like today's — cached,
/// and invalidated when earnings move — so such a straggler still lands before the day freezes.
const SETTLE_GRACE: Duration = Duration::minutes(5);

/// The markets a pool is split into (D54, amended by D118 to three): the ranks plugin's own
/// vocabulary, so a board the claim lane takes is a board with an earned section.
///
/// A seller lands in the pool of their effective kind (`seller_kind::markets_of`) and in no
/// other, which is what keeps a team's counted earnings in the Teams pool only (spec 032 FR-007):
/// the credits are read by the SELLING handle (`seller:{handle}`), so nothing a team earned is
/// ever on a member's row (FR-012).
const MARKETS: [&str; 3] = ever_now_plugin_ranks::MARKETS;

/// One market's earned section for one span.
#[derive(Debug, Default)]
pub(crate) struct Pool {
    /// Sellers with counted earnings in the span, highest first, ties by handle.
    pub(crate) earners: Vec<(String, i64)>,
    /// Every pooled seller's counted earnings in the span, zero included.
    pub(crate) span: HashMap<String, i64>,
    /// The market's counted earnings in the span — the board's "earned" counter.
    pub(crate) total_minor: i64,
    /// **The market's time sold in the span**, in seconds — the board's "time sold" counter.
    ///
    /// Every slot of the market's sellers SETTLED in the span (`settled_at`, the moment the money
    /// reached the seller) and not refunded, which is the population the rows' Time sold column
    /// reads, over the span instead of a lifetime. FR-041 applies: a sale between the seller and an
    /// account the rail records as their own is not time sold to the market, exactly as the
    /// earned counter beside it withholds that sale's money, so the two tiles describe one set of
    /// sales. Where the rail records no card identity nothing can be excluded, and every second
    /// counts, as it does on the rows.
    ///
    /// D10's cap is NOT applied here; it is [`Pool::seconds_counted`]. The cap allocates one
    /// seller's board STANDING (one buyer may be at most half of it), and applied to a single
    /// day's sales it would count nothing for every seller whose day was one client, which is
    /// most of them: a market total that reads zero while the money beside it moved.
    pub(crate) seconds_sold: i64,
    /// [`Pool::seconds_sold`] under D10's cap as well, applied per seller to that seller's sales
    /// in the span: the sum of what the rows' counted-hours figure would be over that span. On the
    /// all-time board it is exactly the sum of every seller's `seconds_counted`.
    pub(crate) seconds_counted: i64,
}

/// One seller's lifetime track record, counted as their tag board row counts it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Lifetime {
    /// Delivered seconds (settled, not refunded) after FR-041's exclusion and before D10's cap:
    /// the row's `seconds_sold - seconds_excluded`. Time sold to the market, as the boards'
    /// `totals.seconds_sold` counts it.
    pub(crate) seconds_sold: i64,
    /// The same under D10's cap: the row's `seconds_counted`.
    pub(crate) seconds_counted: i64,
    /// Lifetime earnings under FR-041's partition: the row's `earned_counted_minor`.
    pub(crate) earned_minor: i64,
}

/// How many sellers' lifetimes are kept between settlements. Past it the map starts again: an A–Z
/// crawl reads every tag's holders, and a cache that held all of them would hold the market.
const LIFETIMES: usize = 50_000;

#[derive(Debug, Default)]
struct Lifetimes {
    generation: u64,
    by_seller: HashMap<String, Lifetime>,
}

/// A span as the cache keys it: its first and its end day, either `None` when open on that side.
/// Spans are whole UTC days — every board's span starts and ends at a midnight.
type SpanKey = (Option<Date>, Option<Date>);

#[derive(Debug)]
struct SpanPools {
    generation: u64,
    by_market: HashMap<&'static str, Arc<Pool>>,
}

/// The cache, one per API process.
#[derive(Debug, Default)]
pub struct EarnedPools {
    generation: AtomicU64,
    /// Spans that can still move: today, all time, and a day inside [`SETTLE_GRACE`]. Behind an
    /// async lock that is held while a span computes, so concurrent requests wait for one
    /// computation instead of running the same aggregation side by side.
    spans: tokio::sync::Mutex<HashMap<SpanKey, SpanPools>>,
    /// Closed days, which no settlement can change: no generation, and their own lock and bound.
    closed: tokio::sync::Mutex<BTreeMap<SpanKey, HashMap<&'static str, Arc<Pool>>>>,
    /// Sellers' lifetime figures for the tag index, valid for one generation.
    lifetimes: tokio::sync::Mutex<Lifetimes>,
}

impl EarnedPools {
    /// Earnings moved somewhere: nothing cached for an open span may be served again.
    pub fn invalidate(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    /// Each of `sellers`' lifetime figures, as their tag board rows count them.
    ///
    /// Served from memory for sellers already read since earnings last moved; the rest are read in
    /// one batch (the tag board's own composition: `seller_hours_by_buyer`, `credited_totals` and
    /// FR-041's partition through [`crate::board::counted_page`]). A seller with no record reads as
    /// zeros.
    ///
    /// # Errors
    /// [`ever_now_core::EverNowError`] on storage failure; nothing is cached then.
    pub(crate) async fn lifetimes(
        &self,
        conn: &mut sqlx::PgConnection,
        checkout: Option<&ever_now_checkout::CheckoutDeps>,
        sellers: &[String],
    ) -> Result<HashMap<String, Lifetime>, ever_now_core::EverNowError> {
        // Read before computing, as `get` does: an invalidation that lands mid-batch leaves the
        // batch under the older generation, and the next request starts again.
        let generation = self.generation.load(Ordering::Acquire);
        let mut cache = self.lifetimes.lock().await;
        if cache.generation != generation {
            cache.by_seller.clear();
            cache.generation = generation;
        }
        let mut missing: Vec<String> = sellers
            .iter()
            .filter(|seller| !cache.by_seller.contains_key(*seller))
            .cloned()
            .collect();
        missing.sort_unstable();
        missing.dedup();
        if !missing.is_empty() {
            let read = read_lifetimes(conn, checkout, &missing).await?;
            if cache.by_seller.len().saturating_add(read.len()) > LIFETIMES {
                cache.by_seller.clear();
            }
            cache.by_seller.extend(read);
        }
        Ok(sellers
            .iter()
            .map(|seller| {
                (
                    seller.clone(),
                    cache.by_seller.get(seller).copied().unwrap_or_default(),
                )
            })
            .collect())
    }

    /// One market's pool for the span `[since, until)` (`None` leaves that side open).
    ///
    /// # Errors
    /// [`ever_now_core::EverNowError`] on storage failure; nothing is cached then.
    pub(crate) async fn get(
        &self,
        conn: &mut sqlx::PgConnection,
        checkout: Option<&ever_now_checkout::CheckoutDeps>,
        market: &str,
        since: Option<OffsetDateTime>,
        until: Option<OffsetDateTime>,
    ) -> Result<Arc<Pool>, ever_now_core::EverNowError> {
        let key = (
            since.map(OffsetDateTime::date),
            until.map(OffsetDateTime::date),
        );
        let closed = until.is_some_and(|end| end + SETTLE_GRACE <= OffsetDateTime::now_utc());
        if closed {
            let mut days = self.closed.lock().await;
            if !days.contains_key(&key) {
                let by_market = compute(conn, checkout, since, until).await?;
                if days.len() >= CLOSED_DAYS {
                    days.pop_first();
                }
                days.insert(key, by_market);
            }
            return Ok(days
                .get(&key)
                .and_then(|by_market| by_market.get(market).cloned())
                .unwrap_or_default());
        }

        // Read before computing: an invalidation that lands mid-computation leaves the result
        // stored under the older generation, so the next request computes again.
        let generation = self.generation.load(Ordering::Acquire);
        let mut spans = self.spans.lock().await;
        let fresh = spans
            .get(&key)
            .is_some_and(|cached| cached.generation == generation);
        if !fresh {
            let by_market = compute(conn, checkout, since, until).await?;
            // A span that ended before this one began is a day past its grace: it is read from the
            // closed map now, so it is never asked for here again. The day that ends where this
            // one begins may still be inside its grace, and stays — evicting it would make the
            // front page and yesterday's archive recompute each other in turn until it closes.
            if let (Some(day), _) = key {
                spans.retain(|(start, end), _| {
                    start.is_none_or(|kept| kept >= day) || end.is_some_and(|end| end >= day)
                });
            }
            spans.insert(
                key,
                SpanPools {
                    generation,
                    by_market,
                },
            );
        }
        Ok(spans
            .get(&key)
            .and_then(|cached| cached.by_market.get(market).cloned())
            .unwrap_or_default())
    }
}

/// `sellers`' lifetime figures, read in one batch per owner: the tag board's own composition.
async fn read_lifetimes(
    conn: &mut sqlx::PgConnection,
    checkout: Option<&ever_now_checkout::CheckoutDeps>,
    sellers: &[String],
) -> Result<HashMap<String, Lifetime>, ever_now_core::EverNowError> {
    let by_buyer = ever_now_plugin_auction::store::seller_hours_by_buyer(conn, sellers).await?;
    let keys: Vec<String> = sellers.iter().map(|s| format!("seller:{s}")).collect();
    let gross: HashMap<String, i64> = ever_now_ledger::credited_totals(conn, &keys)
        .await?
        .into_iter()
        .collect();
    let counted = crate::board::counted_page(conn, checkout, sellers, &by_buyer).await?;
    Ok(sellers
        .iter()
        .map(|seller| {
            let figures = counted.get(seller);
            let earned = gross.get(&format!("seller:{seller}")).copied().unwrap_or(0);
            (
                seller.clone(),
                Lifetime {
                    seconds_sold: figures.map_or(0, |c| c.hours.delivered_seconds),
                    seconds_counted: figures.map_or(0, |c| c.hours.counted_seconds),
                    earned_minor: crate::board::earned_counted_or_full(figures, earned),
                },
            )
        })
        .collect())
}

/// Every market's pool for a span: the candidates once, their markets once, then each market's
/// counted partition — and the span's time sold, from the same pass.
async fn compute(
    conn: &mut sqlx::PgConnection,
    checkout: Option<&ever_now_checkout::CheckoutDeps>,
    since: Option<OffsetDateTime>,
    until: Option<OffsetDateTime>,
) -> Result<HashMap<&'static str, Arc<Pool>>, ever_now_core::EverNowError> {
    let candidates: Vec<String> =
        ever_now_ledger::credited_sellers_since(conn, since, until, EARNED_POOL)
            .await?
            .into_iter()
            .filter_map(|(key, _)| key.strip_prefix("seller:").map(str::to_owned))
            .collect();
    let sold =
        ever_now_plugin_auction::store::hours_by_buyer_settled_in(conn, since, until).await?;
    let mut sellers: Vec<String> = sold.keys().cloned().collect();
    sellers.sort_unstable();
    // One market read for both populations: every seller who sold in the span, and every earner.
    let mut handles = sellers.clone();
    handles.extend(
        candidates
            .iter()
            .filter(|handle| !sold.contains_key(*handle))
            .cloned(),
    );
    let markets = crate::seller_kind::markets_of(conn, &handles).await?;
    // FR-041 and D10 through the rows' own helper, so the counter cannot count a sale the rows
    // would not. No earned split is passed: this pass is about time, and the earned partition
    // below runs over the span's credits on its own.
    let counted =
        crate::board::counted_for(conn, checkout, &sellers, &sold, &HashMap::new()).await?;
    let mut seconds: HashMap<&str, (i64, i64)> = HashMap::new();
    for (seller, figures) in &counted {
        let Some(market) = markets.get(seller) else {
            continue;
        };
        let entry = seconds.entry(market.as_str()).or_default();
        entry.0 = entry.0.saturating_add(figures.hours.delivered_seconds);
        entry.1 = entry.1.saturating_add(figures.hours.counted_seconds);
    }
    let mut out = HashMap::new();
    for market in MARKETS {
        let mine: Vec<String> = candidates
            .iter()
            .filter(|handle| markets.get(*handle).is_some_and(|m| m == market))
            .cloned()
            .collect();
        let span = crate::board::counted_earned_since(conn, checkout, &mine, since, until).await?;
        let total_minor = span.values().copied().sum();
        let mut earners: Vec<(String, i64)> = span
            .iter()
            .filter(|(_, minor)| **minor > 0)
            .map(|(handle, minor)| (handle.clone(), *minor))
            .collect();
        earners.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let (seconds_sold, seconds_counted) = seconds.get(market).copied().unwrap_or_default();
        out.insert(
            market,
            Arc::new(Pool {
                earners,
                span,
                total_minor,
                seconds_sold,
                seconds_counted,
            }),
        );
    }
    Ok(out)
}

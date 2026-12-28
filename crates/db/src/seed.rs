// SPDX-License-Identifier: Apache-2.0
//! The scale corpus.
//!
//! Every performance and E2E measurement runs against this, never against an empty database.
//! A board is fast with twenty rows and slow with a hundred thousand: the planner switches
//! strategy, an unindexed sort appears, and a page that concatenated its rows becomes a megabyte
//! of HTML. Green numbers from an empty database survive right up to launch day, which is what
//! makes them dangerous rather than merely useless.
//!
//! # Two properties this generator insists on
//!
//! **Power-law distribution, not uniform noise.** Real marketplaces are lopsided: a handful of
//! tags carry most of the claims, a handful of profiles carry most of the bids, and the long tail
//! is nearly empty. Uniform data hides exactly the problems that shape matters for — hot
//! partitions, skewed indexes, a top-N query that is cheap on average and pathological on the one
//! tag anybody actually visits. Seeding uniformly would produce a corpus that is large *and*
//! misleading.
//!
//! **Deterministic.** The generator takes an explicit seed and uses its own PRNG, so a
//! measurement is reproducible and a regression is attributable to a change rather than to the
//! dice. Two runs with the same seed produce byte-identical corpora.

use ever_now_core::{Currency, MinimumSale, Money, Rate, SellerKind, SlotDuration, SlotPreset};
use sqlx::{PgPool, Row as _};

use crate::error::{DbError, DbResult};

/// Mixes an index into a well-distributed value (the `splitmix64` finalizer).
///
/// Used wherever a per-profile decision is derived from its index. A single multiply is not enough:
/// low bits stay correlated with the input, so two decisions taken from the same index — "is this
/// an agent?" (`i % 8`) and "has it sold anything?" (`% 100`) — line up whenever their periods
/// share a factor, and one subgroup silently gets the same answer every time.
///
/// Deterministic, so the corpus stays reproducible.
const fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// One hour, as the denominator every seeded rate is quoted against.
///
/// Taken from the preset rather than constructed, because `SlotDuration::from_hours` is fallible
/// and an infallible source avoids either an `unwrap` in a seeder or an error path that cannot
/// occur.
fn hour() -> SlotDuration {
    SlotPreset::Hour.duration()
}

/// The database spelling of a preset — the same string `serde` produces, so the column and the
/// Rust type cannot drift apart silently.
///
/// # The fallback is deliberately poisonous
///
/// `SlotPreset` is `#[non_exhaustive]`, so a preset added later lands in the catch-all. Mapping it
/// to `"hour"` would be the tidy-looking choice and the wrong one: the corpus would silently
/// contain none of the new preset while appearing complete, and a measurement would report on a
/// ladder that no longer exists.
///
/// Returning a value the column's `CHECK` constraint rejects makes the seed **fail at the insert**,
/// naming the unmapped variant, which is the cheapest possible moment to find out.
fn preset_key(preset: SlotPreset) -> String {
    match preset {
        SlotPreset::SixMinutes => "six_minutes".to_owned(),
        SlotPreset::QuarterHour => "quarter_hour".to_owned(),
        SlotPreset::HalfHour => "half_hour".to_owned(),
        SlotPreset::Hour => "hour".to_owned(),
        SlotPreset::Day => "day".to_owned(),
        SlotPreset::Week => "week".to_owned(),
        SlotPreset::Month => "month".to_owned(),
        other => format!("UNMAPPED:{other:?}"),
    }
}

/// How big a corpus to build.
#[derive(Debug, Clone, Copy)]
pub struct SeedPlan {
    /// Distinct profiles (human, agent and team).
    pub profiles: usize,
    /// Distinct tags.
    pub tags: usize,
    /// Rank claims spread across tags.
    pub claims: usize,
    /// Auction bids spread across profiles.
    pub bids: usize,
    /// The PRNG seed. Same seed, same corpus.
    pub rng_seed: u64,
    /// Empty the corpus tables first.
    ///
    /// Claims and bids have no natural key, so seeding APPENDS unless this is set — and a corpus
    /// that grows every time the suite runs has an unknowable size, which makes every measurement
    /// taken against it meaningless. Default is to reset.
    pub reset: bool,
}

impl Default for SeedPlan {
    /// The corpus the performance gates require: 100 000+ of each principal kind.
    fn default() -> Self {
        Self {
            profiles: 100_000,
            tags: 5_000,
            claims: 250_000,
            bids: 500_000,
            rng_seed: 42,
            reset: true,
        }
    }
}

impl SeedPlan {
    /// A small corpus for fast unit tests. **Never** for a performance measurement.
    #[must_use]
    pub const fn tiny() -> Self {
        Self {
            profiles: 500,
            tags: 50,
            claims: 1_000,
            bids: 2_000,
            rng_seed: 42,
            reset: true,
        }
    }
}

/// A tiny deterministic PRNG (`xorshift64*`).
///
/// Hand-rolled rather than pulled in as a dependency: the requirement is reproducibility, not
/// statistical quality, and a seeded generator with no external crate keeps the corpus identical
/// across machines and across dependency updates.
pub struct Rng(u64);

impl Rng {
    /// Starts from a seed. Zero is remapped, since xorshift is absorbed by it.
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self(if seed == 0 {
            0x9E37_79B9_7F4A_7C15
        } else {
            seed
        })
    }

    /// The next raw value.
    pub const fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A value in `0..n`.
    pub const fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next_u64() % n }
    }

    /// A power-law-ish index into `0..n`: small indices are far more likely.
    ///
    /// Squaring a uniform fraction gives a distribution where the first few percent of the range
    /// absorbs most of the draws — the shape real attention markets have, and the one that makes
    /// "the busiest tag page" a meaningfully different test case from "an average tag page".
    pub const fn skewed_below(&mut self, n: u64) -> u64 {
        /// Fixed-point denominator for the squared draw.
        const PRECISION: u64 = 1_000_000;

        if n == 0 {
            return 0;
        }
        // Scale, never modulo. Taking `% n` of a wide skewed value wraps it around the range
        // many times and hands back something very close to uniform — which would have produced a
        // corpus that was large, plausible, and quietly useless for the hot-page measurements it
        // exists to support. The unit test below is what caught exactly that.
        let r = self.next_u64() % PRECISION;
        let skewed = r * r / PRECISION; // still 0..PRECISION, now weighted toward zero
        skewed.saturating_mul(n) / PRECISION
    }
}

/// What was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SeedReport {
    /// Profiles now present.
    pub profiles: i64,
    /// Tags now present.
    pub tags: i64,
    /// Claims now present.
    pub claims: i64,
    /// Bids now present.
    pub bids: i64,
}

/// Builds the corpus.
///
/// Inserts in batches with `UNNEST`, which is an order of magnitude faster than row-at-a-time and
/// is the difference between a corpus that can be rebuilt in CI and one that can only be restored
/// from a dump.
///
/// # Errors
/// [`DbError::Sql`] if any batch fails.
pub async fn seed(pool: &PgPool, plan: SeedPlan) -> DbResult<SeedReport> {
    let mut rng = Rng::new(plan.rng_seed);

    if plan.reset {
        // TRUNCATE rather than DELETE: it also resets the identity sequences, so profile id 1 is
        // profile 1 in every run and the corpus really is reproducible.
        sqlx::query(
            "TRUNCATE seed_claim, seed_bid, seed_profile, seed_tag RESTART IDENTITY CASCADE",
        )
        .execute(pool)
        .await
        .map_err(DbError::sql)?;
    }

    // Order matters: claims and bids reference tags and profiles.
    insert_tags(pool, plan.tags).await?;
    insert_profiles(pool, plan.profiles).await?;
    insert_claims(pool, plan, &mut rng).await?;
    insert_bids(pool, plan, &mut rng).await?;

    // Statistics matter as much as rows: a freshly bulk-loaded table has no accurate histogram, so
    // the planner picks strategies that a production database never would — and every number
    // measured before this runs describes a database that does not exist.
    sqlx::query("ANALYZE seed_tag, seed_profile, seed_claim, seed_bid")
        .execute(pool)
        .await
        .map_err(DbError::sql)?;

    // Report what the corpus CONTAINS, not what this call inserted. A measurement has to name the
    // corpus it ran against, and "inserted 250k" says nothing about a table that already held a
    // million rows.
    count_corpus(pool).await
}

/// Counts what is actually in the corpus.
async fn count_corpus(pool: &PgPool) -> DbResult<SeedReport> {
    let row = sqlx::query(
        "SELECT (SELECT COUNT(*) FROM seed_tag)::bigint     AS tags,
                (SELECT COUNT(*) FROM seed_profile)::bigint AS profiles,
                (SELECT COUNT(*) FROM seed_claim)::bigint   AS claims,
                (SELECT COUNT(*) FROM seed_bid)::bigint     AS bids",
    )
    .fetch_one(pool)
    .await
    .map_err(DbError::sql)?;

    Ok(SeedReport {
        tags: row.try_get("tags").map_err(DbError::sql)?,
        profiles: row.try_get("profiles").map_err(DbError::sql)?,
        claims: row.try_get("claims").map_err(DbError::sql)?,
        bids: row.try_get("bids").map_err(DbError::sql)?,
    })
}

const BATCH: usize = 5_000;

/// Row ids are 1-based; the generator counts from zero.
fn as_id(index: u64) -> i64 {
    i64::try_from(index).unwrap_or(i64::MAX).saturating_add(1)
}

fn as_u64(count: usize) -> u64 {
    u64::try_from(count).unwrap_or(u64::MAX)
}

async fn insert_tags(pool: &PgPool, count: usize) -> DbResult<()> {
    for chunk_start in (0..count).step_by(BATCH) {
        let slugs: Vec<String> = (chunk_start..(chunk_start + BATCH).min(count))
            .map(|i| format!("tag-{i:06}"))
            .collect();
        sqlx::query(
            "INSERT INTO seed_tag (slug) SELECT * FROM UNNEST($1::text[])
             ON CONFLICT (slug) DO NOTHING",
        )
        .bind(&slugs)
        .execute(pool)
        .await
        .map_err(DbError::sql)?;
    }
    Ok(())
}

/// Which kind profile `i` is: every eighth an agent, every eighth (offset by four) a team, the
/// rest people. One function, read by the kind and the concurrency columns alike, so the two can
/// never disagree about which profiles are which.
const fn kind_of(i: usize) -> &'static str {
    match i % 8 {
        0 => "agent",
        4 => "team",
        _ => "human",
    }
}

async fn insert_profiles(pool: &PgPool, count: usize) -> DbResult<()> {
    for chunk_start in (0..count).step_by(BATCH) {
        let end = (chunk_start + BATCH).min(count);
        let handles: Vec<String> = (chunk_start..end)
            .map(|i| format!("seller-{i:06}"))
            .collect();
        // Roughly one in eight is an agent, so agent-filtered boards are exercised too, and one in
        // eight a team (spec 032 FR-013), so the Teams board is measured at the same scale.
        let kinds: Vec<String> = (chunk_start..end).map(|i| kind_of(i).to_owned()).collect();
        // Rates from $20 to $520 an hour, in minor units.
        let rates: Vec<i64> = (chunk_start..end)
            .map(|i| 2_000 + (as_id(as_u64(i)).saturating_mul(37) % 50_000))
            .collect();

        // Each profile gets a slot preset it can **actually be paid for** at its rate.
        //
        // Ruling D44 makes slot size the seller's most consequential setting, and D50 makes the
        // pair (rate, preset) decide whether a listing is sellable at all — the sale must clear the
        // $5 minimum (D55). Generating the preset independently of the rate would fill the corpus with
        // listings the product itself would refuse, and every measurement taken against it (D24)
        // would then describe a system that cannot exist.
        //
        // The choice is deterministic in `i` so a reseed is reproducible, and it spreads across the
        // offerable set rather than always taking the first, so boards see a realistic mix.
        //
        // The rung must ALSO be on the seller's own ladder (D89: `SixMinutes` is the
        // agent/hardware-only finest rung, humans still start at a quarter hour). Reading the rate
        // alone is how this corpus came to hold `kind = human, slot_preset = six_minutes` rows —
        // a state the settings page correctly refuses to offer a person, displayed on a board a
        // visitor browses. `kinds` above is computed from the same `i % 8`, so it is zipped in
        // rather than recomputed.
        let floor = MinimumSale::d55_usd();
        let presets: Vec<String> = (chunk_start..end)
            .zip(&rates)
            .zip(&kinds)
            .map(|((i, &rate_minor), kind)| {
                let ladder = SellerKind::from_profile_kind(kind).presets();
                let rate = Rate::new(Money::from_minor(rate_minor, Currency::Usd), hour())
                    .ok()
                    .and_then(|rate| floor.offerable(rate).ok())
                    .map(|options| {
                        options
                            .into_iter()
                            .filter(|preset| ladder.contains(preset))
                            .collect::<Vec<_>>()
                    });
                let options = rate.filter(|options| !options.is_empty());
                // Every seeded rate is $20/hour or more, so the intersection is never empty in
                // practice — a human at $20/h still clears exactly $5.00 on a quarter hour. The
                // fallback is an hour rather than an unwrap: a seeder that panics mid-corpus
                // leaves a half-populated database that later tests silently trust.
                options.map_or_else(
                    || "hour".to_owned(),
                    |options| preset_key(options[i % options.len()]),
                )
            })
            .collect();

        // D48's other two board signals: time sold and money earned.
        //
        // Power-law, not uniform — most sellers have sold nothing and a few have sold a great deal.
        // A uniform distribution would make every board row look alike and hide the case the board
        // exists to surface: the hot seller whose row a buyer actually reads. It would also make
        // the "top by hours" and "top by earnings" orderings meaningless as query plans, since any
        // row would do.
        //
        // The two are **derived from each other**, not drawn independently: earnings are seconds
        // sold at the seller's own rate, minus the 10% seller fee (D32). Independent draws would
        // put sellers on the board whose earnings contradict their rate, which a reader would
        // rightly notice — and the board shows all three numbers side by side precisely so they can
        // be compared.
        // Concurrency (D51): a human serves one buyer at a time; an agent is software and may serve
        // several, and so may a team (spec 030). Both are read off `kind_of`, the same function
        // that decided `kinds` above, rather than re-derived.
        let concurrency: Vec<i32> = (chunk_start..end)
            .map(|i| match kind_of(i) {
                // 2, 4, 8, 16, 32 — a spread, so the corpus contains agents that plainly exceed
                // any serial seller and agents that barely do. A single value would make the
                // boards' behaviour look like a property of one number.
                "agent" => [2, 4, 8, 16, 32][(i / 8) % 5],
                // 1, 2, 3: a team mostly serves one buyer or a few, and the ones at 1 are what
                // keeps "×N only above one" (spec 016 FR-034, extended to teams) measurable.
                "team" => [1, 2, 3][(i / 8) % 3],
                _ => 1,
            })
            .collect();

        let mut seconds_sold = Vec::with_capacity(handles.len());
        let mut earned = Vec::with_capacity(handles.len());
        for (offset, &rate_minor) in rates.iter().enumerate() {
            // A proper avalanche, not a single multiply.
            //
            // A single multiply such as `i * GOLDEN` produces a corpus in which **no concurrent
            // seller has ever sold anything**. Agents sit at `i % 8 == 0` and the zero-mass
            // decision is `draw % 100`; 8 and 100 share a factor, so the two decisions are
            // correlated and every agent lands in the same residue class. The distribution looks
            // fine in aggregate and is systematically wrong for exactly the subgroup the boards
            // most need to test.
            //
            // This is the same failure the `skewed_below` comment above describes — arithmetic that
            // looks random, is periodic, and silently removes a whole case. Mixing properly costs
            // two more operations and removes the class of bug.
            let draw = mix(as_u64(chunk_start + offset));

            // **Most sellers have sold nothing.** This is the single most important property of
            // the shape and the easiest to lose: squaring a uniform draw gives every profile a
            // non-zero figure and a mean a third of the maximum — a mild slope, not a
            // marketplace. Real marketplaces show a long, mostly-empty tail with a
            // short, dense head.
            let secs = if draw % 100 < 70 {
                0
            } else {
                // Cubed uniform: a steep head. Cubing rather than squaring because squaring is
                // barely a skew at all, and the boards exist to surface the few rows that differ.
                let u = (draw / 100) % 1_000;
                let cubed = u.saturating_mul(u).saturating_mul(u) / 1_000_000; // 0..1_000
                as_id(cubed).saturating_mul(1_800_000) / 1_000
            };
            // A concurrent seller sells more wall-clock hours than exist, because it sells several
            // at once (D51). This is the case the boards must handle honestly, and it cannot appear
            // in a measurement unless the corpus produces it.
            let parallel = i64::from(concurrency[offset]);
            let secs = secs.saturating_mul(parallel);
            seconds_sold.push(secs);

            // Earnings are DERIVED, never drawn independently: seconds sold at this seller's own
            // rate, less the 10% seller fee (D32). Independent draws would put rows on the board
            // whose three numbers contradict each other — and D48 shows all three side by side
            // precisely so a reader can compare them.
            //
            // Note what this does NOT do: inflate the rate to compensate. A parallel seller earns
            // more in total, and its price is free to fall as its supply rises — which is exactly
            // why D51 ranks on money rather than hours.
            let gross = secs.saturating_mul(rate_minor) / 3_600;
            earned.push(gross.saturating_mul(90) / 100);
        }

        sqlx::query(
            "INSERT INTO seed_profile
                 (handle, kind, rate_minor, slot_preset, seconds_sold, earned_minor, concurrency)
             SELECT * FROM UNNEST(
                 $1::text[], $2::text[], $3::bigint[], $4::text[], $5::bigint[], $6::bigint[],
                 $7::int[])
             ON CONFLICT (handle) DO NOTHING",
        )
        .bind(&handles)
        .bind(&kinds)
        .bind(&rates)
        .bind(&presets)
        .bind(&seconds_sold)
        .bind(&earned)
        .bind(&concurrency)
        .execute(pool)
        .await
        .map_err(DbError::sql)?;
    }
    Ok(())
}

async fn insert_claims(pool: &PgPool, plan: SeedPlan, rng: &mut Rng) -> DbResult<()> {
    for chunk_start in (0..plan.claims).step_by(BATCH) {
        let end = (chunk_start + BATCH).min(plan.claims);
        let size = end - chunk_start;
        let mut tag_ids = Vec::with_capacity(size);
        let mut profile_ids = Vec::with_capacity(size);
        let mut amounts = Vec::with_capacity(size);

        for _ in 0..size {
            // Skewed on BOTH sides: a few tags attract most claims, and a few profiles make most
            // of them. That is what produces the hot rows a board query has to survive.
            tag_ids.push(as_id(rng.skewed_below(as_u64(plan.tags))));
            profile_ids.push(as_id(rng.skewed_below(as_u64(plan.profiles))));
            amounts.push(300 + as_id(rng.below(1_700_000)) - 1);
        }

        sqlx::query(
            "INSERT INTO seed_claim (tag_id, profile_id, amount_minor)
             SELECT * FROM UNNEST($1::bigint[], $2::bigint[], $3::bigint[])",
        )
        .bind(&tag_ids)
        .bind(&profile_ids)
        .bind(&amounts)
        .execute(pool)
        .await
        .map_err(DbError::sql)?;
    }
    Ok(())
}

async fn insert_bids(pool: &PgPool, plan: SeedPlan, rng: &mut Rng) -> DbResult<()> {
    for chunk_start in (0..plan.bids).step_by(BATCH) {
        let end = (chunk_start + BATCH).min(plan.bids);
        let size = end - chunk_start;
        let mut profile_ids = Vec::with_capacity(size);
        let mut amounts = Vec::with_capacity(size);

        for _ in 0..size {
            profile_ids.push(as_id(rng.skewed_below(as_u64(plan.profiles))));
            amounts.push(2_000 + as_id(rng.below(200_000)) - 1);
        }

        sqlx::query(
            "INSERT INTO seed_bid (profile_id, amount_minor)
             SELECT * FROM UNNEST($1::bigint[], $2::bigint[])",
        )
        .bind(&profile_ids)
        .bind(&amounts)
        .execute(pool)
        .await
        .map_err(DbError::sql)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::Rng;

    #[test]
    fn the_same_seed_produces_the_same_corpus() {
        let mut a = Rng::new(42);
        let mut b = Rng::new(42);
        let draws_a: Vec<u64> = (0..64).map(|_| a.next_u64()).collect();
        let draws_b: Vec<u64> = (0..64).map(|_| b.next_u64()).collect();
        assert_eq!(draws_a, draws_b, "a measurement must be reproducible");

        let mut c = Rng::new(43);
        let draws_c: Vec<u64> = (0..64).map(|_| c.next_u64()).collect();
        assert_ne!(
            draws_a, draws_c,
            "a different seed must give a different corpus"
        );
    }

    /// The distribution is the point. If draws were uniform, the corpus would be large and
    /// misleading — every tag equally busy, no hot page to measure.
    #[test]
    fn the_distribution_is_actually_skewed() {
        let mut rng = Rng::new(7);
        let buckets = 1_000_u64;
        let draws = 100_000;
        let mut in_top_decile = 0;
        for _ in 0..draws {
            if rng.skewed_below(buckets) < buckets / 10 {
                in_top_decile += 1;
            }
        }
        let share = f64::from(in_top_decile) / f64::from(draws);
        // Uniform would put ~10% here. The squared draw should put roughly a third.
        assert!(
            share > 0.25,
            "the top decile should absorb far more than its uniform share; got {share:.3}"
        );
    }

    #[test]
    fn zero_ranges_do_not_divide_by_zero() {
        let mut rng = Rng::new(1);
        assert_eq!(rng.below(0), 0);
        assert_eq!(rng.skewed_below(0), 0);
    }
}

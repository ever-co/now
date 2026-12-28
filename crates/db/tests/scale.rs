// SPDX-License-Identifier: Apache-2.0
//! Scale tests: the corpus is built, then the queries the product depends on are measured
//! **against it**.
//!
//! Two things are asserted, and the second matters more than the first:
//!
//! 1. The corpus is genuinely large and genuinely skewed.
//! 2. The board queries use an index and stay inside a latency budget **at that size**. A
//!    sequential scan over a quarter of a million claims is invisible on an empty database and
//!    fatal on a real one, so the plan itself is asserted — not merely the wall-clock, which can
//!    stay green on a fast laptop while the plan is quietly wrong.
//!
//! Run with `EVER_NOW_SCALE=1` to build the full corpus. Without it the test uses the tiny plan, so a
//! normal `cargo test` stays fast — and it says which corpus it used, because a performance number
//! without its corpus is not a number.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the corpus notice must reach the operator"
)]

use std::time::Instant;

use ever_now_core::{Currency, MinimumSale, Money, Rate, SellerKind, SlotPreset};
use ever_now_db::{SeedPlan, apply, connect, core_migration_set, seed};
use sqlx::{PgPool, Row};

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — a skipped scale test is a performance claim nobody made"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — this test requires real Postgres");
        return None;
    };
    let pool = connect(&url, 8)
        .await
        .expect("DATABASE_URL is set but unreachable");
    apply(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    Some(pool)
}

/// Seeds once per test binary.
///
/// Necessary since seeding began truncating: two tests that each seed in parallel now delete each
/// other's corpus mid-assertion. Serialising via a runner flag would work only when someone
/// remembers to pass it, so the tests own the guarantee instead.
static CORPUS: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();

async fn seeded(pool: &PgPool) -> &'static str {
    let (plan, label) = plan();
    CORPUS
        .get_or_init(|| async {
            let started = Instant::now();
            let report = seed(pool, plan).await.expect("seed");
            eprintln!(
                "corpus: {label} — seeded in {:?}: {} tags, {} profiles, {} claims, {} bids",
                started.elapsed(),
                report.tags,
                report.profiles,
                report.claims,
                report.bids
            );
        })
        .await;
    label
}

/// The full corpus only when asked for: a hundred thousand profiles is not something to build on
/// every `cargo test`.
fn plan() -> (SeedPlan, &'static str) {
    if std::env::var("EVER_NOW_SCALE").is_ok() {
        (
            SeedPlan::default(),
            "FULL (100k profiles / 250k claims / 500k bids)",
        )
    } else {
        (
            SeedPlan::tiny(),
            "TINY — set EVER_NOW_SCALE=1 for the real corpus",
        )
    }
}

/// The tag board: top 50 claims on one tag, joined to their profiles.
const BOARD_SQL: &str = "SELECT c.id, c.amount_minor, p.handle, p.kind
         FROM seed_claim c JOIN seed_profile p ON p.id = c.profile_id
         WHERE c.tag_id = $1 ORDER BY c.amount_minor DESC LIMIT 50";

#[tokio::test]
async fn board_queries_use_an_index_and_stay_within_budget_at_scale() {
    let Some(pool) = pool().await else { return };
    let label = seeded(&pool).await;
    eprintln!("measuring against corpus: {label}");

    // Find the busiest tag — the page a real visitor actually lands on, and the one a uniform
    // corpus would never produce.
    let hottest: (i64, i64) = sqlx::query_as(
        "SELECT tag_id, COUNT(*)::bigint FROM seed_claim
         GROUP BY tag_id ORDER BY COUNT(*) DESC LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .expect("hottest tag");
    eprintln!("hottest tag {} carries {} claims", hottest.0, hottest.1);

    // Assert the PLAN, not just the clock. A fast laptop can hide a sequential scan that a
    // production dataset cannot.
    // The SQL is a compile-time constant with a bound parameter — audited, hence AssertSqlSafe.
    let plan_rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "EXPLAIN (ANALYZE, BUFFERS) {BOARD_SQL}"
    )))
    .bind(hottest.0)
    .fetch_all(&pool)
    .await
    .expect("explain");
    let plan_text: String = plan_rows
        .iter()
        .filter_map(|r| r.try_get::<String, _>(0).ok())
        .collect::<Vec<_>>()
        .join("\n");
    eprintln!("--- board plan ---\n{plan_text}\n------------------");

    assert!(
        plan_text.contains("Index") || plan_text.contains("index"),
        "the tag board must use an index; plan was:\n{plan_text}"
    );
    assert!(
        !plan_text.contains("Seq Scan on seed_claim"),
        "the tag board must not sequentially scan claims; plan was:\n{plan_text}"
    );

    // And the wall clock, as a secondary signal.
    let started = Instant::now();
    let rows = sqlx::query(BOARD_SQL)
        .bind(hottest.0)
        .fetch_all(&pool)
        .await
        .expect("board query");
    let elapsed = started.elapsed();
    eprintln!("board query returned {} rows in {elapsed:?}", rows.len());
    assert!(
        elapsed.as_millis() < 250,
        "the busiest tag board took {elapsed:?}, which is over budget"
    );
}

/// The corpus must be skewed in the database, not merely in the generator's unit test.
#[tokio::test]
async fn the_seeded_corpus_is_actually_lopsided() {
    let Some(pool) = pool().await else { return };
    let label = seeded(&pool).await;
    eprintln!("measuring against corpus: {label}");

    let row = sqlx::query(
        "WITH per_tag AS (SELECT tag_id, COUNT(*) AS n FROM seed_claim GROUP BY tag_id)
         SELECT
           (SELECT COALESCE(SUM(n), 0) FROM (SELECT n FROM per_tag ORDER BY n DESC LIMIT
              GREATEST(1, (SELECT COUNT(*) / 10 FROM per_tag))) top)::bigint AS top_decile,
           (SELECT COALESCE(SUM(n), 0) FROM per_tag)::bigint AS total",
    )
    .fetch_one(&pool)
    .await
    .expect("distribution query");

    let top: i64 = row.try_get("top_decile").expect("top_decile");
    let total: i64 = row.try_get("total").expect("total");
    assert!(total > 0, "the corpus must contain claims");

    #[allow(
        clippy::cast_precision_loss,
        reason = "a ratio for a threshold, not an exact value"
    )]
    let share = top as f64 / total as f64;
    eprintln!(
        "the busiest 10% of tags carry {:.1}% of all claims",
        share * 100.0
    );
    assert!(
        share > 0.25,
        "a uniform corpus would put ~10% here and would hide every hot-page problem; got {share:.3}"
    );
}

/// **Every seeded listing must be one the product would actually accept.**
///
/// D50 puts a floor on the sale — $5 as of D55 — so a listing is sellable only when `rate × slot`
/// reaches it. A corpus that ignored that would be full of listings Ever Now itself would refuse — and every
/// measurement taken against it (D24) would describe a simpler system than the one being built,
/// while looking entirely legitimate.
///
/// The assertion is on the **pair**, not on either column: a rate is never wrong on its own, and
/// neither is a preset. Only together do they decide whether money can change hands.
#[tokio::test]
async fn every_seeded_profile_could_actually_be_sold() {
    let Some(pool) = pool().await else { return };
    let corpus = seeded(&pool).await;

    let rows = sqlx::query("SELECT handle, rate_minor, slot_preset, kind FROM seed_profile")
        .fetch_all(&pool)
        .await
        .expect("profiles");

    assert!(!rows.is_empty(), "an empty corpus proves nothing");

    let floor = MinimumSale::d55_usd();
    let hour = SlotPreset::Hour.duration();
    let mut checked = 0_usize;
    let mut seen_presets = std::collections::BTreeSet::new();

    for row in &rows {
        let handle: String = row.try_get("handle").expect("handle");
        let rate_minor: i64 = row.try_get("rate_minor").expect("rate");
        let key: String = row.try_get("slot_preset").expect("preset");
        let kind: String = row.try_get("kind").expect("kind");
        seen_presets.insert(key.clone());

        let preset = preset_from_key(&key)
            .unwrap_or_else(|| panic!("`{handle}` carries an unknown slot preset `{key}`"));
        let rate = Rate::new(Money::from_minor(rate_minor, Currency::Usd), hour).expect("rate");
        let price = rate.sale_price(preset.duration()).expect("price");

        // The rung is on the seller's OWN ladder (D89), not merely one the $5 minimum permits.
        // Deriving the preset from the rate alone would give human sellers on the Humans board
        // `six minutes` — a rung the settings page correctly refuses to
        // offer a person. The API accepting any positive block is deliberate and unaffected;
        // what a shipped corpus must not do is display a state the seller UI forbids.
        assert!(
            SellerKind::from_profile_kind(&kind)
                .presets()
                .contains(&preset),
            "`{handle}` is a {kind} holding `{key}`, which is not on that kind's ladder"
        );

        assert!(
            floor.clears(rate, preset.duration()).expect("clears"),
            "`{handle}` is seeded at {rate_minor} minor/hour selling {key}, which prices the slot \
             at {price} — below the ${} minimum. The corpus contains a listing the product would \
             refuse.",
            floor.amount().minor() / 100
        );
        checked += 1;
    }

    // Both ladders are actually exercised, and this is the control for the per-row assertion
    // above: a corpus that had quietly become all-human would satisfy "no human holds an agent
    // rung" by having nothing to check.
    assert!(
        seen_presets.contains("six_minutes"),
        "no seller holds the agent-only rung, so the ladder assertion above proves nothing: {seen_presets:?}"
    );

    // A corpus where every seller landed on the same preset would satisfy the assertion above
    // while testing nothing about the ladder. Requiring spread is what makes the check meaningful.
    assert!(
        seen_presets.len() >= 3,
        "the corpus used only {} distinct presets ({seen_presets:?}) — boards would never see a \
         realistic mix, and the offerable-set logic would go untested",
        seen_presets.len()
    );

    eprintln!(
        "corpus [{corpus}]: {checked} profiles, all sellable, {} presets in use",
        seen_presets.len()
    );
}

/// The inverse of the seeder's `preset_key`, so the test fails on a drifted column value rather
/// than quietly skipping it.
fn preset_from_key(key: &str) -> Option<SlotPreset> {
    Some(match key {
        "six_minutes" => SlotPreset::SixMinutes,
        "quarter_hour" => SlotPreset::QuarterHour,
        "half_hour" => SlotPreset::HalfHour,
        "hour" => SlotPreset::Hour,
        "day" => SlotPreset::Day,
        "week" => SlotPreset::Week,
        "month" => SlotPreset::Month,
        _ => return None,
    })
}

/// **The board signals must be power-law, not a gentle slope.**
///
/// D48 puts hours-sold and money-earned on every board row, and the board exists to surface the
/// few sellers who differ from the rest. If the corpus spreads volume evenly, every row looks
/// alike, the "top by hours" ordering is meaningless as a query plan, and the page-weight
/// measurement is taken against data no real marketplace produces.
///
/// The property is **easy to lose silently**: squaring a uniform draw gives every profile a
/// non-zero figure and a mean a third of the maximum. It looks skewed in the code and is nearly
/// flat in the data. The check is therefore on the distribution's actual moments, not on the shape
/// of the expression that produced it.
#[tokio::test]
async fn the_board_signals_are_power_law_not_uniform() {
    let Some(pool) = pool().await else { return };
    let corpus = seeded(&pool).await;

    let row = sqlx::query(
        "SELECT count(*)::bigint                                        AS total,
                count(*) FILTER (WHERE seconds_sold = 0)::bigint        AS never_sold,
                COALESCE(max(seconds_sold), 0)::bigint                  AS max_secs,
                COALESCE(avg(seconds_sold), 0)::bigint                   AS mean_secs
         FROM seed_profile",
    )
    .fetch_one(&pool)
    .await
    .expect("signal stats");

    let total: i64 = row.try_get("total").expect("total");
    let never_sold: i64 = row.try_get("never_sold").expect("never_sold");
    let max_secs: i64 = row.try_get("max_secs").expect("max");
    let mean_secs: i64 = row.try_get("mean_secs").expect("mean");

    assert!(
        total > 100,
        "too small a corpus to say anything about a distribution"
    );
    assert!(
        max_secs > 0,
        "nobody sold anything — the signal is not being generated at all"
    );

    // 1. Most sellers have sold nothing. This is the property real marketplaces have and the one
    //    a naive generator never produces.
    //
    //    Compared in integers rather than as a float ratio: the workspace denies lossy casts on
    //    principle, and an exact comparison is the better assertion regardless.
    assert!(
        never_sold * 2 > total,
        "only {never_sold} of {total} sellers have sold nothing. Real marketplaces are mostly \
         empty — a corpus where almost everyone has volume makes every board row look alike",
    );

    // 2. The mean sits far below the maximum. A uniform draw puts the mean at about half the
    //    maximum and a merely-squared one at about a third — which is exactly what the broken
    //    version produced. `mean × 5 < max` puts the bar at 20%.
    assert!(
        mean_secs.saturating_mul(5) < max_secs,
        "a mean of {mean_secs}s against a maximum of {max_secs}s is a slope, not a power law. \
         This check exists because a squared draw once passed for skew here",
    );

    // 3. Earnings must agree with rate and volume. They are derived, so a mismatch means someone
    //    started drawing them independently — which would put rows on the board whose three
    //    numbers contradict each other, in a view designed for comparing them.
    let inconsistent: i64 = sqlx::query(
        "SELECT count(*)::bigint AS n FROM seed_profile
         WHERE seconds_sold = 0 AND earned_minor <> 0",
    )
    .fetch_one(&pool)
    .await
    .expect("consistency")
    .try_get("n")
    .expect("n");
    assert_eq!(
        inconsistent, 0,
        "{inconsistent} sellers have earned money without selling any time — earnings must be \
         derived from volume and rate, never drawn independently"
    );

    eprintln!(
        "corpus [{corpus}]: {never_sold}/{total} never sold, mean {mean_secs}s of max {max_secs}s",
    );
}

/// **A concurrent agent must actually appear in the corpus** — otherwise the case D51 exists for
/// never reaches a single measurement.
///
/// D51 rules that agents may serve buyers concurrently, and that volume orderings therefore use
/// money rather than hours: a concurrent agent at `N = 20` sells 480 hours a day and would
/// permanently outrank twenty humans working around the clock, by arithmetic rather than merit.
///
/// # ⚠️ What this test does NOT establish, stated because the gap is easy to miss
///
/// It proves the **structural** case exists — that some sellers exceed any serial seller's possible
/// volume, so the board code meets that shape. It does **not** validate D51's *economic* claim that
/// "a concurrent agent's price falls as its supply rises".
///
/// The corpus draws rates arbitrarily; it does not simulate price discovery, so a parallel seller
/// here earns proportionally more rather than converging to a market rate. **D51's reasoning rests
/// on an auction dynamic that nothing yet tests**, and modelling it in the seeder would mean
/// inventing an economic model and then testing the invention — which proves nothing about the real
/// one. The honest place to settle it is the auction engine's own simulation (spec 003), and it is
/// recorded as an open item on D51 rather than papered over here.
#[tokio::test]
async fn the_corpus_contains_sellers_no_serial_seller_could_match() {
    let Some(pool) = pool().await else { return };
    let corpus = seeded(&pool).await;

    let row = sqlx::query(
        "SELECT COALESCE(max(concurrency), 0)::int                                   AS max_conc,
                COALESCE(max(seconds_sold) FILTER (WHERE concurrency = 1), 0)::bigint AS serial_max,
                COALESCE(max(seconds_sold) FILTER (WHERE concurrency > 1), 0)::bigint AS parallel_max,
                count(*) FILTER (WHERE concurrency > 1)::bigint                       AS parallel_sellers,
                count(DISTINCT concurrency)::bigint                                   AS distinct_levels
         FROM seed_profile",
    )
    .fetch_one(&pool)
    .await
    .expect("concurrency stats");

    let max_conc: i32 = row.try_get("max_conc").expect("max_conc");
    let serial_max: i64 = row.try_get("serial_max").expect("serial_max");
    let parallel_max: i64 = row.try_get("parallel_max").expect("parallel_max");
    let parallel_sellers: i64 = row.try_get("parallel_sellers").expect("parallel_sellers");
    let distinct_levels: i64 = row.try_get("distinct_levels").expect("distinct_levels");

    assert!(
        max_conc > 1,
        "no seller in the corpus is concurrent, so the case D51 was written for never appears in \
         any measurement — the boards would only ever be tested against serial sellers"
    );
    assert!(
        parallel_sellers > 0 && distinct_levels >= 3,
        "concurrency must be a spread, not one value ({distinct_levels} distinct levels across \
         {parallel_sellers} parallel sellers) — a single level would make the boards' behaviour \
         look like a property of that number"
    );

    // The point of the whole exercise: some seller genuinely exceeds what a serial one could do.
    assert!(
        parallel_max > serial_max,
        "the busiest parallel seller ({parallel_max}s) does not exceed the busiest serial one \
         ({serial_max}s). Concurrency is in the schema but is not producing volume, so the corpus \
         still contains no row the hours-versus-money ruling applies to"
    );

    // A seller may only be concurrent if it is an agent. A concurrent human is a contradiction:
    // D51's premise is that software parallelises and people do not.
    // Filtering on `kind` here is legitimate under D54, which segments the boards by it. The D50
    // guard briefly flagged this — it had been written stricter than the ruling it enforced, and is
    // now narrowed to the validator path, where `kind` genuinely must not appear.
    let concurrent_humans: i64 = sqlx::query(
        "SELECT count(*)::bigint AS n FROM seed_profile WHERE kind = 'human' AND concurrency > 1",
    )
    .fetch_one(&pool)
    .await
    .expect("humans")
    .try_get("n")
    .expect("n");
    assert_eq!(
        concurrent_humans, 0,
        "{concurrent_humans} human sellers are marked concurrent — a person serves one buyer at a \
         time, which is the entire premise D51 rests on"
    );

    eprintln!(
        "corpus [{corpus}]: max concurrency {max_conc}, busiest parallel {parallel_max}s vs \
         busiest serial {serial_max}s"
    );
}

/// **The Teams board is in the corpus** (spec 032 FR-013): team sellers exist, they hold claims, so
/// the third segment is measured at the size the other two are, and some of them serve several
/// buyers at once while others serve one, so "×N only above one" has both cases to render.
///
/// The control is the same count for the other two kinds: a corpus that had become all-team would
/// satisfy "teams have claims" while measuring nothing about a segmented board.
#[tokio::test]
async fn the_corpus_seeds_teams_with_claims_beside_the_other_two_kinds() {
    let Some(pool) = pool().await else { return };
    let corpus = seeded(&pool).await;

    let rows = sqlx::query(
        "SELECT p.kind,
                count(DISTINCT p.id)::bigint                              AS sellers,
                count(c.id)::bigint                                       AS claims,
                count(DISTINCT p.id) FILTER (WHERE p.concurrency > 1)::bigint AS concurrent
           FROM seed_profile p
           LEFT JOIN seed_claim c ON c.profile_id = p.id
          GROUP BY p.kind",
    )
    .fetch_all(&pool)
    .await
    .expect("per-kind counts");
    let by_kind: std::collections::HashMap<String, (i64, i64, i64)> = rows
        .iter()
        .map(|row| {
            (
                row.try_get("kind").expect("kind"),
                (
                    row.try_get("sellers").expect("sellers"),
                    row.try_get("claims").expect("claims"),
                    row.try_get("concurrent").expect("concurrent"),
                ),
            )
        })
        .collect();

    let (teams, team_claims, concurrent_teams) = by_kind.get("team").copied().unwrap_or_default();
    assert!(
        teams > 0,
        "no team seller in the corpus [{corpus}]: {by_kind:?}"
    );
    assert!(
        team_claims > 0,
        "teams hold no claims, so the Teams board is never measured [{corpus}]: {by_kind:?}"
    );
    assert!(
        concurrent_teams > 0 && concurrent_teams < teams,
        "teams must include both one-at-a-time and concurrent sellers [{corpus}]: {by_kind:?}"
    );
    // The control: the other two segments are still there, and still hold claims.
    for kind in ["human", "agent"] {
        let (sellers, claims, _) = by_kind.get(kind).copied().unwrap_or_default();
        assert!(
            sellers > 0 && claims > 0,
            "the {kind} segment vanished from the corpus [{corpus}]: {by_kind:?}"
        );
    }
    assert_eq!(
        by_kind.len(),
        3,
        "exactly the three kinds the boards segment by: {by_kind:?}"
    );
}

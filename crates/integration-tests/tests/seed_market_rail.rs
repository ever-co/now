// SPDX-License-Identifier: Apache-2.0
//! A seeded corpus must be one the live flow can FINISH.
//!
//! # The defect
//!
//! `seed-market` builds a marketplace-shaped database by posting ledger entries directly, and its
//! open auctions additionally leave a real `auction.close` job so the worker finishes them through
//! the live path. That close dispatches the winner's capture, and the capture names a hold **no
//! provider has ever seen**. On the fake rail nobody noticed. On the real Stripe test rail — where
//! dev and stage now run — every seeded close retried with
//!
//! > movement `money.captured|auction:close:<id>:capture` needs `money.hold|auction:seed-<id>:hold`
//! > to have reached the rail first; it is never attempted
//!
//! and then PARKED. That is correct D95 §Q17 behaviour on data that can never settle, and it is
//! operator noise every seeded environment inherits.
//!
//! # What is proved here, and how it is kept honest
//!
//! The rail these tests hand the worker is [`RefusingRail`]: it **fails every call it receives**
//! and counts them. So "no job parked" cannot pass by the dispatcher quietly calling a rail that
//! happened to say yes — any provider call at all parks the job and fails the assertion, and the
//! call counter is asserted at zero independently.
//!
//! `a_seeded_corpus_parks_without_the_marker` is the control this file needs to mean anything: the
//! same corpus, the same closes, the same refusing rail, with `record_rail_calls` turned off — and
//! it asserts jobs DO park with `never attempted` in the error. An assertion that nothing parks is
//! worth nothing unless something can.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use ever_now_admin::seed_market::{MarketPlan, seed_market_with_clock};
use ever_now_core::Rail;
use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_payments_api::{
    AuthorizeRequest, CaptureRequest, PaymentRail, PayoutRequest, RailCapture, RailError,
    RailEvent, RailHold, RailOutcomes, RailPayout, RailRefund, RailTransfer, RefundRequest,
    ReleaseRequest, TransferRequest,
};
use ever_now_plugin_host::MoneyScope;
use ever_now_worker::{RailContext, WorkReport, run_one};
use sqlx::{PgPool, Row};
use time::{Duration, OffsetDateTime};

/// The rail the corpus is booked against.
///
/// `seed-market` books through `MoneyScope::launch_defaults()`, which names Stripe, and the
/// dispatcher refuses to replay a movement booked for one rail against another. So the worker in
/// these tests must be wired to the same name the seed used, or every job parks on the rail check
/// and the test would "pass" the control for the wrong reason.
const SEEDED_RAIL: &str = "stripe";

/// A rail that says no to everything, and remembers how many times it was asked.
///
/// This is the posture that makes the absence assertion mean something. `FakeRail` would accept a
/// capture and the test would go green whether or not the dispatcher had called a provider; here,
/// a single call is both a parked job and a non-zero counter.
#[derive(Debug, Default)]
struct RefusingRail {
    calls: AtomicUsize,
}

impl RefusingRail {
    fn refuse(&self, what: &str) -> RailError {
        self.calls.fetch_add(1, Ordering::SeqCst);
        RailError::Permanent {
            message: format!(
                "RefusingRail was asked to {what}. A seeded movement must never reach a provider."
            ),
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl PaymentRail for RefusingRail {
    fn rail(&self) -> &Rail {
        static STRIPE: std::sync::OnceLock<Rail> = std::sync::OnceLock::new();
        STRIPE.get_or_init(|| Rail::new(SEEDED_RAIL).expect("a valid rail key"))
    }

    async fn authorize(&self, _: AuthorizeRequest) -> Result<RailHold, RailError> {
        Err(self.refuse("authorize"))
    }

    async fn capture(&self, _: CaptureRequest) -> Result<RailCapture, RailError> {
        Err(self.refuse("capture"))
    }

    async fn release(&self, _: ReleaseRequest) -> Result<(), RailError> {
        Err(self.refuse("release"))
    }

    async fn refund(&self, _: RefundRequest) -> Result<RailRefund, RailError> {
        Err(self.refuse("refund"))
    }

    async fn transfer(&self, _: TransferRequest) -> Result<RailTransfer, RailError> {
        Err(self.refuse("transfer"))
    }

    async fn payout(&self, _: PayoutRequest) -> Result<RailPayout, RailError> {
        Err(self.refuse("payout"))
    }
}

/// No asynchronous facts: everything these tests assert is decided by the dispatcher synchronously.
#[async_trait::async_trait]
impl RailOutcomes for RefusingRail {
    async fn pending(&self) -> Vec<RailEvent> {
        Vec::new()
    }

    async fn acknowledge(&self, _: &[RailEvent]) {}
}

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — this file is the only \
             proof that a seeded corpus does not fill the queue with rail work that can never \
             complete, and skipping it silently is how that shipped in the first place"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    // EVERY plugin's set, through the same ordered runner the API and `ever-now-admin seed-market` boot with
    // (D70) — not a hand-picked pair. With only core, auction and ranks migrated, the transfer
    // jobs a close enqueues would fail for nine attempts on a missing `p_wallet.seller`, RELEASED
    // rather than parked, so "nothing parked" would stay true while the chain this test exists to
    // follow was silently broken one hop in.
    for set in ever_now_api::plugins::migration_sets() {
        apply_migrations(&pool, &set).await.expect("migrations");
    }
    Some(pool)
}

fn scope() -> MoneyScope {
    MoneyScope::from_parts(None, Some(SEEDED_RAIL)).expect("a valid rail key")
}

fn rail_context(rail: &Arc<RefusingRail>) -> RailContext {
    RailContext {
        rail: Arc::clone(rail) as Arc<dyn PaymentRail>,
        outcomes: vec![Arc::clone(rail) as Arc<dyn RailOutcomes>],
        checkout: None,
    }
}

/// Serialises the two tests in this file.
///
/// Unlike `rail_dispatch.rs`, these cannot scope themselves by a caller-chosen key: the movement
/// keys are minted from ULIDs the *seeder* generates, and a test cannot filter on an identity it
/// only learns by reading the rows it is trying to filter. So the scope is a job-id watermark, and
/// a watermark only means "mine" while nothing else is enqueuing. Run in parallel they read each
/// other's jobs — which is exactly how the first run of this file failed, the fixed test seeing the
/// control's parked movements and the control seeing the fixed test's seeded ones.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The highest job id before this test wrote anything — every job past it is this test's own.
async fn job_watermark(pool: &PgPool) -> i64 {
    sqlx::query_scalar::<_, i64>("SELECT COALESCE(MAX(id), 0)::bigint FROM ever_now_job")
        .fetch_one(pool)
        .await
        .expect("job watermark")
}

/// Builds a small open-auction corpus whose closes are already due.
///
/// The clock is wound back two days rather than the rows being edited afterwards: `seed-market`
/// schedules each close 5 minutes to 24 hours after the instant it is given, so a seed taken two
/// days ago is a seed whose every auction is now overdue — by the seeder's own arithmetic, with no
/// fixture reaching in to move a date the product owns.
///
/// The seed is nanosecond-derived so two runs of this file never mint the same seller handles,
/// round ULIDs or ledger references on a shared database.
async fn seed_open_auctions(pool: &PgPool, open_auctions: usize, record_rail_calls: bool) -> u64 {
    let two_days_ago = OffsetDateTime::now_utc() - Duration::days(2);
    seed_open_auctions_at(pool, open_auctions, record_rail_calls, two_days_ago).await
}

/// [`seed_open_auctions`], seeded as of `at` — today's clock leaves every close still ahead.
async fn seed_open_auctions_at(
    pool: &PgPool,
    open_auctions: usize,
    record_rail_calls: bool,
    at: OffsetDateTime,
) -> u64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(97, |elapsed| elapsed.as_nanos());
    let rng_seed = u64::try_from(nanos & u128::from(u64::MAX)).unwrap_or(97);
    seed_with(pool, open_auctions, record_rail_calls, at, rng_seed)
        .await
        .expect("seed a small market")
}

/// [`seed_open_auctions_at`] with the corpus's seed given, and the seeder's error handed back.
async fn seed_with(
    pool: &PgPool,
    open_auctions: usize,
    record_rail_calls: bool,
    at: OffsetDateTime,
    rng_seed: u64,
) -> Result<u64, String> {
    let report = seed_market_with_clock(
        pool,
        MarketPlan {
            // Comfortably more sellers than open auctions: one open round per seller is a hard
            // constraint the seeder enforces by skipping collisions, and a tight pool would
            // silently produce fewer auctions than asked for.
            sellers: open_auctions * 8,
            tags: 4,
            sold_slots: 0,
            claims: 0,
            open_auctions,
            days: 1,
            rng_seed,
            record_rail_calls,
        },
        move || at,
    )
    .await
    .map_err(|error| error.to_string())?;
    Ok(report.seeded_rail_calls)
}

/// Runs this test's jobs to a standstill, following the whole chain a close sets off.
///
/// Each pass pulls the test's own queue forward in time first. That is not a convenience: a seeded
/// close is scheduled hours out and the transfer it enqueues a further day beyond the slot it sold,
/// and `run_one` correctly refuses a job that is not due. Without the pull-forward the pass would
/// stop at the capture and the rest of the chain — the transfer, the escrow release, the close of
/// the next round — would never be examined, and the queue that has to drain would be judged on its
/// first hop.
///
/// Re-presenting released jobs is also how the retry ladder runs in dev: 60 seconds apart, eight
/// times, then parked. The control needs that; the marked corpus never uses it, because nothing is
/// released.
async fn drain_my_jobs(
    pool: &PgPool,
    rail: &Arc<RefusingRail>,
    watermark: i64,
    passes: i32,
) -> WorkReport {
    let mut total = WorkReport::default();
    for _ in 0..passes {
        sqlx::query(
            "UPDATE ever_now_job SET run_at = NULL, claimed_at = NULL
              WHERE id > $1 AND completed_at IS NULL AND parked_at IS NULL",
        )
        .bind(watermark)
        .execute(pool)
        .await
        .expect("pull this test's queue forward");
        let ids: Vec<i64> = sqlx::query_scalar(
            "SELECT id FROM ever_now_job
              WHERE id > $1 AND completed_at IS NULL AND parked_at IS NULL
              ORDER BY id",
        )
        .bind(watermark)
        .fetch_all(pool)
        .await
        .expect("claimable job ids");
        if ids.is_empty() {
            break;
        }
        for id in ids {
            let report = run_one(pool, &scope(), &rail_context(rail), id)
                .await
                .expect("run one job");
            total.completed += report.completed;
            total.released += report.released;
            total.parked += report.parked;
        }
    }
    total
}

/// The standing count of movements that exist only in a seeded corpus.
///
/// D95 §Q17 allows a retry to be made terminal only if the terminal state is **observable**. This
/// is the fact that makes [`ever_now_db::STATE_SEEDED`] observable the way a park is: queryable at
/// any moment by anyone attached to the database, rather than a log line that existed for one tick
/// at the instant of settlement.
async fn seeded_movement_count(pool: &PgPool) -> i64 {
    let mut conn = pool.acquire().await.expect("a connection");
    ever_now_db::seeded_call_count(&mut conn)
        .await
        .expect("the seeded-movement count")
}

/// The boundary `Lane::for_duration` splits on: at or below is held, above is captured up front.
const EIGHT_HOURS_NANOS: i64 = 8 * 3_600_000_000_000;

/// How many corpora to seed before giving up on drawing both lanes.
///
/// One draw of 24 auctions misses the capture lane only rarely — roughly a quarter of the presets
/// a seller can offer are week or month blocks — but "rarely" is how a vacuous pass hides. Each
/// extra attempt is another independent draw, so a real seeder reaches both lanes on the first or
/// second; a seeder hard-coded to one lane exhausts all of them and fails, which is the point.
const LANE_COVERAGE_ATTEMPTS: usize = 4;

/// `(hold-lane leaders, capture-lane leaders)` by the shape they were actually booked in.
fn lane_counts(leaders: &[(String, i64)]) -> (usize, usize) {
    let capture = leaders
        .iter()
        .filter(|(movement, _)| movement.starts_with("money.captured|"))
        .count();
    (leaders.len() - capture, capture)
}

/// Whether the corpus exercises both lanes, so the per-leader property is not vacuous on one.
fn both_lanes_present(leaders: &[(String, i64)]) -> bool {
    let (hold, capture) = lane_counts(leaders);
    hold > 0 && capture > 0
}

/// Seeds open auctions until the corpus contains **both** lanes, and returns what it holds.
///
/// # Why coverage is built rather than assumed
///
/// The lane property this file asserts is only as good as the corpus it runs over, and which
/// presets a seeded run draws is the PRNG's business — the rng seed is nanosecond-derived, so it
/// differs every run. A corpus that happened to contain no week- or month-block round satisfies
/// that property without once examining the capture lane, which is precisely the half that was
/// broken and precisely how it stayed invisible. Topping the draw up until both lanes appear turns
/// the property from a hope into a control: a seeder hard-coded to one lane can never satisfy this
/// no matter how many times it draws, so it fails here, deterministically, every run.
///
/// Returns `(synthetic movements recorded, every seeded leader with its round's block)`.
async fn seed_corpus_covering_both_lanes(pool: &PgPool) -> (u64, Vec<(String, i64)>) {
    let mut seeded = seed_open_auctions(pool, 24, true).await;
    assert!(
        seeded > 0,
        "the seed recorded no synthetic rail calls at all — the corpus under test is not the one \
         this test means to exercise"
    );
    let mut leaders = seeded_leaders(pool).await;
    for _ in 1..LANE_COVERAGE_ATTEMPTS {
        if both_lanes_present(&leaders) {
            break;
        }
        seeded += seed_open_auctions(pool, 24, true).await;
        leaders = seeded_leaders(pool).await;
    }
    let (hold, capture) = lane_counts(&leaders);
    assert!(
        both_lanes_present(&leaders),
        "after {LANE_COVERAGE_ATTEMPTS} draws the corpus still holds only one lane ({hold} hold, \
         {capture} capture). The per-leader lane property would then pass without ever examining \
         the lane that was broken, so this is a failure, not a skip."
    );
    (seeded, leaders)
}

/// Every seeded leader, with the block of the round it leads.
///
/// Read back rather than remembered, so the assertion is over what the corpus actually contains
/// instead of over what the test believes it asked for.
async fn seeded_leaders(pool: &PgPool) -> Vec<(String, i64)> {
    sqlx::query(
        "SELECT c.movement_key, r.block_nanos
           FROM ever_now_rail_call c
           JOIN p_auction.round r
             ON c.movement_key = 'money.hold|auction:' || r.leader_money_ref
             OR c.movement_key = 'money.captured|auction:' || r.leader_money_ref
          WHERE c.state = 'seeded' AND r.status = 'open'",
    )
    .fetch_all(pool)
    .await
    .expect("seeded leaders")
    .iter()
    .map(|row| {
        (
            row.try_get("movement_key").expect("movement_key"),
            row.try_get("block_nanos").expect("block_nanos"),
        )
    })
    .collect()
}

/// `(movement_key, state, rail_ref, last_error)` for every rail call this test's jobs produced.
async fn my_rail_calls(
    pool: &PgPool,
    watermark: i64,
) -> Vec<(String, String, Option<String>, Option<String>)> {
    sqlx::query(
        "SELECT c.movement_key, c.state, c.rail_ref, c.last_error
           FROM ever_now_rail_call c
          WHERE c.movement_key IN (
                SELECT j.payload->>'movement_key' FROM ever_now_job j
                 WHERE j.id > $1 AND j.kind = 'money.rail')
          ORDER BY c.movement_key",
    )
    .bind(watermark)
    .fetch_all(pool)
    .await
    .expect("rail calls")
    .iter()
    .map(|row| {
        (
            row.try_get("movement_key").expect("movement_key"),
            row.try_get("state").expect("state"),
            row.try_get("rail_ref").expect("rail_ref"),
            row.try_get("last_error").expect("last_error"),
        )
    })
    .collect()
}

/// This test's jobs that are neither completed nor parked, with why they were last released —
/// those DUE now (`waiting` false), or those that put themselves back to a later instant (`true`).
///
/// A released job is the failure mode "no parked jobs" cannot see: it is not parked, so the absence
/// assertion holds, and it is not done either. A suite asserting only that nothing parked could go
/// green with dozens of transfer jobs stuck in exactly that state.
///
/// The split is spec 033's: a block's start and end jobs, run before the
/// block's own instant — which the drain below does to every job, pulling the whole queue forward —
/// put themselves back to that instant instead of completing and losing the announcement. Such a
/// job is scheduled, not stuck; the test lists them separately and allows only those two kinds.
async fn unfinished_jobs(
    pool: &PgPool,
    watermark: i64,
    waiting: bool,
) -> Vec<(i64, String, Option<String>)> {
    sqlx::query(
        "SELECT id, kind, last_error FROM ever_now_job
          WHERE id > $1 AND completed_at IS NULL AND parked_at IS NULL
            AND (run_at IS NOT NULL AND run_at > now()) = $2
          ORDER BY id",
    )
    .bind(watermark)
    .bind(waiting)
    .fetch_all(pool)
    .await
    .expect("unfinished jobs")
    .iter()
    .map(|row| {
        (
            row.try_get("id").expect("id"),
            row.try_get("kind").expect("kind"),
            row.try_get("last_error").expect("last_error"),
        )
    })
    .collect()
}

/// The jobs left WAITING for a later instant (spec 033): only the timed jobs
/// may — a block's start and end, a round's close, a silence release — and each only for its OWN
/// instant: the block's start or end, the round's scheduled close, the window's close. Every
/// seeded capture has answered, so nothing but the clock can be holding one back, and a job that
/// came due early (the drain pulls the whole queue forward) is put back rather than completed —
/// completing a close early would leave the round open with nothing left to close it.
///
/// A waiting close names the round it closes, and that round is the open one; and no round waits
/// on two close jobs for one instant: a close job that named only the
/// seller would be put back from one round's close to the next's, and they would pile up.
async fn assert_waiting_jobs_wait_for_their_own_instants(pool: &PgPool, watermark: i64) {
    let waiting = unfinished_jobs(pool, watermark, true).await;
    assert!(
        waiting.iter().all(|(_, kind, _)| matches!(
            kind.as_str(),
            "slot.started" | "slot.ended" | "auction.close" | "escrow.release"
        )),
        "only the timed jobs may wait for their own instant: {waiting:#?}"
    );
    let elsewhere: Vec<(i64, String)> = sqlx::query_as(
        "SELECT j.id, j.kind FROM ever_now_job j
           LEFT JOIN p_auction.slot s ON s.capture_ref = j.payload->>'capture_ref'
           LEFT JOIN p_auction.round r
                  ON r.seller = j.payload->>'seller' AND r.status = 'open'
          WHERE j.id > $1 AND j.completed_at IS NULL AND j.parked_at IS NULL
            AND j.run_at > now()
            AND NOT ((j.kind = 'slot.started' AND j.run_at = s.start_at)
                  OR (j.kind = 'slot.ended' AND j.run_at = s.end_at)
                  OR (j.kind = 'escrow.release' AND j.run_at = s.release_at)
                  OR (j.kind = 'auction.close' AND j.run_at = r.scheduled_close
                      AND j.payload->>'auction' = r.id))",
    )
    .bind(watermark)
    .fetch_all(pool)
    .await
    .expect("waiting jobs");
    assert!(
        elsewhere.is_empty(),
        "a waiting job is not at its own instant: {elsewhere:#?}"
    );
    let duplicates: Vec<(Option<String>, OffsetDateTime, i64)> = sqlx::query_as(
        "SELECT payload->>'seller', run_at, count(*) FROM ever_now_job
          WHERE id > $1 AND kind = 'auction.close' AND completed_at IS NULL AND parked_at IS NULL
          GROUP BY 1, 2 HAVING count(*) > 1",
    )
    .bind(watermark)
    .fetch_all(pool)
    .await
    .expect("duplicate closes");
    assert!(
        duplicates.is_empty(),
        "a round waits on two close jobs for one instant: {duplicates:#?}"
    );
    // And no round of this corpus is left open with nothing to close it: the job that came due
    // early and was COMPLETED rather than put back (a close job naming only the seller, run before
    // its round was due) left exactly that.
    let unclosable: Vec<String> = sqlx::query_scalar(
        "SELECT r.id FROM p_auction.round r
          WHERE r.status = 'open'
            AND r.seller IN (SELECT payload->>'seller' FROM ever_now_job
                              WHERE id > $1 AND kind = 'auction.close')
            AND NOT EXISTS (SELECT 1 FROM ever_now_job j
                             WHERE j.id > $1 AND j.kind = 'auction.close'
                               AND j.completed_at IS NULL AND j.parked_at IS NULL
                               AND j.payload->>'auction' = r.id)",
    )
    .bind(watermark)
    .fetch_all(pool)
    .await
    .expect("open rounds");
    assert!(
        unclosable.is_empty(),
        "an open round has no close job waiting for it: {unclosable:#?}"
    );
}

async fn parked_jobs(pool: &PgPool, watermark: i64) -> Vec<(i64, String, Option<String>)> {
    sqlx::query(
        "SELECT id, kind, last_error FROM ever_now_job
          WHERE id > $1 AND parked_at IS NOT NULL ORDER BY id",
    )
    .bind(watermark)
    .fetch_all(pool)
    .await
    .expect("parked jobs")
    .iter()
    .map(|row| {
        (
            row.try_get("id").expect("id"),
            row.try_get("kind").expect("kind"),
            row.try_get("last_error").expect("last_error"),
        )
    })
    .collect()
}

/// THE test: a seeded corpus closes its auctions, moves no money at a provider, and parks nothing.
#[tokio::test]
async fn a_seeded_corpus_closes_without_parking_or_touching_a_provider() {
    let _serialised = ONE_AT_A_TIME.lock().await;
    let Some(pool) = pool().await else { return };
    let rail = Arc::new(RefusingRail::default());
    let watermark = job_watermark(&pool).await;
    let seeded_before = seeded_movement_count(&pool).await;

    let (seeded, leaders) = seed_corpus_covering_both_lanes(&pool).await;

    // Every seeded leader must be booked in the shape ITS OWN lane implies. A leader booked in the
    // other lane's shape is a round whose close consumes a movement that was never posted, and it
    // would go unseen, because most seeded blocks are short.
    // The corpus above is guaranteed to contain both lanes, so this loop cannot pass by never
    // reaching the rare one.
    for (movement, block_nanos) in &leaders {
        let capture_lane = *block_nanos > EIGHT_HOURS_NANOS;
        assert_eq!(
            capture_lane,
            movement.starts_with("money.captured|"),
            "leader `{movement}` on a {block_nanos}ns block is booked in the wrong lane's shape"
        );
    }

    // The SAME pass budget the control uses. A shorter one would leave a regression looking like
    // "some jobs are still queued" instead of the park this test's headline assertion names: a
    // dispatcher that had stopped recognising the seeded prerequisite would release, not park,
    // until the ladder ran out, and the ladder must be allowed to run out.
    let report = drain_my_jobs(
        &pool,
        &rail,
        watermark,
        ever_now_worker::rail::MAX_ATTEMPTS + 2,
    )
    .await;

    let parked = parked_jobs(&pool, watermark).await;
    assert!(
        parked.is_empty(),
        "a seeded corpus parked {} job(s): {parked:#?}",
        parked.len()
    );
    assert_eq!(report.parked, 0, "worker reported parks: {report:?}");
    assert_waiting_jobs_wait_for_their_own_instants(&pool, watermark).await;
    let unfinished = unfinished_jobs(&pool, watermark, false).await;
    assert!(
        unfinished.is_empty(),
        "the seeded corpus left {} job(s) neither done nor parked — a queue that never drains is \
         the failure `no parked jobs` cannot see: {unfinished:#?}",
        unfinished.len()
    );
    assert_eq!(
        rail.calls(),
        0,
        "the dispatcher called the provider {} time(s) for money that exists only in seed data",
        rail.calls()
    );

    let calls = my_rail_calls(&pool, watermark).await;
    assert!(
        !calls.is_empty(),
        "the closes enqueued no rail work at all — this test would then be asserting the absence \
         of something that never existed"
    );
    for (movement, state, handle, error) in &calls {
        assert_eq!(
            state,
            ever_now_db::STATE_SEEDED,
            "movement `{movement}` is `{state}`, not `{}` — a seeded movement recorded as anything \
             else either reached a provider or is about to be counted as one that did (D95). \
             last_error: {error:?}",
            ever_now_db::STATE_SEEDED
        );
        // D95's line, made mechanical: an operator or a report reading this row must not be able to
        // mistake it for a Stripe handle.
        let handle = handle
            .as_deref()
            .unwrap_or_else(|| panic!("movement `{movement}` is seeded but carries no handle"));
        assert!(
            handle.starts_with(ever_now_db::SEED_HANDLE_PREFIX),
            "movement `{movement}` carries handle `{handle}`, which does not announce itself as \
             seeded"
        );
        assert!(
            !error
                .as_deref()
                .unwrap_or_default()
                .contains("never attempted"),
            "movement `{movement}` still records the pre-fix waiting error: {error:?}"
        );
    }

    // Every synthetic movement this test created is standing, countable evidence — not a log line
    // that has already scrolled away. D95 §Q17 makes that the condition for turning a retry
    // terminal: PARKED earns it with `parked_job_count`, and settling inside a corpus completes
    // the job exactly as a real settlement does, so `ever_now_job` cannot tell the two apart and this
    // count is the only thing that can.
    //
    // Asserted as an exact arithmetic identity rather than "greater than zero": the leaders the
    // seeder recorded, plus one for each dependent the dispatcher settled, and nothing else. A
    // count that merely grew would also be satisfied by a movement recorded seeded that should
    // never have been.
    let seeded_after = seeded_movement_count(&pool).await;
    let expected = seeded_before
        + i64::try_from(seeded).expect("seeded leaders fit in i64")
        + i64::try_from(calls.len()).expect("settled dependents fit in i64");
    assert_eq!(
        seeded_after,
        expected,
        "the standing seeded-movement count is {seeded_after}, not {expected} ({seeded_before} \
         before + {seeded} seeded leader(s) + {} dependent(s) settled in the corpus)",
        calls.len()
    );
}

/// THE CONTROL: the identical corpus without the marker parks, with the error the marker removes.
///
/// Without this the test above is an absence assertion with nothing behind it — it would pass on a
/// corpus that enqueued no rail work at all, on a worker that never ran, and on a dispatcher that
/// had quietly stopped dispatching.
#[tokio::test]
async fn a_seeded_corpus_parks_without_the_marker() {
    let _serialised = ONE_AT_A_TIME.lock().await;
    let Some(pool) = pool().await else { return };
    let rail = Arc::new(RefusingRail::default());
    let watermark = job_watermark(&pool).await;

    let seeded = seed_open_auctions(&pool, 24, false).await;
    assert_eq!(
        seeded, 0,
        "the control asked for no seeded rail calls and got {seeded}"
    );

    // Every attempt below the cap is a retry, so the first pass releases rather than parks. The
    // ladder has to be walked to its end before the park it is being asked to demonstrate exists.
    let parks = drain_my_jobs(
        &pool,
        &rail,
        watermark,
        ever_now_worker::rail::MAX_ATTEMPTS + 2,
    )
    .await
    .parked;
    assert!(parks > 0, "the worker never reported a park in the control");

    let parked = parked_jobs(&pool, watermark).await;
    assert!(
        !parked.is_empty(),
        "the control did not park anything, so the fixed test's `parked.is_empty()` proves nothing"
    );

    let calls = my_rail_calls(&pool, watermark).await;
    let never_attempted = calls
        .iter()
        .filter(|(_, _, _, error)| {
            error
                .as_deref()
                .unwrap_or_default()
                .contains("to have reached the rail first")
        })
        .count();
    assert!(
        never_attempted > 0,
        "the control parked, but not for the reason the fix addresses. Rail calls: {calls:#?}"
    );
    assert!(
        calls
            .iter()
            .all(|(_, state, _, _)| state != ever_now_db::STATE_SEEDED),
        "the control recorded a seeded movement despite `record_rail_calls: false`: {calls:#?}"
    );
}

/// A seeded close job run BEFORE its round is due — the drain pulls
/// the whole queue forward — waits for that round's own close, because it names the round it
/// closes. One that named only the seller was completed instead, and left the round open with
/// nothing left to close it. Seeded with today's clock, so every close is still ahead; the control
/// for the closes themselves is the test above, whose seed is two days old.
#[tokio::test]
async fn a_seeded_close_run_early_waits_for_its_own_round() {
    let _serialised = ONE_AT_A_TIME.lock().await;
    let Some(pool) = pool().await else { return };
    let rail = Arc::new(RefusingRail::default());
    let watermark = job_watermark(&pool).await;
    seed_open_auctions_at(&pool, 6, true, OffsetDateTime::now_utc()).await;
    let closes = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM ever_now_job
              WHERE id > $1 AND kind = 'auction.close' AND completed_at IS NULL",
        )
        .bind(watermark)
        .fetch_one(&pool)
        .await
        .expect("close jobs")
    };
    let seeded = closes().await;
    assert!(seeded > 0, "the seed queued no close at all");

    drain_my_jobs(&pool, &rail, watermark, 2).await;

    assert_waiting_jobs_wait_for_their_own_instants(&pool, watermark).await;
    assert_eq!(
        closes().await,
        seeded,
        "every seeded close still waits for its round"
    );
    assert_eq!(rail.calls(), 0, "nothing reached a provider");
}

/// A corpus seeded again over sellers who still have a round open —
/// the round an earlier run's close opened next, on a database the suite shares — skips those
/// sellers instead of dying on `round_one_open_per_seller`. The open-auction lane minted its
/// sellers from the corpus seed and never read what was already open (the demo lane did); the
/// suite met it once the seed tests' corpora had piled up. The same seed twice, a second apart,
/// is the deterministic version: every seller the second run mints holds the first run's round.
#[tokio::test]
async fn a_rerun_over_open_rounds_skips_their_sellers() {
    let _serialised = ONE_AT_A_TIME.lock().await;
    let Some(pool) = pool().await else { return };
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(98, |elapsed| elapsed.as_nanos());
    let rng_seed = u64::try_from(nanos & u128::from(u64::MAX)).unwrap_or(98) ^ 0x5EED;
    let at = OffsetDateTime::now_utc();
    seed_with(&pool, 4, false, at, rng_seed)
        .await
        .expect("the first corpus");
    seed_with(&pool, 4, false, at + Duration::seconds(1), rng_seed)
        .await
        .expect("a rerun over sellers whose rounds are still open");
}

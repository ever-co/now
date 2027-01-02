// SPDX-License-Identifier: Apache-2.0
//! The timed jobs, through the real worker (spec 033).
//!
//! - **Due by the database's clock.** `auction.close`, `escrow.release` and `feedback.reveal` decide "due" by the
//!   DATABASE's clock alone. Each is handed to the worker in the order that exposes a wrong clock: the
//!   job claimable at its original instant while the instant it waits for has moved 20 seconds
//!   ahead by the database's clock. The worker must put it back to exactly that instant — not
//!   complete it, not count an attempt, not act — and act once the database's clock has passed it.
//!   The functions' own tests (`rounds.rs`, `double_blind.rs`) hold the decision; these hold the
//!   worker's mapping of "later" onto the queue.
//! - Close jobs name their round: a round extended N times leaves no close job behind once
//!   it has closed.
//! - **L1.** A run whose claim was taken over commits nothing.
//! - **L2.** The capture's pull-forward of its block jobs can use the partial index made for it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ever_now_core::{Currency, Money};
use ever_now_db::{PgPool, apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_auction::{MANIFEST as AUCTION, engine, service, store};
use ever_now_plugin_host::MoneyScope;
use ever_now_plugin_payments_fake::FakeRail;
use ever_now_worker::{RailContext, WorkReport, run_one};
use sqlx::Acquire as _;
use time::{Duration, OffsetDateTime};

static SEQ: AtomicU64 = AtomicU64::new(0);

/// A name no other test — in this run or an earlier one on the same database — has used. The
/// process id and a counter alone repeat across runs (the counter restarts, and Windows reuses
/// process ids quickly), so a local database that outlives one run could hand a test another run's
/// seller, round or idempotency key; the clock makes it unique across runs too.
fn unique(label: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_nanos())
        .unwrap_or_default();
    format!(
        "{label}-{}-{nanos}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        eprintln!("SKIP timed_jobs: DATABASE_URL is unset");
        return None;
    };
    let pool = connect(&url, 6).await.ok()?;
    apply_migrations(&pool, &core_migration_set()).await.ok()?;
    for set in ever_now_api::plugins::migration_sets() {
        apply_migrations(&pool, &set).await.ok()?;
    }
    Some(pool)
}

fn rail_context() -> RailContext {
    RailContext {
        rail: Arc::new(FakeRail::default()),
        outcomes: Vec::new(),
        checkout: None,
    }
}

async fn run(pool: &PgPool, job: i64) -> WorkReport {
    run_one(pool, &MoneyScope::launch_defaults(), &rail_context(), job)
        .await
        .expect("the worker runs")
}

/// A seller on a one-hour block (`escrow` as given) and a buy-now by `buyer`, which opens the
/// round for the next slot. Returns the buy-now's response.
async fn sold(pool: &PgPool, seller: &str, buyer: &str, escrow: bool) -> serde_json::Value {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    store::upsert_listing(
        &mut tx,
        seller,
        Duration::hours(1),
        Money::from_minor(6_000, Currency::Usd),
        Duration::ZERO,
        escrow,
    )
    .await
    .expect("listing");
    tx.commit().await.expect("commit");
    let won = bid(pool, seller, buyer, 6_000).await;
    assert_eq!(won["outcome"], "won", "{won}");
    won
}

/// A bid placed and applied the way the API does it, in one transaction.
async fn bid(pool: &PgPool, seller: &str, bidder: &str, minor: i64) -> serde_json::Value {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let placed = service::place_bid(
        &mut tx,
        seller,
        &engine::BidRequest {
            bidder: bidder.to_owned(),
            amount: Money::from_minor(minor, Currency::Usd),
            idempotency_key: unique("k"),
            rail_hold: None,
            buyer_fee: None,
        },
        OffsetDateTime::now_utc(),
        &engine::AuctionPolicy::defaults(),
    )
    .await
    .expect("bid");
    let effects = ever_now_checkout::sale_facts::fill(&mut tx, placed.effects)
        .await
        .expect("sale facts");
    ever_now_plugin_host::apply(
        &mut tx,
        AUCTION.id,
        AUCTION.capabilities,
        &MoneyScope::launch_defaults(),
        &effects,
    )
    .await
    .expect("apply");
    tx.commit().await.expect("commit");
    placed.response
}

/// The seller's open round.
async fn open_round(pool: &PgPool, seller: &str) -> String {
    sqlx::query_scalar("SELECT id FROM p_auction.round WHERE seller = $1 AND status = 'open'")
        .bind(seller)
        .fetch_one(pool)
        .await
        .expect("an open round")
}

async fn round_status(pool: &PgPool, round: &str) -> String {
    sqlx::query_scalar("SELECT status FROM p_auction.round WHERE id = $1")
        .bind(round)
        .fetch_one(pool)
        .await
        .expect("the round")
}

/// A job of `kind` with `payload`, claimable now: the job as it stands at its ORIGINAL instant.
async fn claimable(pool: &PgPool, kind: &str, payload: serde_json::Value) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO ever_now_job (kind, payload, run_at) VALUES ($1, $2, now() - interval '1 second')
         RETURNING id",
    )
    .bind(kind)
    .bind(payload)
    .fetch_one(pool)
    .await
    .expect("a job")
}

/// Returns once a session is waiting on a lock held by session `pid`, as Postgres reports it — the
/// state the test acts on, rather than a sleep that guesses when it is reached.
async fn blocked_by(pool: &PgPool, pid: i32) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity WHERE $1 = ANY(pg_blocking_pids(pid))",
        )
        .bind(pid)
        .fetch_one(pool)
        .await
        .expect("pg_stat_activity");
        if waiting > 0 {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "nothing ever waited on session {pid}'s lock"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

/// `(completed, run_at, attempts, claimed)` of a job.
async fn job(pool: &PgPool, id: i64) -> (bool, Option<OffsetDateTime>, i32, bool) {
    sqlx::query_as(
        "SELECT completed_at IS NOT NULL, run_at, attempts, claimed_at IS NOT NULL
           FROM ever_now_job WHERE id = $1",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .expect("the job")
}

async fn make_due(pool: &PgPool, id: i64) {
    sqlx::query("UPDATE ever_now_job SET run_at = now() - interval '1 second' WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await
        .expect("make the job due");
}

/// Asserts the worker put job `id` back to exactly `at`: not completed, unclaimed, no attempt
/// counted — the worker's mapping of a timed answer "later" onto the queue.
async fn assert_put_back_to(pool: &PgPool, id: i64, at: OffsetDateTime, report: WorkReport) {
    assert_eq!(
        report,
        WorkReport {
            completed: 0,
            released: 1,
            parked: 0
        },
        "put back, not completed"
    );
    assert_eq!(
        job(pool, id).await,
        (false, Some(at), 0, false),
        "put back to exactly {at}, unclaimed, no attempt counted"
    );
}

/// The close. The round's close moved 20 seconds ahead (by the database's clock) after
/// its job came due — the case where a bid near the hard cap moved the close a
/// moment after the original instant. The worker puts the job back to the new close and the round
/// stays open; once the close has passed by the database's clock, it closes, once.
#[tokio::test]
async fn the_worker_closes_a_round_by_the_database_clock_alone() {
    let Some(pool) = pool().await else { return };
    let seller = unique("tjclose");
    sold(&pool, &seller, &unique("bopen"), false).await;
    let round = open_round(&pool, &seller).await;
    let close: OffsetDateTime = sqlx::query_scalar(
        "UPDATE p_auction.round SET scheduled_close = now() + interval '20 seconds'
          WHERE id = $1 RETURNING scheduled_close",
    )
    .bind(&round)
    .fetch_one(&pool)
    .await
    .expect("a close just ahead");
    let id = claimable(
        &pool,
        engine::CLOSE_JOB,
        serde_json::json!({ "seller": seller, "auction": round }),
    )
    .await;

    let report = run(&pool, id).await;
    assert_put_back_to(&pool, id, close, report).await;
    assert_eq!(
        round_status(&pool, &round).await,
        "open",
        "not closed early"
    );

    sqlx::query(
        "UPDATE p_auction.round SET scheduled_close = now() - interval '1 second' WHERE id = $1",
    )
    .bind(&round)
    .execute(&pool)
    .await
    .expect("the close has passed");
    make_due(&pool, id).await;
    assert_eq!(run(&pool, id).await.completed, 1);
    assert_eq!(round_status(&pool, &round).await, "lapsed", "closed, once");
}

/// The silence release. The window closes 20 seconds ahead by the database's clock: the
/// worker puts the job back to that close and the gate stays pending; once it has closed, the gate
/// is released, once.
#[tokio::test]
async fn the_worker_releases_by_the_database_clock_alone() {
    let Some(pool) = pool().await else { return };
    let seller = unique("tjrel");
    let won = sold(&pool, &seller, &unique("brel"), true).await;
    let slot_id = won["slot_id"].as_str().expect("slot id").to_owned();
    let capture_ref: String =
        sqlx::query_scalar("SELECT capture_ref FROM p_auction.slot WHERE id = $1")
            .bind(&slot_id)
            .fetch_one(&pool)
            .await
            .expect("capture ref");
    let closes: OffsetDateTime = sqlx::query_scalar(
        "UPDATE p_auction.slot SET start_at = now() - interval '3 hours',
                end_at = now() - interval '2 hours', release_at = now() + interval '20 seconds'
          WHERE id = $1 RETURNING release_at",
    )
    .bind(&slot_id)
    .fetch_one(&pool)
    .await
    .expect("a window closing just ahead");
    let id = claimable(
        &pool,
        engine::RELEASE_JOB,
        serde_json::json!({ "capture_ref": capture_ref }),
    )
    .await;
    let gate = || async {
        sqlx::query_scalar::<_, String>("SELECT release_state FROM p_auction.slot WHERE id = $1")
            .bind(&slot_id)
            .fetch_one(&pool)
            .await
            .expect("the gate")
    };

    let report = run(&pool, id).await;
    assert_put_back_to(&pool, id, closes, report).await;
    assert_eq!(gate().await, "pending", "not released early");

    sqlx::query("UPDATE p_auction.slot SET release_at = now() - interval '1 second' WHERE id = $1")
        .bind(&slot_id)
        .execute(&pool)
        .await
        .expect("the window has closed");
    make_due(&pool, id).await;
    assert_eq!(run(&pool, id).await.completed, 1);
    assert_eq!(gate().await, "released", "released, once");
}

/// The reveal's deadline announcement. The deadline is 20 seconds ahead by the database's
/// clock: put back to it, nothing announced; once passed, announced once.
#[tokio::test]
async fn the_worker_announces_a_reveal_by_the_database_clock_alone() {
    let Some(pool) = pool().await else { return };
    let ended = OffsetDateTime::now_utc() - Duration::hours(1);
    let facts = ever_now_plugin_feedback::BlockFacts {
        block_id: unique("tjblock"),
        seller: unique("tjseller"),
        buyer: unique("tjbuyer"),
        tag: String::new(),
        ended_at: ended,
        counts: true,
        no_weight_reason: None,
    };
    let mut conn = pool.acquire().await.expect("connection");
    ever_now_plugin_feedback::submit(
        &mut conn,
        &facts,
        &ever_now_plugin_feedback::Submission {
            author: facts.buyer.clone(),
            rating: 4,
            comment: "fine".to_owned(),
        },
        ended + Duration::minutes(5),
        &ever_now_plugin_feedback::FeedbackPolicy::defaults(),
    )
    .await
    .expect("the buyer reviewed inside the window");
    let closes: OffsetDateTime = sqlx::query_scalar(
        "UPDATE p_feedback.block SET closes_at = now() + interval '20 seconds'
          WHERE block_id = $1 RETURNING closes_at",
    )
    .bind(&facts.block_id)
    .fetch_one(&pool)
    .await
    .expect("a deadline just ahead");
    let id = claimable(
        &pool,
        ever_now_plugin_feedback::REVEAL_JOB,
        serde_json::json!({ "block": facts.block_id }),
    )
    .await;
    let announced = || async {
        sqlx::query_scalar::<_, bool>(
            "SELECT announced_at IS NOT NULL FROM p_feedback.block WHERE block_id = $1",
        )
        .bind(&facts.block_id)
        .fetch_one(&pool)
        .await
        .expect("the block")
    };

    let report = run(&pool, id).await;
    assert_put_back_to(&pool, id, closes, report).await;
    assert!(!announced().await, "not announced early");

    sqlx::query(
        "UPDATE p_feedback.block SET closes_at = now() - interval '1 second' WHERE block_id = $1",
    )
    .bind(&facts.block_id)
    .execute(&pool)
    .await
    .expect("the deadline has passed");
    make_due(&pool, id).await;
    assert_eq!(run(&pool, id).await.completed, 1);
    assert!(announced().await, "announced, once");
}

/// A round extended three times holds four close jobs — its own and one per extension — and
/// once it has closed, none of them is left waiting. A close job named only the seller, so the
/// three it did not need found the NEXT round open and were put back to its close, and so on for
/// as long as the seller sold. The control is the round after: its own close job, and only that,
/// still waits.
#[tokio::test]
async fn an_extended_round_leaves_no_close_job_behind() {
    let Some(pool) = pool().await else { return };
    let seller = unique("tjext");
    sold(&pool, &seller, &unique("bopen"), false).await;
    let round = open_round(&pool, &seller).await;
    // Inside the quiet period by the database's clock, with the hard cap well past it.
    sqlx::query(
        "UPDATE p_auction.round SET scheduled_close = now() + interval '30 seconds',
                hard_cap = now() + interval '1 hour'
          WHERE id = $1",
    )
    .bind(&round)
    .execute(&pool)
    .await
    .expect("a close inside the quiet period");
    for minor in [7_000, 8_000, 9_000] {
        let lead = bid(&pool, &seller, &unique("bext"), minor).await;
        assert_eq!(lead["outcome"], "leading", "{lead}");
    }
    let jobs: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM ever_now_job WHERE kind = $1 AND payload->>'auction' = $2 ORDER BY id",
    )
    .bind(engine::CLOSE_JOB)
    .bind(&round)
    .fetch_all(&pool)
    .await
    .expect("the round's close jobs");
    assert_eq!(
        jobs.len(),
        4,
        "its own close and one per extension: {jobs:?}"
    );

    sqlx::query(
        "UPDATE p_auction.round SET scheduled_close = now() - interval '1 second' WHERE id = $1",
    )
    .bind(&round)
    .execute(&pool)
    .await
    .expect("the close has passed");
    for id in &jobs {
        make_due(&pool, *id).await;
        let report = run(&pool, *id).await;
        assert_eq!(report.parked, 0, "{report:?}");
    }
    assert_eq!(round_status(&pool, &round).await, "settled");

    let left: Vec<(i64, Option<String>)> = sqlx::query_as(
        "SELECT id, payload->>'auction' FROM ever_now_job
          WHERE kind = $1 AND payload->>'seller' = $2
            AND completed_at IS NULL AND parked_at IS NULL",
    )
    .bind(engine::CLOSE_JOB)
    .bind(&seller)
    .fetch_all(&pool)
    .await
    .expect("waiting close jobs");
    let next = open_round(&pool, &seller).await;
    assert_eq!(
        left.iter()
            .map(|(_, round)| round.clone())
            .collect::<Vec<_>>(),
        vec![Some(next)],
        "only the next round's own close job waits: {left:?}"
    );
}

/// A run whose claim was taken over mid-run commits NOTHING. The worker claims a due close job
/// and blocks on the seller's listing lock, held here; meanwhile its claim is taken over (as
/// `claim_job` does to a claim older than five minutes). Released, the slow run decides the close
/// — and must roll it back, because completing the job is conditional on its claim. The control:
/// the same job, run by a worker that holds its claim, closes the round once. The same holds for a
/// run whose answer is "later": it must not move a job another worker now holds.
#[tokio::test]
async fn a_run_whose_claim_was_taken_over_commits_nothing() {
    let Some(pool) = pool().await else { return };
    for due in [true, false] {
        let seller = unique("tjsteal");
        sold(&pool, &seller, &unique("bopen"), false).await;
        let round = open_round(&pool, &seller).await;
        sqlx::query(
            "UPDATE p_auction.round
                SET scheduled_close = now() + CASE WHEN $2 THEN interval '-1 second'
                                                   ELSE interval '20 seconds' END
              WHERE id = $1",
        )
        .bind(&round)
        .bind(due)
        .execute(&pool)
        .await
        .expect("the close");
        let id = claimable(
            &pool,
            engine::CLOSE_JOB,
            serde_json::json!({ "seller": seller, "auction": round }),
        )
        .await;
        let (_, run_at_before, _, _) = job(&pool, id).await;

        // Hold the listing, so the worker's run stops at its first lock with its claim taken.
        let mut holder = pool.acquire().await.expect("connection");
        let mut held = holder.begin().await.expect("begin");
        sqlx::query("SELECT 1 FROM p_auction.listing WHERE seller = $1 FOR UPDATE")
            .bind(&seller)
            .execute(&mut *held)
            .await
            .expect("hold the listing");
        let holder_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(&mut *held)
            .await
            .expect("the holder's session");
        let worker_pool = pool.clone();
        let slow = tokio::spawn(async move { run(&worker_pool, id).await });
        // Only once Postgres says the worker is waiting on the listing does the takeover happen. By
        // then the worker has claimed the job and read its claim back (`settle` reads it before the
        // run takes any lock). A fixed "claimed, then 300 ms" would not do: on a loaded runner the
        // worker could still be between claiming and reading its claim, read the takeover's stamp
        // as its own, and complete the job it no longer held — a test of that race, not of this
        // rule.
        blocked_by(&pool, holder_pid).await;
        assert!(job(&pool, id).await.3, "the worker claimed the job");
        // The takeover: another worker's claim, a later stamp.
        let stolen: OffsetDateTime = sqlx::query_scalar(
            "UPDATE ever_now_job SET claimed_at = clock_timestamp() WHERE id = $1 RETURNING claimed_at",
        )
        .bind(id)
        .fetch_one(&pool)
        .await
        .expect("take the claim over");
        held.commit().await.expect("release the listing");
        let report = slow.await.expect("the slow run");

        assert_eq!(
            report,
            WorkReport::default(),
            "due={due}: the slow run counts nothing"
        );
        assert_eq!(
            round_status(&pool, &round).await,
            "open",
            "due={due}: nothing committed"
        );
        let (completed, run_at, _, _) = job(&pool, id).await;
        let claim: Option<OffsetDateTime> =
            sqlx::query_scalar("SELECT claimed_at FROM ever_now_job WHERE id = $1")
                .bind(id)
                .fetch_one(&pool)
                .await
                .expect("the claim");
        assert!(
            !completed,
            "due={due}: the job is the takeover's to complete"
        );
        assert_eq!(run_at, run_at_before, "due={due}: the job was not moved");
        assert_eq!(
            claim,
            Some(stolen),
            "due={due}: the takeover's claim stands"
        );

        if due {
            // The control: run by a worker that holds its claim, the job closes the round once.
            sqlx::query("UPDATE ever_now_job SET claimed_at = NULL WHERE id = $1")
                .bind(id)
                .execute(&pool)
                .await
                .expect("the takeover's claim lapses");
            assert_eq!(run(&pool, id).await.completed, 1);
            assert_eq!(round_status(&pool, &round).await, "lapsed");
        }
    }
}

/// The UPDATE that pulls a captured sale's block jobs forward states the partial index's
/// predicate exactly, so the planner can use `ever_now_job_block_capture` rather than reading every
/// unfinished job in the queue — under a GENERIC plan too, the one a prepared statement settles
/// on, where no bound value is known. The control: the same UPDATE with its kinds BOUND, as it was
/// written before, cannot; which is why the statement spells them out.
#[tokio::test]
async fn the_pull_forward_can_use_its_partial_index() {
    let Some(pool) = pool().await else { return };
    let plan = |name: String, signature: &'static str, sql: String, args: &'static str| {
        let pool = pool.clone();
        async move {
            let mut conn = pool.acquire().await.expect("connection");
            let mut tx = conn.begin().await.expect("begin");
            for setting in [
                "SET LOCAL enable_seqscan = off",
                "SET LOCAL plan_cache_mode = force_generic_plan",
            ] {
                sqlx::query(setting)
                    .execute(&mut *tx)
                    .await
                    .expect("a planner setting");
            }
            // Names and arguments are this test's own literals; nothing reaches them from outside.
            sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
                "PREPARE {name}({signature}) AS {sql}"
            )))
            .execute(&mut *tx)
            .await
            .expect("prepare");
            let lines: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                "EXPLAIN EXECUTE {name}({args})"
            )))
            .fetch_all(&mut *tx)
            .await
            .expect("the plan");
            sqlx::raw_sql(sqlx::AssertSqlSafe(format!("DEALLOCATE {name}")))
                .execute(&mut *tx)
                .await
                .expect("deallocate");
            tx.rollback().await.expect("rollback");
            lines.join("\n")
        }
    };
    let suffix = SEQ.fetch_add(1, Ordering::Relaxed);
    let used = plan(
        format!("pull_forward_{}_{suffix}", std::process::id()),
        "text, boolean, boolean",
        ever_now_worker::rail::PULL_BLOCK_JOBS_FORWARD.to_owned(),
        "'cap-x', true, true",
    )
    .await;
    assert!(used.contains("ever_now_job_block_capture"), "{used}");
    let bound = plan(
        format!("pull_forward_bound_{}_{suffix}", std::process::id()),
        "text[], text",
        "UPDATE ever_now_job SET run_at = now()
           WHERE kind = ANY($1) AND payload->>'capture_ref' = $2
             AND completed_at IS NULL AND parked_at IS NULL AND claimed_at IS NULL
             AND run_at > now()"
            .to_owned(),
        "'{slot.started,slot.ended}', 'cap-x'",
    )
    .await;
    assert!(!bound.contains("ever_now_job_block_capture"), "{bound}");
}

/// The checkout's quote — which every real-rail bid passes before it is
/// prepared — judges a round closed by the same clock `place_bid` does, the database's. An API
/// server ten minutes AHEAD, quoting a bid into a round open for ten more minutes by the
/// database's clock, is quoted, not refused as closed; the control: one ten minutes
/// BEHIND, quoting into a round closed a second ago by the database's clock, is refused as closed.
#[tokio::test]
async fn a_quote_judges_a_round_by_the_database_clock_alone() {
    let Some(pool) = pool().await else { return };
    let seller = unique("tjquote");
    sold(&pool, &seller, &unique("bopen"), false).await;
    let round = open_round(&pool, &seller).await;
    let quote = |api_clock: OffsetDateTime| {
        let pool = pool.clone();
        let seller = seller.clone();
        async move {
            let mut conn = pool.acquire().await.expect("connection");
            ever_now_checkout::quote::quote_bid(
                &mut conn,
                &seller,
                Money::from_minor(7_000, Currency::Usd),
                0,
                api_clock,
                &engine::AuctionPolicy::defaults(),
            )
            .await
            .expect("the quote")
        }
    };

    sqlx::query(
        "UPDATE p_auction.round SET scheduled_close = now() + interval '10 minutes',
                hard_cap = now() + interval '1 hour'
          WHERE id = $1",
    )
    .bind(&round)
    .execute(&pool)
    .await
    .expect("open for ten more minutes");
    let ahead = quote(OffsetDateTime::now_utc() + Duration::minutes(10)).await;
    assert!(
        ahead.is_ok(),
        "an API clock ahead refused an open round: {ahead:?}"
    );

    sqlx::query(
        "UPDATE p_auction.round SET scheduled_close = now() - interval '1 second' WHERE id = $1",
    )
    .bind(&round)
    .execute(&pool)
    .await
    .expect("closed a second ago");
    let behind = quote(OffsetDateTime::now_utc() - Duration::minutes(10)).await;
    assert!(
        matches!(&behind, Err(ever_now_checkout::quote::QuoteRefusal::Rejected(reason)) if reason == "the auction has closed"),
        "an API clock behind quoted a closed round: {behind:?}"
    );
}

/// A run that FAILED releases its job for a retry only while it still holds
/// the claim it began with. A slow run whose claim was taken over must not reschedule the job the
/// other worker now holds — that would clear that worker's claim and push its run back. The control:
/// released under its own claim, the job is put back on the ladder.
#[tokio::test]
async fn a_retry_does_not_reschedule_a_job_another_worker_holds() {
    let Some(pool) = pool().await else { return };
    let id = claimable(
        &pool,
        engine::CLOSE_JOB,
        serde_json::json!({ "seller": unique("tjretry"), "auction": unique("round") }),
    )
    .await;
    let mut conn = pool.acquire().await.expect("connection");
    ever_now_db::claim_job_by_id(&mut conn, id)
        .await
        .expect("claim")
        .expect("the job was claimable");
    let mine: Option<OffsetDateTime> =
        sqlx::query_scalar("SELECT claimed_at FROM ever_now_job WHERE id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .expect("my claim");
    let theirs: Option<OffsetDateTime> = sqlx::query_scalar(
        "UPDATE ever_now_job SET claimed_at = clock_timestamp() WHERE id = $1 RETURNING claimed_at",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .expect("take the claim over");
    let (_, run_at, _, _) = job(&pool, id).await;

    let released = ever_now_db::release_job_with_backoff(&mut conn, id, mine, 1, "failed")
        .await
        .expect("release");
    assert_eq!(released, None, "a retry under a lost claim moved nothing");
    let claim: Option<OffsetDateTime> =
        sqlx::query_scalar("SELECT claimed_at FROM ever_now_job WHERE id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .expect("the claim");
    assert_eq!(claim, theirs, "the takeover's claim stands");
    assert_eq!(
        job(&pool, id).await.1,
        run_at,
        "the job was not rescheduled"
    );

    let released = ever_now_db::release_job_with_backoff(&mut conn, id, theirs, 1, "failed")
        .await
        .expect("release");
    assert!(released.is_some(), "released under its own claim");
    let (_, later, _, claimed) = job(&pool, id).await;
    assert!(!claimed, "released");
    assert!(later > run_at, "put back on the ladder: {later:?}");
}

/// The start of a seller's only operator window, three hours ahead.
async fn window_ahead(pool: &PgPool, seller: &str) -> OffsetDateTime {
    let mut conn = pool.acquire().await.expect("connection");
    store::upsert_listing(
        &mut conn,
        seller,
        Duration::hours(1),
        Money::from_minor(6_000, Currency::Usd),
        Duration::ZERO,
        false,
    )
    .await
    .expect("listing");
    drop(conn);
    let start = (OffsetDateTime::now_utc() + Duration::hours(3))
        .replace_second(0)
        .expect("a second")
        .replace_nanosecond(0)
        .expect("a nanosecond");
    sqlx::query(
        "INSERT INTO p_auction.operator_slot
             (seller, start_at, end_at, capacity, pushed_capacity, source)
         VALUES ($1, $2, $3, 1, 1, 'console')",
    )
    .bind(seller)
    .bind(start)
    .bind(start + Duration::hours(1))
    .execute(pool)
    .await
    .expect("a window");
    start
}

/// The `trial.expire` job (spec 040 FR-010): an approval nobody paid. Early, the worker puts the job
/// back to the payment deadline and the window stays held; once the deadline has passed by the
/// database's clock, the application is expired, the window is free, and no money ever moved.
#[tokio::test]
async fn the_worker_runs_an_unpaid_trial_out_and_frees_its_window() {
    use ever_now_plugin_auction::operator::{self, Holder};
    use ever_now_plugin_trials as trials;

    let Some(pool) = pool().await else { return };
    let now = OffsetDateTime::now_utc();
    let handle = unique("tjtrial");
    let start = window_ahead(&pool, &handle).await;
    let seller = trials::Seller {
        handle: handle.clone(),
        workspace_id: None,
    };
    let policy = trials::TrialPolicy::defaults();
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let application = trials::apply(
        &mut tx,
        &trials::NewApplication {
            seller: seller.clone(),
            buyer_account: unique("buyer"),
            work_email: format!("ana@{}.example", unique("acme")),
            answers: trials::Answers {
                what_they_want_to_do: "Port our billing worker.".to_owned(),
                ..trials::Answers::default()
            },
            hours: 4,
            proposed_start: Some(start),
        },
        &policy,
        now,
    )
    .await
    .expect("storage")
    .expect("accepted")
    .application;
    let held = operator::hold_at(&mut tx, &handle, start, Holder::Trial(&application.id), now)
        .await
        .expect("storage")
        .expect("the window is free");
    let approved = trials::approve(
        &mut tx,
        &application,
        &seller,
        trials::Grant {
            start: trials::Start::OperatorSlot {
                at: held.start_at,
                window_end: held.window_end,
            },
            over_time: false,
        },
        trials::DecidedBy::Console,
        &policy,
        now,
    )
    .await
    .expect("approved")
    .application;
    tx.commit().await.expect("commit");
    drop(conn);

    let id = claimable(
        &pool,
        trials::EXPIRE_JOB,
        serde_json::json!({ "application": application.id }),
    )
    .await;
    let pay_by = approved.pay_by.expect("a deadline");
    let report = run(&pool, id).await;
    assert_put_back_to(&pool, id, pay_by, report).await;
    assert_eq!(hold_state(&pool, &application.id).await, "held");

    sqlx::query(
        "UPDATE p_trials.application SET pay_by = now() - interval '1 second' WHERE id = $1",
    )
    .bind(&application.id)
    .execute(&pool)
    .await
    .expect("the deadline passed");
    make_due(&pool, id).await;
    assert_eq!(run(&pool, id).await.completed, 1);
    let status: String =
        sqlx::query_scalar("SELECT status FROM p_trials.application WHERE id = $1")
            .bind(&application.id)
            .fetch_one(&pool)
            .await
            .expect("the application");
    assert_eq!(status, "expired");
    assert_eq!(hold_state(&pool, &application.id).await, "released");
    let topic = format!("seller/{handle}");
    let written: Vec<String> =
        sqlx::query_scalar("SELECT event_type FROM ever_now_outbox WHERE topic = $1 ORDER BY id")
            .bind(&topic)
            .fetch_all(&pool)
            .await
            .expect("the outbox");
    assert_eq!(
        written,
        vec![trials::TRIAL_EXPIRED],
        "the expiry, and not one money event"
    );
}

async fn hold_state(pool: &PgPool, application: &str) -> String {
    sqlx::query_scalar(
        "SELECT state FROM p_auction.operator_hold
          WHERE holder_kind = 'trial' AND holder_id = $1",
    )
    .bind(application)
    .fetch_one(pool)
    .await
    .expect("the hold")
}

// SPDX-License-Identifier: Apache-2.0
//! The rail seam, end to end, against the fake rail.
//!
//! # What these tests are for
//!
//! A `MoneyCommand` booked in the ledger must **reach a payment rail**. If it did not, a buyer
//! displaced from a slot in the capture lane would get a refund that is booked, recorded and
//! mailed about, while their card is credited nothing and `refunds:pending` grows by one full
//! charge that nothing would ever clear.
//!
//! So the load-bearing test in this file is `an_outbid_buyers_refund_reaches_the_rail_and_settles`.
//! Everything else exists to stop that one passing for the wrong reason.
//!
//! # Isolation on a shared database
//!
//! `ever_now_test` is shared — with the other tests in this run and with whatever else is running on
//! this machine — and `refunds:pending` is a **global** account, not a per-buyer one. An absolute
//! balance assertion on it would be measuring everybody's refunds at once, and would pass or fail
//! for somebody else's reasons.
//!
//! Every assertion here is therefore scoped to entries this test created, matched by references
//! built from its own unique keys. That is also why no serialising mutex is needed.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::Arc;

use ever_now_core::{Currency, Money, MoneyCommand, RailOp};
use ever_now_db::{apply as apply_migrations, connect, core_migration_set, rail_calls};
use ever_now_payments_api::{
    IdempotencyKey, PaymentRail, RailError, RailEvent, RailEventKind, RailOutcomes, RailRef,
    RefundRequest,
};
use ever_now_plugin_api::MigrationSet;
use ever_now_plugin_auction::engine::{AuctionPolicy, BidRequest};
use ever_now_plugin_auction::{MANIFEST, MIGRATIONS, service, store};
use ever_now_plugin_host::{MoneyScope, apply};
use ever_now_plugin_payments_fake::FakeRail;
use ever_now_worker::{RailContext, run_one};
use sqlx::{Acquire, PgPool, Row};
use time::{Duration, OffsetDateTime};
use ulid::Ulid;

const USD: Currency = Currency::Usd;
const REFUNDS_PENDING: &str = "refunds:pending";

/// A week-long block puts the listing in the **capture** lane (`Lane::for_duration` splits at 8
/// hours). That is the lane the defect lived in: an outbid leader there is *refunded*, not
/// released, and the refund is the movement that never reached a rail.
const CAPTURE_LANE_BLOCK: Duration = Duration::days(7);

fn usd(minor: i64) -> Money {
    Money::from_minor(minor, USD)
}

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — this file is the only \
             proof that money booked in the ledger actually reaches a payment rail, and skipping \
             it silently is how the defect it covers came back"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 8).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    apply_migrations(
        &pool,
        &MigrationSet {
            schema: "p_auction",
            migrations: MIGRATIONS,
        },
    )
    .await
    .expect("auction migrations");
    Some(pool)
}

fn unique(label: &str) -> String {
    // A clock alone is not unique. Tests in one binary run CONCURRENTLY, so two calls can read
    // the same nanosecond — and then two ids a test believes are distinct are one id, the second
    // insert fails on a key it believed was fresh, and the failure reads as a product defect.
    //
    // 🔴 The counter is a SEPARATE FIELD, not added to the clock. Adding it looked right and is
    // not: a sum is one number two different pairs can reach — a call at tick T with counter 5
    // and a call at tick T+2 with counter 3 render the same string. A concurrency test meets it
    // only by chance (2 in 2000), so it can pass a test written to prove it cannot happen.
    //
    // Rendered side by side the pair is injective, because the counter alone already is: every
    // caller gets its own value from one atomic. The clock is what keeps ids fresh across RUNS;
    // the counter is what keeps them distinct within one.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{label}-{nanos}-{seq}")
}

/// A bidder the rail can be asked about.
///
/// Real account ids, not names: a rail-bound movement whose payer is not an `AccountId` is refused
/// at dispatch, deliberately (see `a_guest_payer_is_refused_rather_than_coerced`), so every test
/// that wants money to *move* has to use one.
fn account() -> String {
    Ulid::new().to_string()
}

/// A rail of this test's own, named after it.
///
/// Not the default `fake`: every `FakeRail` mints handles from 1 (`fake_cap_1`, `fake_ref_1`, …),
/// so two instances sharing one database also share a handle namespace — and a rail answer is
/// attributed back to its movement by `(rail, handle)`. Two tests both on `fake` make that
/// ambiguous, and `by_rail_ref` refuses an ambiguous handle rather than guessing. Naming the
/// rails apart is what makes parallel tests on a shared database honest.
fn test_rail(stem: &str) -> Arc<FakeRail> {
    let name = ever_now_core::Rail::new(format!("fake-{stem}")).expect("a valid rail key");
    Arc::new(FakeRail::named(name))
}

/// The scope a test books under: its own rail, so every entry names the rail that moved it.
fn scope_for(rail: &Arc<FakeRail>) -> MoneyScope {
    MoneyScope::from_parts(None, Some(rail.rail().as_str())).expect("a valid rail key")
}

fn rail_context(rail: &Arc<FakeRail>) -> RailContext {
    RailContext {
        rail: Arc::clone(rail) as Arc<dyn PaymentRail>,
        outcomes: vec![Arc::clone(rail) as Arc<dyn RailOutcomes>],
        // The dispatcher is the subject here; no checkout row is involved.
        checkout: None,
    }
}

async fn apply_money(pool: &PgPool, scope: &MoneyScope, command: MoneyCommand) {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let effects = ever_now_plugin_api::Effects::none().money(command);
    apply(&mut tx, MANIFEST.id, MANIFEST.capabilities, scope, &effects)
        .await
        .expect("apply money");
    tx.commit().await.expect("commit money");
}

async fn list_seller(pool: &PgPool, seller: &str, floor_minor: i64) {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    store::upsert_listing(
        &mut tx,
        seller,
        CAPTURE_LANE_BLOCK,
        usd(floor_minor),
        Duration::ZERO,
        false,
    )
    .await
    .expect("listing");
    tx.commit().await.expect("commit");
}

/// One bid, exactly as the API runs it: decide and persist in the plugin, apply the effects in the
/// host, commit once. The rail dispatch is enqueued inside that same commit.
async fn bid_and_apply(
    pool: &PgPool,
    scope: &MoneyScope,
    seller: &str,
    bidder: &str,
    minor: i64,
    key: &str,
) -> serde_json::Value {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let placed = service::place_bid(
        &mut tx,
        seller,
        &BidRequest {
            bidder: bidder.to_owned(),
            amount: usd(minor),
            idempotency_key: key.to_owned(),
            rail_hold: None,
            buyer_fee: None,
        },
        OffsetDateTime::now_utc(),
        &AuctionPolicy::defaults(),
    )
    .await
    .expect("place_bid");
    apply(
        &mut tx,
        MANIFEST.id,
        MANIFEST.capabilities,
        scope,
        &placed.effects,
    )
    .await
    .expect("apply the bid's effects");
    tx.commit().await.expect("commit");
    placed.response
}

/// The `money.rail` jobs this test queued, as `(id, op, movement_key)`, oldest first.
///
/// Matched on the test's own key stem rather than on the seller: a movement key is built from the
/// ledger reference, which is built from the **caller's idempotency key** — the seller's name never
/// appears in it. Filtering on the stem is also what keeps this honest on a shared database, where
/// every other test's dispatches are in the same table.
async fn rail_jobs(pool: &PgPool, stem: &str) -> Vec<(i64, String, String)> {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "SELECT id, payload->>'op' AS op, payload->>'movement_key' AS movement_key
           FROM ever_now_job
          WHERE kind = 'money.rail' AND payload->>'movement_key' LIKE $1
          ORDER BY id",
    )
    .bind(format!("%{stem}%"))
    .fetch_all(&mut *conn)
    .await
    .expect("rail job query")
    .iter()
    .map(|row| {
        (
            row.try_get("id").expect("id"),
            row.try_get::<String, _>("op").expect("op"),
            row.try_get::<String, _>("movement_key").expect("key"),
        )
    })
    .collect()
}

/// Runs **only this test's** rail jobs, in queue order, and aggregates what happened to them.
///
/// Deliberately not `work_once`: that drains the whole queue, and on a shared database it would
/// execute every other test's movements against *this* test's `FakeRail`. The first run of this
/// suite did exactly that — a capture executed on one test's rail and its refund on another's, so
/// the refund answered `unknown capture` and every money assertion was measuring the wrong rail.
///
/// `run_one` puts the job through the same claim rules and the same complete/release/park policy
/// the loop uses, so this is the real path and not a test-only imitation of it.
async fn run_my_jobs(
    pool: &PgPool,
    rail: &Arc<FakeRail>,
    stem: &str,
) -> ever_now_worker::WorkReport {
    let mut total = ever_now_worker::WorkReport::default();
    for (id, _, _) in rail_jobs(pool, stem).await {
        let report = run_one(pool, &scope_for(rail), &rail_context(rail), id)
            .await
            .expect("run one job");
        total.completed += report.completed;
        total.released += report.released;
        total.parked += report.parked;
    }
    total
}

/// Sums one account across **only** the ledger entries whose reference matches one of `patterns`.
///
/// The scoping is what makes an assertion about a global account honest on a shared database.
async fn scoped_balance(pool: &PgPool, account_key: &str, patterns: &[String]) -> i64 {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "SELECT COALESCE(SUM(p.amount_minor), 0)::bigint AS total
           FROM ledger_posting p
           JOIN ledger_account a ON a.id = p.account_id
           JOIN ledger_entry   e ON e.id = p.entry_id
          WHERE a.key = $1 AND e.reference LIKE ANY($2)",
    )
    .bind(account_key)
    .bind(patterns)
    .fetch_one(&mut *conn)
    .await
    .expect("scoped balance query")
    .try_get("total")
    .expect("total column")
}

async fn ledger_balance(pool: &PgPool, account_key: &str) -> i64 {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "SELECT COALESCE(SUM(p.amount_minor), 0)::bigint AS total
           FROM ledger_posting p JOIN ledger_account a ON a.id = p.account_id
          WHERE a.key = $1",
    )
    .bind(account_key)
    .fetch_one(&mut *conn)
    .await
    .expect("balance query")
    .try_get("total")
    .expect("total column")
}

async fn call_row(pool: &PgPool, movement_key: &str) -> ever_now_db::RailCallRow {
    let mut conn = pool.acquire().await.expect("connection");
    rail_calls::find(&mut conn, movement_key)
        .await
        .expect("rail call query")
        .unwrap_or_else(|| panic!("no ever_now_rail_call row for `{movement_key}`"))
}

/// The ledger ULID a queued dispatch carries — the key it will send to the rail.
///
/// Read from the job rather than from `ever_now_rail_call` for the one case that matters: a movement
/// that has not been dispatched yet has no rail-call row, and staging a crash requires knowing the
/// key *before* the first attempt.
async fn job_entry_ulid(pool: &PgPool, id: i64) -> String {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query("SELECT payload->>'entry_ulid' AS ulid FROM ever_now_job WHERE id = $1")
        .bind(id)
        .fetch_one(&mut *conn)
        .await
        .expect("job query")
        .try_get("ulid")
        .expect("ulid column")
}

async fn job_is_parked(pool: &PgPool, id: i64) -> bool {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query("SELECT parked_at IS NOT NULL AS parked FROM ever_now_job WHERE id = $1")
        .bind(id)
        .fetch_one(&mut *conn)
        .await
        .expect("parked query")
        .try_get("parked")
        .expect("parked column")
}

/// Re-presents one ambiguous exhausted movement and proves inspection changes neither money nor
/// provider-attempt count.
async fn assert_ambiguous_replay_is_non_mutating(
    pool: &PgPool,
    rail: &Arc<FakeRail>,
    job_id: i64,
    movement: &str,
    stem: &str,
    buyer: &str,
    seller: &str,
) {
    let watched = [
        "rail:funds".to_owned(),
        format!("payable:{buyer}"),
        format!("seller:{seller}"),
        "fees:ever_now:buyer".to_owned(),
        "fees:ever_now:seller".to_owned(),
    ];
    let patterns = [format!("%{stem}%")];
    let mut before = Vec::new();
    for account in &watched {
        before.push(scoped_balance(pool, account, &patterns).await);
    }
    sqlx::query(
        "UPDATE ever_now_job
            SET parked_at = NULL, claimed_at = NULL, run_at = NULL
          WHERE id = $1",
    )
    .bind(job_id)
    .execute(pool)
    .await
    .expect("represent ambiguous parked job");
    let replay = run_one(pool, &scope_for(rail), &rail_context(rail), job_id)
        .await
        .expect("ambiguous replay");
    assert_eq!((replay.completed, replay.parked), (0, 1), "{replay:?}");
    assert_eq!(
        call_row(pool, movement).await.attempts,
        ever_now_worker::rail::MAX_ATTEMPTS,
        "inspection of terminal ambiguous work is not another provider attempt"
    );
    for (account, expected) in watched.iter().zip(before) {
        assert_eq!(
            scoped_balance(pool, account, &patterns).await,
            expected,
            "ambiguous exhausted work must not be compensated automatically: `{account}`"
        );
    }
}

/// One outbid in the capture lane, set up end to end.
struct Outbid {
    /// The shared key stem every movement in this scenario is findable by.
    stem: String,
    /// The bidder who led and was then displaced — the one owed a refund.
    displaced: String,
    /// The displaced leader's own caller key, which their capture's reference is built from.
    displaced_key: String,
}

/// Sets up a capture-lane auction with a standing leader, then displaces them.
///
/// Every caller key shares one stem so that `rail_jobs` and the ledger assertions can find exactly
/// this scenario's movements on a database shared with every other test in the run.
async fn outbid_in_capture_lane(
    pool: &PgPool,
    rail: &Arc<FakeRail>,
    stem: &str,
    leader_minor: i64,
    displacing_minor: i64,
) -> Outbid {
    let scope = scope_for(rail);
    let seller = unique("seller");
    list_seller(pool, &seller, 6_000).await;

    // The first bid at the floor is a buy-now: it wins outright and opens the next round, which is
    // the round the following two bids contest.
    let won = bid_and_apply(
        pool,
        &scope,
        &seller,
        &account(),
        6_000,
        &format!("{stem}-open"),
    )
    .await;
    assert_eq!(won["outcome"], "won", "the opener must win outright: {won}");

    let displaced = account();
    let displaced_key = format!("{stem}-lead");
    let led = bid_and_apply(
        pool,
        &scope,
        &seller,
        &displaced,
        leader_minor,
        &displaced_key,
    )
    .await;
    assert_eq!(led["outcome"], "leading", "{led}");

    let winner = bid_and_apply(
        pool,
        &scope,
        &seller,
        &account(),
        displacing_minor,
        &format!("{stem}-win"),
    )
    .await;
    assert_eq!(winner["outcome"], "leading", "{winner}");

    Outbid {
        stem: stem.to_owned(),
        displaced,
        displaced_key,
    }
}

// ─────────────────────────────────────────────────────────────────────────────
//  1. Classification — the compile-time half, asserted as behaviour.
// ─────────────────────────────────────────────────────────────────────────────

/// Every money command that owes a rail call says so, and the four that do not say **why**.
///
/// This is a unit assertion on purpose: the classification lives in `ever-now-core` precisely so
/// that forgetting a variant is a compile error, and this pins the mapping the payment contract's
/// own lifecycle table states.
#[test]
fn every_money_command_declares_whether_it_owes_a_rail_call() {
    let money = usd(1_000);
    let cases = [
        (
            MoneyCommand::Hold {
                payer: "p".into(),
                amount: money,
                idempotency_key: "k".into(),
                rail_hold: None,
            },
            RailOp::Authorize,
        ),
        (
            MoneyCommand::ReleaseHold {
                hold_id: "h".into(),
                payer: "p".into(),
                amount: money,
            },
            RailOp::Release,
        ),
        (
            MoneyCommand::Capture {
                hold_id: None,
                payer: "p".into(),
                amount: money,
                idempotency_key: "k".into(),
                rail_ref: None,
            },
            RailOp::Capture,
        ),
        (
            MoneyCommand::Refund {
                capture_id: "c".into(),
                payer: "p".into(),
                amount: money,
                idempotency_key: "k".into(),
            },
            RailOp::Refund,
        ),
        (
            MoneyCommand::Transfer {
                payee: "s".into(),
                amount: money,
                source_capture: "c".into(),
                idempotency_key: "k".into(),
            },
            RailOp::Transfer,
        ),
        (
            MoneyCommand::Payout {
                payee: "s".into(),
                amount: money,
                idempotency_key: "k".into(),
            },
            RailOp::Payout,
        ),
    ];
    for (command, expected) in cases {
        assert_eq!(
            command.rail_op(),
            expected,
            "{command:?} must be classified {expected:?} — the payment contract's lifecycle table \
             says so, and the dispatcher trusts this function completely"
        );
        assert!(command.rail_op().is_rail_bound());
    }

    // The control: the three that move no money at a rail must say so, and must carry a reason.
    // A bare "no" is what lets "nobody wrote the arm" hide inside "this one is bookkeeping".
    for command in [
        MoneyCommand::Settle {
            capture_id: "c".into(),
            payer: "p".into(),
            payee: "s".into(),
            bid: money,
            charged: money,
            idempotency_key: "k".into(),
        },
        MoneyCommand::RefundSettled {
            refund_id: "r".into(),
            amount: money,
            idempotency_key: "k".into(),
        },
        MoneyCommand::RefundFailed {
            refund_id: "r".into(),
            amount: money,
            payer: "p".into(),
            idempotency_key: "k".into(),
        },
    ] {
        match command.rail_op() {
            RailOp::NoneBecause(reason) => assert!(
                reason.len() > 10,
                "`{command:?}` must explain why it owes no rail call, got `{reason}`"
            ),
            other => panic!("`{command:?}` must owe no rail call, got {other:?}"),
        }
        assert!(!command.rail_op().is_rail_bound());
    }
}

// ─────────────────────────────────────────────────────────────────────────────
//  2. The happy path — the control for everything below.
// ─────────────────────────────────────────────────────────────────────────────

/// A capture reaches the rail, and the settle beside it in the same effect set does not.
///
/// The control is the second half: if the dispatcher enqueued a job for *every* money command, the
/// refund tests below would pass while the classification was meaningless.
#[tokio::test]
async fn a_capture_is_dispatched_and_the_settle_beside_it_is_not() {
    let Some(pool) = pool().await else { return };
    let stem = unique("t");
    let rail = test_rail(&stem);
    let seller = unique("seller");
    let buyer = account();
    list_seller(&pool, &seller, 6_000).await;

    // A buy-now emits Capture (rail-bound) AND Settle (pure ledger allocation) in one effect set.
    let won = bid_and_apply(&pool, &scope_for(&rail), &seller, &buyer, 6_000, &stem).await;
    assert_eq!(won["outcome"], "won", "{won}");

    let jobs = rail_jobs(&pool, &stem).await;
    assert_eq!(
        jobs.len(),
        1,
        "exactly one rail job: the capture. The settle allocates money that already arrived — a \
         job for it would ask the rail to move the same money twice. Got {jobs:?}"
    );
    assert_eq!(jobs[0].1, "capture");
    assert!(
        jobs[0].2.starts_with("money.captured|auction:"),
        "the movement key must carry the entry kind AND the plugin: {}",
        jobs[0].2
    );

    let report = run_my_jobs(&pool, &rail, &stem).await;
    assert_eq!(
        (report.completed, report.parked),
        (1, 0),
        "the capture must complete: {report:?}"
    );

    let row = call_row(&pool, &jobs[0].2).await;
    assert_eq!(row.state, ever_now_db::STATE_SUCCEEDED, "{row:?}");
    assert_eq!(
        row.rail,
        rail.rail().as_str(),
        "the movement must record the rail it was actually sent to, not the one configured \
         somewhere else"
    );
    assert!(
        row.rail_ref
            .as_deref()
            .is_some_and(|r| r.starts_with("fake_cap_")),
        "the rail's own handle for the capture must be recorded: {row:?}"
    );
    // The key sent to the rail is the entry's ULID, namespaced by rail — never the caller's
    // reference, which is opaque data belonging to whoever chose it.
    assert!(
        !row.entry_ulid.is_empty() && !row.entry_ulid.contains("bid:"),
        "the rail-facing key must be the ledger ULID, not the caller's reference: {row:?}"
    );
}

/// A capture that names a hold may never degrade into an outright charge.
///
/// A succeeded prerequisite row without a rail handle is corrupt/incomplete. Turning its missing
/// handle into `None` asks `PaymentRail::capture` to charge the payer outright, silently changing
/// the requested money operation instead of stopping it.
#[tokio::test]
async fn a_capture_from_hold_with_no_provider_handle_is_parked_before_the_rail() {
    let Some(pool) = pool().await else { return };
    let stem = unique("t");
    let rail = test_rail(&stem);
    let payer = account();
    let hold_key = format!("{stem}-hold");
    let capture_key = format!("{stem}-capture");

    apply_money(
        &pool,
        &scope_for(&rail),
        MoneyCommand::Hold {
            payer: payer.clone(),
            amount: usd(5_000),
            idempotency_key: hold_key.clone(),
            rail_hold: None,
        },
    )
    .await;
    let hold_job = rail_jobs(&pool, &stem).await[0].clone();
    let first = run_one(&pool, &scope_for(&rail), &rail_context(&rail), hold_job.0)
        .await
        .expect("hold pass");
    assert_eq!((first.completed, first.parked), (1, 0), "{first:?}");

    // Corrupt only the prerequisite handle, retaining a succeeded row. This is the precise shape
    // that must not become `CaptureRequest { hold: None }`.
    sqlx::query("UPDATE ever_now_rail_call SET rail_ref = NULL WHERE movement_key = $1")
        .bind(&hold_job.2)
        .execute(&pool)
        .await
        .expect("remove prerequisite handle");

    let watched = [
        "rail:funds".to_owned(),
        format!("payable:{payer}"),
        format!("holds:pending:{payer}"),
        "holds:counterparty".to_owned(),
    ];
    let patterns = [format!("%{stem}%")];
    let mut before_capture = Vec::new();
    for account in &watched {
        before_capture.push(scoped_balance(&pool, account, &patterns).await);
    }

    apply_money(
        &pool,
        &scope_for(&rail),
        MoneyCommand::Capture {
            hold_id: Some(hold_key),
            payer,
            amount: usd(5_000),
            idempotency_key: capture_key,
            rail_ref: None,
        },
    )
    .await;
    let capture_job = rail_jobs(&pool, &stem)
        .await
        .into_iter()
        .find(|(_, op, _)| op == "capture")
        .expect("capture job");
    let report = run_one(
        &pool,
        &scope_for(&rail),
        &rail_context(&rail),
        capture_job.0,
    )
    .await
    .expect("capture pass");
    assert_eq!(
        (report.completed, report.parked),
        (0, 1),
        "a named hold with no provider handle must stop before the provider; it must not become an \
         outright charge: {report:?}"
    );
    let mut conn = pool.acquire().await.expect("connection");
    assert!(
        rail_calls::find(&mut conn, &capture_job.2)
            .await
            .expect("capture call lookup")
            .is_none(),
        "the capture must be parked before an in-flight provider call is recorded"
    );
    drop(conn);
    for (account, expected) in watched.iter().zip(before_capture) {
        assert_eq!(
            scoped_balance(&pool, account, &patterns).await,
            expected,
            "a capture refused before the provider must reverse its optimistic entry exactly: \
             `{account}`"
        );
    }
}

/// A prerequisite handle stays bound to the rail that minted it.
///
/// Re-labelling a stored handle with the current worker's rail makes an opaque object from rail A
/// look valid on rail B. The dependent movement must stop before either provider is called.
#[tokio::test]
async fn a_cross_rail_prerequisite_is_refused_instead_of_relabelled() {
    let Some(pool) = pool().await else { return };
    let stem = unique("t");
    let rail = test_rail(&stem);
    let payer = account();
    let hold_key = format!("{stem}-hold");

    apply_money(
        &pool,
        &scope_for(&rail),
        MoneyCommand::Hold {
            payer: payer.clone(),
            amount: usd(5_000),
            idempotency_key: hold_key.clone(),
            rail_hold: None,
        },
    )
    .await;
    let hold_job = rail_jobs(&pool, &stem).await[0].clone();
    let first = run_one(&pool, &scope_for(&rail), &rail_context(&rail), hold_job.0)
        .await
        .expect("hold pass");
    assert_eq!((first.completed, first.parked), (1, 0), "{first:?}");

    sqlx::query("UPDATE ever_now_rail_call SET rail = 'fake-other' WHERE movement_key = $1")
        .bind(&hold_job.2)
        .execute(&pool)
        .await
        .expect("move fixture handle to another rail");

    let watched = [
        "rail:funds".to_owned(),
        format!("payable:{payer}"),
        format!("holds:pending:{payer}"),
        "holds:counterparty".to_owned(),
    ];
    let patterns = [format!("%{stem}%")];
    let mut before_capture = Vec::new();
    for account in &watched {
        before_capture.push(scoped_balance(&pool, account, &patterns).await);
    }

    apply_money(
        &pool,
        &scope_for(&rail),
        MoneyCommand::Capture {
            hold_id: Some(hold_key),
            payer,
            amount: usd(5_000),
            idempotency_key: format!("{stem}-capture"),
            rail_ref: None,
        },
    )
    .await;
    let capture_job = rail_jobs(&pool, &stem)
        .await
        .into_iter()
        .find(|(_, op, _)| op == "capture")
        .expect("capture job");
    let report = run_one(
        &pool,
        &scope_for(&rail),
        &rail_context(&rail),
        capture_job.0,
    )
    .await
    .expect("capture pass");
    assert_eq!(
        (report.completed, report.parked),
        (0, 1),
        "a provider handle from another rail must stop before dispatch: {report:?}"
    );
    let mut conn = pool.acquire().await.expect("connection");
    assert!(
        rail_calls::find(&mut conn, &capture_job.2)
            .await
            .expect("capture call lookup")
            .is_none(),
        "the dependent capture must never be recorded in-flight on the wrong rail"
    );
    drop(conn);
    for (account, expected) in watched.iter().zip(before_capture) {
        assert_eq!(
            scoped_balance(&pool, account, &patterns).await,
            expected,
            "a cross-rail prerequisite refusal occurs before any provider call and must reverse \
             the optimistic capture exactly: `{account}`"
        );
    }
}

// ─────────────────────────────────────────────────────────────────────────────
//  3. THE test. The defect this whole slice exists to close.
// ─────────────────────────────────────────────────────────────────────────────

/// An outbid buyer's refund reaches the rail, resolves, and discharges `refunds:pending`.
///
/// Before the rail seam this refund was booked in the ledger, recorded on the slot and mailed
/// about, and the buyer's card was credited nothing. `refunds:pending` carried one full charge for
/// ever. This asserts the whole chain: apply enqueues, the worker dispatches, the rail answers, the
/// asynchronous fact comes back, and the ledger's obligation nets to **zero**.
#[tokio::test]
async fn an_outbid_buyers_refund_reaches_the_rail_and_settles() {
    let Some(pool) = pool().await else { return };
    let stem = unique("t");
    let rail = test_rail(&stem);
    // $70 leading, displaced by $80. Charged $73.50 — a plain amount, so the fake's failure hooks
    // (which key off the trailing three digits) stay out of this test entirely.
    let outbid = outbid_in_capture_lane(&pool, &rail, &stem, 7_000, 8_000).await;

    let jobs = rail_jobs(&pool, &outbid.stem).await;
    let refunds: Vec<_> = jobs.iter().filter(|(_, op, _)| op == "refund").collect();
    assert_eq!(
        refunds.len(),
        1,
        "the displaced leader's refund must be dispatched, not only booked. Got {jobs:?}"
    );
    let refund_movement = refunds[0].2.clone();

    // One pass runs the capture first (it is ahead in the queue) and then the refund, which
    // resolves the capture's rail reference through `ever_now_rail_call`.
    let report = run_my_jobs(&pool, &rail, &outbid.stem).await;
    assert_eq!(
        report.parked, 0,
        "nothing may park on the happy path: {report:?}"
    );

    let refund_row = call_row(&pool, &refund_movement).await;
    assert_eq!(
        refund_row.state,
        ever_now_db::STATE_SUCCEEDED,
        "the refund must have reached the rail: {refund_row:?}"
    );
    let rail_ref = refund_row.rail_ref.clone().expect("a refund reference");

    // The refund is COMMITTED, not completed: the fake answers `Pending` and queues the settlement
    // as a webhook would. Until it is drained the obligation is still Ever Now's, and the ledger says so.
    let committed = format!("%{}%", outbid.displaced_key);
    let settled = format!("%{}", refund_row.entry_ulid);
    assert_eq!(
        scoped_balance(&pool, REFUNDS_PENDING, std::slice::from_ref(&committed)).await,
        -7_350,
        "a committed refund must stand as a liability until the rail confirms it landed"
    );

    // Drain the rail's facts — the fake's stand-in for a webhook endpoint.
    let events = rail.pending().await;
    assert!(
        !events.is_empty(),
        "the fake must have queued a settlement fact for the refund it accepted"
    );
    let resolved =
        ever_now_worker::rail::resolve_events(&pool, &scope_for(&rail), rail.rail(), events).await;
    assert!(
        resolved >= 1,
        "the settlement fact must resolve into a ledger command"
    );

    assert_eq!(
        scoped_balance(&pool, REFUNDS_PENDING, &[committed, settled]).await,
        0,
        "THE assertion: once the rail confirms the refund landed, `refunds:pending` for this \
         movement must net to ZERO. A non-zero balance here is the original defect — the buyer's \
         money booked as returned and never actually sent."
    );

    // And the money genuinely moved at the rail, under a reference the rail minted.
    assert!(
        rail_ref.starts_with("fake_ref_"),
        "the refund must carry the rail's own handle, not one Ever Now invented: {rail_ref}"
    );
    assert!(
        ledger_balance(&pool, &format!("payable:{}", outbid.displaced)).await <= 0,
        "the displaced buyer must not be left owing anything"
    );
}

// ─────────────────────────────────────────────────────────────────────────────
//  4. Failure modes.
// ─────────────────────────────────────────────────────────────────────────────

/// A capture the rail rejects unwinds the exact entries it was supposed to fund.
///
/// Capture and Settle are booked together before the provider call. If the provider then says no,
/// leaving either entry in force invents money: `rail:funds`, the seller entitlement and Ever Now's
/// fees all describe funds that never arrived. The policy mutation between booking and dispatch
/// is the adversarial control — a compensation recomputed from the *current* fee rates will differ
/// from the immutable settle it is meant to reverse.
#[tokio::test]
async fn a_declined_capture_exactly_reverses_its_capture_and_settle_after_fee_policy_changes() {
    let Some(pool) = pool().await else { return };
    let stem = unique("t");
    let rail = test_rail(&stem);
    let payer = account();
    let seller = account();
    let capture_key = format!("{stem}-capture");
    let settle_key = format!("{stem}-settle");

    // 9,522 + D115's rounded-up Starter 5% buyer fee (477) = 9,999. The fake rail declines
    // captures ending in 999, after the entries below have committed.
    let bid = usd(9_522);
    let charged = usd(9_999);
    let watched = [
        "rail:funds".to_owned(),
        format!("payable:{payer}"),
        format!("seller:{seller}"),
        "fees:ever_now:buyer".to_owned(),
        "fees:ever_now:seller".to_owned(),
    ];
    let patterns = [format!("%{stem}%")];
    let mut before = Vec::new();
    for account in &watched {
        before.push(scoped_balance(&pool, account, &patterns).await);
    }

    let effects = ever_now_plugin_api::Effects::none()
        .money(MoneyCommand::Capture {
            hold_id: None,
            payer: payer.clone(),
            amount: charged,
            idempotency_key: capture_key.clone(),
            rail_ref: None,
        })
        .money(MoneyCommand::Settle {
            capture_id: capture_key,
            payer,
            payee: seller,
            bid,
            charged,
            idempotency_key: settle_key,
        });
    let booked_scope = scope_for(&rail);
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    apply(
        &mut tx,
        MANIFEST.id,
        MANIFEST.capabilities,
        &booked_scope,
        &effects,
    )
    .await
    .expect("book capture and settle");
    tx.commit().await.expect("commit the sale");

    let jobs = rail_jobs(&pool, &stem).await;
    assert_eq!(jobs.len(), 1, "only Capture is rail-bound: {jobs:?}");
    assert_eq!(jobs[0].1, "capture");

    let mut changed_scope = booked_scope;
    changed_scope.fees.buyer = ever_now_core::FeeBand {
        threshold_minor: 0,
        starter_bps: 1_900,
        pro_bps: 1_900,
    };
    changed_scope.fees.seller = ever_now_core::FeeBand {
        threshold_minor: 0,
        starter_bps: 2_300,
        pro_bps: 2_300,
    };
    let report = run_one(&pool, &changed_scope, &rail_context(&rail), jobs[0].0)
        .await
        .expect("run declined capture");
    assert_eq!(report.parked, 1, "a decline remains visible to an operator");

    for (account, expected) in watched.iter().zip(before) {
        assert_eq!(
            scoped_balance(&pool, account, &patterns).await,
            expected,
            "terminal capture compensation must exactly restore `{account}` even though the fee \
             policy changed after booking"
        );
    }

    let reversal_count: i64 = sqlx::query(
        "SELECT COUNT(*)::bigint AS total
           FROM ledger_entry
          WHERE kind IN ('money.capture_reversed', 'money.settle_reversed')
            AND reference LIKE $1",
    )
    .bind(format!("%{stem}%"))
    .fetch_one(&pool)
    .await
    .expect("reversal count")
    .try_get("total")
    .expect("total column");
    assert_eq!(
        reversal_count, 2,
        "one immutable capture and its one adjacent settle need one append-only reversal each"
    );
}

/// A definitive provider refusal stays terminal even when its exact ledger repair cannot commit.
///
/// Compensation failure needs an operator, but it must never erase the answer already received
/// from the provider. If the rail-call row rolls back to `in_flight`, re-presenting the parked job
/// calls the provider again and turns a ledger-repair incident into a duplicate-money incident.
#[tokio::test]
async fn a_compensation_failure_cannot_erase_a_terminal_provider_refusal() {
    let Some(pool) = pool().await else { return };
    let stem = unique("t");
    let rail = test_rail(&stem);
    let payer = account();

    // The fake rail declines an authorization whose amount ends in 999.
    apply_money(
        &pool,
        &scope_for(&rail),
        MoneyCommand::Hold {
            payer,
            amount: usd(4_999),
            idempotency_key: format!("{stem}-hold"),
            rail_hold: None,
        },
    )
    .await;
    let jobs = rail_jobs(&pool, &stem).await;
    assert_eq!(jobs.len(), 1, "one authorization job: {jobs:?}");
    let (job_id, _, movement) = &jobs[0];

    // Model a damaged compensation identity after booking but before dispatch. The provider call
    // is still valid and answers definitively; only the append-only ledger repair must fail.
    sqlx::query(
        "UPDATE ever_now_job
            SET payload = jsonb_set(
                payload,
                '{compensation_entries,0,source_kind}',
                to_jsonb('money.not_the_booked_entry'::text),
                false
            )
          WHERE id = $1",
    )
    .bind(job_id)
    .execute(&pool)
    .await
    .expect("damage the compensation identity");

    let first = run_one(&pool, &scope_for(&rail), &rail_context(&rail), *job_id)
        .await
        .expect("run declined authorization");
    assert_eq!((first.completed, first.parked), (0, 1), "{first:?}");

    let terminal = call_row(&pool, movement).await;
    assert_eq!(
        terminal.state,
        ever_now_db::STATE_DECLINED,
        "the provider's terminal answer must commit even when compensation needs manual repair: \
         {terminal:?}"
    );
    assert_eq!(terminal.attempts, 1);
    assert!(
        terminal
            .last_error
            .as_deref()
            .is_some_and(|error| error.contains("could not be compensated exactly")),
        "the durable terminal row must tell the operator why money still needs repair: {terminal:?}"
    );

    // Re-presenting the parked job is an inspection, never another provider attempt.
    sqlx::query(
        "UPDATE ever_now_job
            SET parked_at = NULL, claimed_at = NULL, run_at = NULL
          WHERE id = $1",
    )
    .bind(job_id)
    .execute(&pool)
    .await
    .expect("represent compensation incident");
    let replay = run_one(&pool, &scope_for(&rail), &rail_context(&rail), *job_id)
        .await
        .expect("inspect compensation incident");
    assert_eq!((replay.completed, replay.parked), (0, 1), "{replay:?}");
    assert_eq!(
        call_row(&pool, movement).await.attempts,
        1,
        "a durable terminal answer prevents a second provider call"
    );
}

/// A refund the rail **rejects** restores the buyer's balance and is not mistaken for success.
///
/// A rejected refund is a *successful call in a terminal state*, never a `RailError`: treating it
/// as an error would retry against an instrument that will refuse for ever while the ledger went
/// on claiming the buyer had been repaid.
#[tokio::test]
async fn a_refund_the_rail_rejects_restores_the_buyers_balance() {
    let Some(pool) = pool().await else { return };
    let stem = unique("t");
    let rail = test_rail(&stem);
    // $85.69 bid + 5% = $89.98 charged. The fake fails any refund whose amount ends 998.
    let outbid = outbid_in_capture_lane(&pool, &rail, &stem, 8_569, 9_069).await;

    let jobs = rail_jobs(&pool, &outbid.stem).await;
    let refund_movement = jobs
        .iter()
        .find(|(_, op, _)| op == "refund")
        .expect("a refund job")
        .2
        .clone();

    let report = run_my_jobs(&pool, &rail, &outbid.stem).await;
    assert_eq!(
        report.parked, 0,
        "a REJECTED refund is a successful call, not a failure — nothing may park: {report:?}"
    );

    let row = call_row(&pool, &refund_movement).await;
    assert_eq!(
        row.state,
        ever_now_db::STATE_SUCCEEDED,
        "the call succeeded; the rail's answer was `no`. Marking it failed would retry it for \
         ever: {row:?}"
    );

    // The obligation is restored to the buyer, not left sitting in `refunds:pending` pretending to
    // be on its way.
    let committed = format!("%{}%", outbid.displaced_key);
    let resolution = format!("%{}", row.entry_ulid);
    assert_eq!(
        scoped_balance(&pool, REFUNDS_PENDING, &[committed, resolution]).await,
        0,
        "a failed refund must clear `refunds:pending` — the money is Ever Now's obligation again, and \
         leaving it 'pending' says it is still on its way to the buyer"
    );
    assert_eq!(
        ledger_balance(&pool, &format!("payable:{}", outbid.displaced)).await,
        -8_998,
        "the buyer is owed their money again: the rail could not return it"
    );
}

/// One refund has exactly one terminal outcome even when contradictory facts are delivered.
///
/// `RefundSettled` and `RefundFailed` intentionally map to different ledger kinds, so ledger
/// idempotency alone cannot make them mutually exclusive. Without a single-winner claim on the
/// originating rail movement, both post and debit `refunds:pending` twice.
#[tokio::test]
async fn contradictory_refund_facts_have_exactly_one_winner() {
    let Some(pool) = pool().await else { return };
    let stem = unique("t");
    let rail = test_rail(&stem);
    let outbid = outbid_in_capture_lane(&pool, &rail, &stem, 7_000, 8_000).await;

    let jobs = rail_jobs(&pool, &outbid.stem).await;
    let (_, _, refund_movement) = jobs
        .iter()
        .find(|(_, op, _)| op == "refund")
        .expect("a refund job")
        .clone();
    let report = run_my_jobs(&pool, &rail, &outbid.stem).await;
    assert_eq!(report.parked, 0, "{report:?}");

    let mut events = rail.pending().await;
    let settled = events
        .drain(..)
        .find(|event| matches!(event.kind, RailEventKind::RefundSettled))
        .expect("the pending fake refund emits a settlement fact");
    let failed = RailEvent {
        reference: settled.reference.clone(),
        kind: RailEventKind::RefundFailed {
            reason: "contradictory terminal fact".to_owned(),
        },
        occurred_at: settled.occurred_at,
        raw: serde_json::json!({"control": "opposite terminal fact"}),
    };

    let resolved = ever_now_worker::rail::resolve_events(
        &pool,
        &scope_for(&rail),
        rail.rail(),
        vec![settled.clone(), failed],
    )
    .await;
    assert_eq!(
        resolved, 1,
        "exactly one contradictory terminal fact may claim the refund; the other must conflict"
    );

    let refund_call = call_row(&pool, &refund_movement).await;
    let reference = format!(
        "auction:{}:{}",
        settled.reference.id, refund_call.entry_ulid
    );
    let terminal_entries = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*)::bigint
           FROM ledger_entry
          WHERE kind IN ('money.refund_settled', 'money.refund_failed')
            AND reference = $1",
    )
    .bind(reference)
    .fetch_one(&pool)
    .await
    .expect("terminal refund entries");
    assert_eq!(
        terminal_entries, 1,
        "the loser must not post a second terminal ledger movement"
    );
}

/// A rail fact is not acknowledged until its ledger outcome commits.
///
/// The first resolution is forced to fail at the plugin-authority boundary. A destructive drain
/// loses the one fact proving the buyer's refund actually settled; an acknowledgeable delivery
/// presents the same fact again after the surrounding defect is repaired.
#[tokio::test]
async fn a_failed_rail_fact_resolution_is_redelivered() {
    let Some(pool) = pool().await else { return };
    let stem = unique("t");
    let rail = test_rail(&stem);
    let outbid = outbid_in_capture_lane(&pool, &rail, &stem, 7_000, 8_000).await;
    let jobs = rail_jobs(&pool, &outbid.stem).await;
    let (_, _, refund_movement) = jobs
        .iter()
        .find(|(_, op, _)| op == "refund")
        .expect("a refund job")
        .clone();
    let report = run_my_jobs(&pool, &rail, &outbid.stem).await;
    assert_eq!(report.parked, 0, "{report:?}");

    let events = rail.pending().await;
    let refund_event = events
        .iter()
        .find(|event| matches!(event.kind, RailEventKind::RefundSettled))
        .expect("refund settlement event")
        .clone();

    sqlx::query("UPDATE ever_now_rail_call SET plugin = 'unknown-plugin' WHERE movement_key = $1")
        .bind(&refund_movement)
        .execute(&pool)
        .await
        .expect("break plugin authority");
    let resolved = ever_now_worker::rail::resolve_events(
        &pool,
        &scope_for(&rail),
        rail.rail(),
        vec![refund_event.clone()],
    )
    .await;
    assert_eq!(resolved, 0, "the broken authority must refuse the outcome");

    sqlx::query("UPDATE ever_now_rail_call SET plugin = 'auction' WHERE movement_key = $1")
        .bind(&refund_movement)
        .execute(&pool)
        .await
        .expect("restore plugin authority");
    let redelivered = rail.pending().await;
    assert!(
        redelivered.contains(&refund_event),
        "a fact whose ledger transaction failed must remain pending for the next resolver pass"
    );
}

/// A rail outage is retried on a backoff, capped, and then parked — never spun on for ever.
///
/// The control is the first assertion: the job is released, not parked, while attempts remain. A
/// dispatcher that parked immediately would pass a "does not spin" test while absorbing no outage
/// at all.
#[tokio::test]
async fn a_rail_outage_is_retried_then_parked_and_the_parked_job_is_not_reclaimed() {
    let Some(pool) = pool().await else { return };
    let mut count_conn = pool.acquire().await.expect("count connection");
    let parked_before = ever_now_db::parked_job_count(&mut count_conn)
        .await
        .expect("parked count before");
    drop(count_conn);
    let stem = unique("t");
    let rail = test_rail(&stem);
    let seller = unique("seller");
    let buyer = account();
    list_seller(&pool, &seller, 8_568).await;

    // $85.68 + 5% = $89.97 charged. The fake fails EVERY call on an amount ending 997, retryably.
    let won = bid_and_apply(&pool, &scope_for(&rail), &seller, &buyer, 8_568, &stem).await;
    assert_eq!(won["outcome"], "won", "{won}");

    let jobs = rail_jobs(&pool, &stem).await;
    assert_eq!(jobs.len(), 1, "one capture to dispatch: {jobs:?}");
    let (job_id, _, movement) = jobs[0].clone();

    let report = run_my_jobs(&pool, &rail, &stem).await;
    assert_eq!(
        (report.released, report.parked),
        (1, 0),
        "a retryable rail error must RELEASE the job, not park it: an outage that parks on the \
         first failure absorbs nothing. {report:?}"
    );
    let row = call_row(&pool, &movement).await;
    assert!(
        row.last_error
            .as_deref()
            .is_some_and(|e| e.contains("unavailable")),
        "the operator must be able to read what the rail said: {row:?}"
    );

    // Drive it to the cap. Each pass must clear `run_at`, or the job is not due and the loop is
    // measuring nothing — so the backoff is rewound deliberately rather than waited out.
    for _ in 0..ever_now_worker::rail::MAX_ATTEMPTS + 2 {
        let mut conn = pool.acquire().await.expect("connection");
        sqlx::query("UPDATE ever_now_job SET run_at = NULL WHERE id = $1 AND parked_at IS NULL")
            .bind(job_id)
            .execute(&mut *conn)
            .await
            .expect("rewind backoff");
        drop(conn);
        let _ = run_one(&pool, &scope_for(&rail), &rail_context(&rail), job_id).await;
        if job_is_parked(&pool, job_id).await {
            break;
        }
    }

    assert!(
        job_is_parked(&pool, job_id).await,
        "a movement that keeps failing must eventually STOP and wait for a human; retrying for \
         ever is a queue quietly filling with poison"
    );
    let mut count_conn = pool.acquire().await.expect("count connection");
    let parked_after = ever_now_db::parked_job_count(&mut count_conn)
        .await
        .expect("parked count after");
    assert!(
        parked_after > parked_before,
        "D95 requires the terminal parked state to increase the operator-visible persistent count: \
         before={parked_before}, after={parked_after}"
    );
    drop(count_conn);
    let parked_call = call_row(&pool, &movement).await;
    assert_eq!(
        parked_call.state, "parked",
        "a retry cap is a terminal operator state, not money still in flight: {parked_call:?}"
    );
    assert_eq!(
        parked_call.attempts,
        ever_now_worker::rail::MAX_ATTEMPTS,
        "the cap is exact: allow MAX attempts, never a hidden extra attempt"
    );

    // The control that the park actually took the job out of circulation: a parked job must not be
    // claimable, or `parked_at` is decoration and the loop above simply ran out of iterations.
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query("UPDATE ever_now_job SET run_at = NULL, claimed_at = NULL WHERE id = $1")
        .bind(job_id)
        .execute(&mut *conn)
        .await
        .expect("make it due again");
    // Asked for THIS job by id, not "claim anything": `claim_job` on a shared queue happily
    // returns somebody else's job, so `id != job_id` would hold no matter what, and the assertion
    // would pass with the parked-job exclusion deleted. A
    // control that a busy queue can satisfy is not a control.
    let claimed = ever_now_db::claim_job_by_id(&mut conn, job_id)
        .await
        .expect("claim");
    assert!(
        claimed.is_none(),
        "a parked job must never be claimed again — the claim predicate and its partial index both \
         have to exclude it"
    );

    // An operator may deliberately re-present an ambiguous outage after investigating it. The
    // provider might have accepted the final timed-out attempt, so replay must remain PARKED and
    // must not invent a ledger reversal merely because the retry budget was exhausted.
    assert_ambiguous_replay_is_non_mutating(
        &pool, &rail, job_id, &movement, &stem, &buyer, &seller,
    )
    .await;
}

/// A crash after the final provider attempt cannot create a hidden ninth attempt or a guessed
/// reversal.
///
/// `in_flight` at the cap is deliberately ambiguous: the provider may have accepted the request
/// after the worker died. The next pass must park that exact state for reconciliation without
/// calling again and without pretending the movement failed.
#[tokio::test]
async fn a_crash_after_the_final_attempt_parks_without_attempt_nine_or_compensation() {
    let Some(pool) = pool().await else { return };
    let stem = unique("t");
    let rail = test_rail(&stem);
    let seller = unique("seller");
    let buyer = account();
    list_seller(&pool, &seller, 8_568).await;
    let won = bid_and_apply(&pool, &scope_for(&rail), &seller, &buyer, 8_568, &stem).await;
    assert_eq!(won["outcome"], "won", "{won}");
    let jobs = rail_jobs(&pool, &stem).await;
    assert_eq!(jobs.len(), 1, "one capture: {jobs:?}");
    let (job_id, _, movement) = jobs[0].clone();

    let first = run_one(&pool, &scope_for(&rail), &rail_context(&rail), job_id)
        .await
        .expect("first outage");
    assert_eq!((first.released, first.parked), (1, 0), "{first:?}");

    // Stage the exact durable state left by a process that died after issuing attempt MAX and
    // before recording its answer.
    sqlx::query(
        "UPDATE ever_now_rail_call SET attempts = $2, state = 'in_flight' WHERE movement_key = $1",
    )
    .bind(&movement)
    .bind(ever_now_worker::rail::MAX_ATTEMPTS)
    .execute(&pool)
    .await
    .expect("stage final in-flight attempt");
    sqlx::query("UPDATE ever_now_job SET run_at = NULL, claimed_at = NULL WHERE id = $1")
        .bind(job_id)
        .execute(&pool)
        .await
        .expect("make job due");

    let watched = [
        "rail:funds".to_owned(),
        format!("payable:{buyer}"),
        format!("seller:{seller}"),
        "fees:ever_now:buyer".to_owned(),
        "fees:ever_now:seller".to_owned(),
    ];
    let patterns = [format!("%{stem}%")];
    let mut before = Vec::new();
    for account in &watched {
        before.push(scoped_balance(&pool, account, &patterns).await);
    }

    let report = run_one(&pool, &scope_for(&rail), &rail_context(&rail), job_id)
        .await
        .expect("post-crash pass");
    assert_eq!((report.completed, report.parked), (0, 1), "{report:?}");
    let call = call_row(&pool, &movement).await;
    assert_eq!(
        call.attempts,
        ever_now_worker::rail::MAX_ATTEMPTS,
        "{call:?}"
    );
    assert_eq!(call.state, ever_now_db::STATE_PARKED, "{call:?}");
    for (account, expected) in watched.iter().zip(before) {
        assert_eq!(
            scoped_balance(&pool, account, &patterns).await,
            expected,
            "an ambiguous final attempt is reconciled by a human, not auto-reversed: `{account}`"
        );
    }
}

/// A guest payer is refused at dispatch rather than given an invented account id.
///
/// With `EVER_NOW_REQUIRE_AUTH=0` a bidder is free text from the request body and `AccountId` is a
/// ULID. There is no honest conversion, and coercing one would attach real money to an account
/// nobody owns — which the rail would accept.
#[tokio::test]
async fn a_guest_payer_is_refused_rather_than_coerced() {
    let Some(pool) = pool().await else { return };
    let stem = unique("t");
    let rail = test_rail(&stem);
    let seller = unique("seller");
    // A body-supplied name, exactly what the guest lane accepts today.
    let guest = unique("ben");
    list_seller(&pool, &seller, 6_000).await;

    let won = bid_and_apply(&pool, &scope_for(&rail), &seller, &guest, 6_000, &stem).await;
    assert_eq!(won["outcome"], "won", "{won}");

    let jobs = rail_jobs(&pool, &stem).await;
    assert_eq!(jobs.len(), 1, "one capture to dispatch: {jobs:?}");
    let (job_id, _, movement) = jobs[0].clone();
    let report = run_my_jobs(&pool, &rail, &stem).await;

    assert_eq!(
        (report.completed, report.parked),
        (0, 1),
        "a movement whose payer cannot be named must stop, loudly: {report:?}"
    );
    assert!(job_is_parked(&pool, job_id).await);
    let row = call_row(&pool, &movement).await;
    assert_eq!(row.state, ever_now_db::STATE_FAILED_PERMANENT);
    assert!(
        row.last_error
            .as_deref()
            .is_some_and(|e| e.contains("not an account id")),
        "the refusal must name what is wrong so an operator can act on it: {row:?}"
    );
}

/// Re-presenting a terminally parked movement must never turn the refusal into success.
///
/// An operator may clear `parked_at` while investigating or after fixing surrounding data. The
/// recorded rail answer is still terminal, so the safe replay is to park again without calling the
/// rail. Marking the job completed would export a refused movement as successful merely because it
/// was inspected twice — the exact D95 distinction between PARKED and completed.
#[tokio::test]
async fn a_represented_terminal_movement_stays_parked_and_never_becomes_completed() {
    let Some(pool) = pool().await else { return };
    let stem = unique("t");
    let rail = test_rail(&stem);
    let seller = unique("seller");
    let guest = unique("guest");
    list_seller(&pool, &seller, 6_000).await;

    let won = bid_and_apply(&pool, &scope_for(&rail), &seller, &guest, 6_000, &stem).await;
    assert_eq!(won["outcome"], "won", "{won}");
    let jobs = rail_jobs(&pool, &stem).await;
    assert_eq!(jobs.len(), 1, "one capture to dispatch: {jobs:?}");
    let job_id = jobs[0].0;

    let first = run_one(&pool, &scope_for(&rail), &rail_context(&rail), job_id)
        .await
        .expect("first pass");
    assert_eq!((first.completed, first.parked), (0, 1), "{first:?}");

    // Simulate the only plausible replay of terminal work: an operator deliberately makes the
    // exact row claimable again. This is not a normal retry and must not erase the stored refusal.
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "UPDATE ever_now_job
            SET parked_at = NULL, claimed_at = NULL, run_at = NULL
          WHERE id = $1",
    )
    .bind(job_id)
    .execute(&mut *conn)
    .await
    .expect("represent terminal job");
    drop(conn);

    let replay = run_one(&pool, &scope_for(&rail), &rail_context(&rail), job_id)
        .await
        .expect("replay pass");
    assert_eq!(
        (replay.completed, replay.parked),
        (0, 1),
        "a terminal rail refusal remains PARKED when represented; it never becomes success: \
         {replay:?}"
    );

    let state = sqlx::query(
        "SELECT completed_at IS NULL AS not_completed, parked_at IS NOT NULL AS parked
           FROM ever_now_job WHERE id = $1",
    )
    .bind(job_id)
    .fetch_one(&pool)
    .await
    .expect("job state");
    assert!(
        state
            .try_get::<bool, _>("not_completed")
            .expect("not_completed"),
        "a terminal refusal must never acquire completed_at"
    );
    assert!(
        state.try_get::<bool, _>("parked").expect("parked"),
        "the represented terminal movement must be parked again"
    );
}

// ─────────────────────────────────────────────────────────────────────────────
//  5. Idempotency: the two properties safety actually rests on.
// ─────────────────────────────────────────────────────────────────────────────

/// Two concurrent applies of one money command produce exactly **one** rail dispatch.
///
/// The dedupe key is the ledger entry's ULID, and `post()` returns the *original* ULID when it
/// recognises a replayed reference — so the second apply computes the same key and the insert is a
/// no-op. Two charges against one card is what the absence of that costs.
///
/// # Why this drives `apply` directly instead of placing the same bid twice
///
/// Placing the bid twice **passes with the dedupe removed** — which would make it worse than no
/// test. The auction's own replay guard answers a repeated caller key by returning the original
/// response and applying *no effects at all*, so the second call never reaches the ledger or the
/// dispatcher, and the assertion would measure the plugin's guard rather than this one. The two
/// guards are independent and both are needed: a second plugin, or a caller that reaches `apply`
/// by any other road, has only this one.
///
/// # Why concurrent and on separate connections
///
/// A read-then-write dedupe passes a sequential test and fails under concurrency, which is the only
/// case that matters: two workers retrying one movement at the same instant. The barrier makes both
/// transactions reach `apply` together, on their own connections, so what is being tested is the
/// partial unique index and not a lucky ordering.
#[tokio::test]
async fn two_concurrent_applies_of_one_command_dispatch_it_only_once() {
    let Some(pool) = pool().await else { return };
    let stem = unique("t");
    let buyer = account();
    let scope = scope_for(&test_rail(&stem));

    // One capture, proposed twice — the shape a retried request produces once it is past the
    // plugin's own replay guard.
    let command = MoneyCommand::Capture {
        hold_id: None,
        payer: buyer,
        amount: usd(6_300),
        idempotency_key: stem.clone(),
        rail_ref: None,
    };

    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let mut racers = Vec::new();
    for _ in 0..2 {
        let pool = pool.clone();
        let scope = scope.clone();
        let command = command.clone();
        let barrier = Arc::clone(&barrier);
        racers.push(tokio::spawn(async move {
            let effects = ever_now_plugin_api::Effects::none().money(command);
            let mut conn = pool.acquire().await.expect("its own connection");
            let mut tx = conn.begin().await.expect("begin");
            barrier.wait().await;
            let outcome = apply(
                &mut tx,
                MANIFEST.id,
                MANIFEST.capabilities,
                &scope,
                &effects,
            )
            .await;
            outcome.is_ok() && tx.commit().await.is_ok()
        }));
    }
    let mut committed = 0;
    for handle in racers {
        if handle.await.expect("the apply task must not panic") {
            committed += 1;
        }
    }

    // The CONTROL. Both applies must have succeeded — a run where one errored would satisfy
    // "exactly one dispatch" by never having raced at all.
    assert_eq!(
        committed, 2,
        "both applies must commit: the second is a ledger REPLAY, not a conflict, and a test where \
         it failed would prove nothing about deduplication"
    );

    let jobs = rail_jobs(&pool, &stem).await;
    assert_eq!(
        jobs.len(),
        1,
        "exactly one dispatch. Two would be two charges against one card, produced by the retry \
         that was supposed to be safe. Got {jobs:?}"
    );
}

/// A worker that dies between the rail call and the outcome posting leaves work that retries —
/// and the retry replays the rail's original answer instead of moving money twice.
///
/// # Why the crash is simulated in-process
///
/// The fake rail's state lives in process memory. A crash test that started a second process would
/// pass vacuously: the new process's rail would have no memory of the first call, so "no second
/// movement" would be unobservable. Simulating the crash while keeping the same `FakeRail` is what
/// makes the assertion mean anything.
#[tokio::test]
async fn a_worker_that_dies_after_calling_the_rail_does_not_move_money_twice() {
    let Some(pool) = pool().await else { return };
    let stem = unique("t");
    let rail = test_rail(&stem);
    let outbid = outbid_in_capture_lane(&pool, &rail, &stem, 7_000, 8_000).await;

    let jobs = rail_jobs(&pool, &outbid.stem).await;
    let (refund_job, _, refund_movement) = jobs
        .iter()
        .find(|(_, op, _)| op == "refund")
        .expect("a refund job")
        .clone();

    // Hold the refund back so the first pass resolves only the captures — the refund's
    // prerequisite has to exist before the crash can be staged against it.
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query("UPDATE ever_now_job SET run_at = now() + interval '1 hour' WHERE id = $1")
        .bind(refund_job)
        .execute(&mut *conn)
        .await
        .expect("defer the refund");
    drop(conn);
    run_my_jobs(&pool, &rail, &outbid.stem).await;

    // ── The crash, staged exactly where it hurts ─────────────────────────────
    // Phase 1 committed, phase 2 called the rail, phase 3 never ran. Everything below the call is
    // simply not done: no outcome recorded, no job completed.
    //
    // The refund's ULID comes from the job payload rather than from `ever_now_rail_call`, because the
    // whole point is that the refund has not been dispatched yet and therefore has no row.
    let refund_ulid = job_entry_ulid(&pool, refund_job).await;
    let capture_movement = jobs
        .iter()
        .find(|(_, op, key)| op == "capture" && key.ends_with("-lead:capture"))
        .expect("the displaced leader's capture")
        .2
        .clone();
    let capture_ref = call_row(&pool, &capture_movement)
        .await
        .rail_ref
        .expect("the capture must have reached the rail first");

    let key = IdempotencyKey::scoped(rail.rail(), &refund_ulid);
    let lost = rail
        .refund(RefundRequest {
            entity: scope_for(&rail).platform_entity.clone(),
            capture: RailRef::new(rail.rail().clone(), capture_ref.clone()),
            amount: usd(7_350),
            idempotency_key: key.clone(),
        })
        .await
        .expect("the rail accepts the refund");
    // The fake queued a settlement fact for a movement whose worker then died. Drop it: a real
    // webhook for a movement the books have no answer for is the same situation.
    let events = rail.pending().await;
    rail.acknowledge(&events).await;

    // ── The retry ────────────────────────────────────────────────────────────
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query("UPDATE ever_now_job SET run_at = NULL, claimed_at = NULL WHERE id = $1")
        .bind(refund_job)
        .execute(&mut *conn)
        .await
        .expect("the reclaim a dead worker's job gets");
    drop(conn);

    let report = run_one(&pool, &scope_for(&rail), &rail_context(&rail), refund_job)
        .await
        .expect("retry pass");
    assert_eq!(
        (report.completed, report.parked),
        (1, 0),
        "the retry must succeed, not park: {report:?}"
    );

    let recovered = call_row(&pool, &refund_movement).await;
    assert_eq!(recovered.state, ever_now_db::STATE_SUCCEEDED);
    assert_eq!(
        recovered.rail_ref.as_deref(),
        Some(lost.reference.id.as_str()),
        "the retry must recover the ORIGINAL refund object. A different reference here means a \
         second refund now exists at the rail and the buyer was paid twice."
    );

    // What breaking this looks like, recorded because it is not what a reader expects. Make the
    // rail-facing key vary per attempt and the retry does NOT reach this assertion: it becomes a
    // *new* movement, the fake refuses it as an over-refund against an already-fully-refunded
    // capture, and the job parks — so the regression surfaces one assertion earlier, at "the retry
    // must succeed, not park". Either way the buyer's refund is not completed; only a rail with no
    // over-refund guard of its own would let the double actually happen, which is why the key being
    // stable is load-bearing rather than belt-and-braces.

    // The control, and it is the load-bearing half: prove the fake WOULD have minted a second
    // refund object had the key differed. Without it, the equality asserted above could be
    // satisfied by a rail that is simply incapable of creating a second object.
    //
    // Against a *different* capture, because the displaced leader's is now fully refunded and any
    // further refund on it is refused for exceeding it — which would prove nothing either way.
    let untouched = jobs
        .iter()
        .find(|(_, op, key)| op == "capture" && key.ends_with("-win:capture"))
        .expect("the displacing bidder's capture");
    let untouched_ref = call_row(&pool, &untouched.2)
        .await
        .rail_ref
        .expect("it reached the rail in the first pass");
    let second = rail
        .refund(RefundRequest {
            entity: scope_for(&rail).platform_entity.clone(),
            capture: RailRef::new(rail.rail().clone(), untouched_ref),
            amount: usd(100),
            idempotency_key: IdempotencyKey::scoped(rail.rail(), "a-different-key"),
        })
        .await
        .expect("a different key against a different capture is a different movement");
    assert_ne!(
        second.reference.id, lost.reference.id,
        "the CONTROL: a different idempotency key must produce a different refund object, or the \
         equality asserted above proves nothing about idempotency"
    );
}

// ─────────────────────────────────────────────────────────────────────────────
//  6. Standing guards.
// ─────────────────────────────────────────────────────────────────────────────

/// A rail-bound movement with no reference is refused rather than booked undispatchable.
///
/// `post()` claims idempotency only for entries that carry a reference. A rail-bound entry without
/// one would mint a fresh ULID on every replay, and therefore a fresh dedupe key, and therefore one
/// rail call per retry. Every mapping sets a reference today; nothing required it to.
/// Ledger entries with a posting to an account belonging to `who`.
///
/// 🛑 **Scoped to one party on purpose.** Comparing `SELECT COUNT(*) FROM ledger_entry` before
/// and after would not work: the transaction is `READ COMMITTED`, so each statement takes a fresh
/// snapshot and any neighbouring suite that commits an entry between the two reads changes the
/// number for a reason that has nothing to do with the test. Under `cargo test --workspace` that is
/// a coin toss: passing alone and failing in the full run is the signature of a global count
/// rather than of the code under test.
///
/// The scoped question is also the stronger one. A whole-table count can be satisfied by accident
/// — one suite's insert cancelling another's — while "no entry touched an account belonging to
/// this payee" is exactly what "nothing was posted for them" means.
async fn entries_touching(tx: &mut sqlx::PgConnection, who: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM ledger_entry e
           JOIN ledger_posting p ON p.entry_id = e.id
           JOIN ledger_account a ON a.id = p.account_id
          WHERE a.key LIKE $1",
    )
    .bind(format!("%{who}%"))
    .fetch_one(tx)
    .await
    .expect("scoped entry count")
}

/// Queued jobs whose payload names `who` — scoped for the same reason as [`entries_touching`].
async fn jobs_mentioning(tx: &mut sqlx::PgConnection, who: &str) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*)::bigint FROM ever_now_job WHERE payload::text LIKE $1")
        .bind(format!("%{who}%"))
        .fetch_one(tx)
        .await
        .expect("scoped job count")
}

/// Money accounts minted for `who`.
async fn money_accounts_for(tx: &mut sqlx::PgConnection, who: &str) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*)::bigint FROM ledger_account WHERE key = $1")
        .bind(format!("seller:{who}"))
        .fetch_one(tx)
        .await
        .expect("account count")
}

#[tokio::test]
async fn a_rail_bound_movement_with_no_reference_is_refused() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");

    let payee = account();
    let entries_before = entries_touching(&mut tx, &payee).await;
    let jobs_before = jobs_mentioning(&mut tx, &payee).await;

    // An empty caller key must not become the qualified reference `auction:`: every empty-key
    // payout would collide with the first one and report success without moving its own money.
    let effects = ever_now_plugin_api::Effects::none().money(MoneyCommand::Payout {
        payee: payee.clone(),
        amount: usd(1_000),
        idempotency_key: String::new(),
    });
    let rail = test_rail(&unique("t"));
    let result = apply(
        &mut tx,
        MANIFEST.id,
        MANIFEST.capabilities,
        &scope_for(&rail),
        &effects,
    )
    .await;

    assert!(result.is_err(), "an empty rail reference must fail closed");
    assert_eq!(
        entries_touching(&mut tx, &payee).await,
        entries_before,
        "refusal occurs before a ledger entry is posted"
    );
    assert_eq!(
        jobs_mentioning(&mut tx, &payee).await,
        jobs_before,
        "refusal enqueues no provider work"
    );
    assert_eq!(
        money_accounts_for(&mut tx, &payee).await,
        0,
        "validation happens before even creating money accounts"
    );

    // **The control for all three absences (rule 2.1).** Every assertion above is a count that is
    // zero for a payee nobody has ever paid — they would hold identically if the scoped queries
    // were simply wrong, and a mistyped `LIKE` pattern would leave the whole test vacuous while it
    // stayed green. So the SAME queries, against a payee whose payout IS accepted, must find it.
    let paid = account();
    let accepted = ever_now_plugin_api::Effects::none().money(MoneyCommand::Payout {
        payee: paid.clone(),
        amount: usd(1_000),
        idempotency_key: unique("control-key"),
    });
    apply(
        &mut tx,
        MANIFEST.id,
        MANIFEST.capabilities,
        &scope_for(&rail),
        &accepted,
    )
    .await
    .expect("a payout with a real reference is accepted");
    assert_eq!(
        entries_touching(&mut tx, &paid).await,
        1,
        "the scoped entry query CAN see a posting, so the zero above is a refusal"
    );
    assert_eq!(
        money_accounts_for(&mut tx, &paid).await,
        1,
        "and the account query CAN see an account"
    );
    // The third absence needs its own control, and did not have one: `jobs_mentioning` is the only
    // one of the three whose pattern is a `LIKE` over a JSON payload, which is the shape most
    // likely to be silently wrong. A mutation binding it to a pattern that can never match left
    // the refusal assertion above green — the whole test would have kept passing while asserting
    // nothing about queued work. An accepted payout enqueues exactly one rail call naming its
    // payee, so the same query against `paid` must find it.
    assert_eq!(
        jobs_mentioning(&mut tx, &paid).await,
        1,
        "and the scoped job query CAN see a queued rail call, so the zero above is a refusal \
         rather than a pattern that matches nothing"
    );

    tx.rollback().await.expect("rollback");
}

/// The seeder posts through `post_batch` and never through `apply`.
///
/// `apply` now enqueues a rail call for every rail-bound command. If the corpus seeder were ever
/// refactored onto it, seeding a demo would queue tens of thousands of real charges. This is a
/// guard against a refactor nobody would think to question.
#[test]
fn the_corpus_seeder_never_posts_through_apply() {
    let source = include_str!("../../cli/src/seed_market.rs");
    assert!(
        source.contains("post_batch"),
        "the CONTROL: the seeder must still post its ledger entries, or this test passes by \
         measuring a file that no longer books money"
    );
    assert!(
        !source.contains("plugin_host::apply") && !source.contains("host::apply("),
        "the seeder must never post through `apply` — every rail-bound command it wrote would \
         become a queued charge against a real card"
    );
}

/// Both processes stamp one rail and one entity.
///
/// If the API called `launch_defaults()` while the worker read the environment, entries posted by
/// the two processes of one deployment would disagree about the merchant of record and about which
/// rail moved the money — in one hash chain, with nothing able to say afterwards which was right.
#[test]
fn the_api_and_the_worker_derive_one_money_scope_from_one_place() {
    let unset = MoneyScope::from_parts(None, None).expect("defaults");
    assert_eq!(
        unset.rail.as_str(),
        "fake",
        "an unconfigured deployment must stamp the rail it actually has compiled in, not the one \
         it hopes to have"
    );

    let configured =
        MoneyScope::from_parts(Some("ever-co-ltd"), Some("stripe")).expect("configured");
    assert_eq!(configured.platform_entity.as_str(), "ever-co-ltd");
    assert_eq!(configured.rail.as_str(), "stripe");

    // The control: a malformed value is refused rather than quietly substituted. A deployment that
    // silently booked under the wrong entity would be a permanent wrong answer in the chain.
    assert!(
        MoneyScope::from_parts(None, Some("Stripe Inc")).is_err(),
        "an invalid rail key must be refused"
    );
    assert!(MoneyScope::from_parts(Some("Ever Co. LTD"), None).is_err());
}

/// A movement booked for one rail is never replayed against another.
#[test]
fn the_rail_facing_key_is_namespaced_so_a_rail_switch_cannot_replay_a_movement() {
    let fake = ever_now_core::Rail::new("fake").unwrap();
    let stripe = ever_now_core::Rail::new("stripe").unwrap();
    let ulid = Ulid::new().to_string();
    assert_ne!(
        IdempotencyKey::scoped(&fake, &ulid).as_str(),
        IdempotencyKey::scoped(&stripe, &ulid).as_str(),
        "one movement's key on two rails must differ, or a rail switch replays it as a duplicate \
         of a movement the new rail never saw — a double payment produced by a safety mechanism"
    );
}

/// A permanent rail failure is recorded as such, and never looks like a completed movement.
#[test]
fn a_permanent_rail_failure_is_not_retryable() {
    assert!(
        !RailError::Permanent {
            message: "unknown capture".into()
        }
        .is_retryable()
    );
    assert!(
        !RailError::Declined {
            reason: "card_declined".into()
        }
        .is_retryable()
    );
    // The control: the one that IS retryable must say so, or "nothing retries" passes trivially.
    assert!(
        RailError::Retryable {
            message: "502".into()
        }
        .is_retryable()
    );
}

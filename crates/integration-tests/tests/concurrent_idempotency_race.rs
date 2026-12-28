// SPDX-License-Identifier: Apache-2.0
//! One idempotency key, two callers, the same instant — and the loser dies on a primary key.
//!
//! `check_replay` is on the READ path only. Nothing serialises before the domain key lookup, so
//! two requests on separate connections both see a free key, both do their domain work, and the
//! second one to reach `INSERT INTO … claim_key` / `… bid_claim` is refused by Postgres itself:
//!
//! ```text
//! upstream postgres: error returned from database: duplicate key value violates unique
//! constraint "claim_key_pkey"
//! ```
//!
//! Two things are wrong with that, and they are different sizes.
//!
//! The small one is disclosure: `crates/api/src/claims.rs` maps every non-`Invalid` error to
//! `409` with `error.to_string()` as the body, so `claim_key_pkey` — an internal identifier — is
//! handed to whoever asked. The large one is the answer itself. A caller who sent the SAME
//! request under the SAME key is entitled to the stored response; instead they receive an error
//! for a purchase that, from their side, is now in an unknown state. Retrying is the one thing an
//! idempotency key exists to make safe, and this is the retry.
//!
//! And a *conflicting* concurrent request — same key, different purchase — takes the identical
//! route. Serially it is refused by the domain, in the caller's own vocabulary, naming their key.
//! Concurrently it is refused by a unique index. Same fact, two voices, and only
//! one of them is a contract.
//!
//! **The auction is only ACCIDENTALLY safe.** `store::lock_listing` is `FOR UPDATE`, so every bid
//! naming one seller queues behind the same row and the second decides after the first committed
//! — which is exactly why the identical-bid races here pass today. Two bids naming DIFFERENT
//! sellers take different locks, never meet, and land in the raw path together. That case is in
//! this file twice (a pair, and a wide race), beside the same-seller pair that passes, so the
//! contrast names the mechanism rather than the symptom.
//!
//! Every test drives the real paths — `place_bid` / `place_claim`, then
//! [`ever_now_plugin_host::apply`] — on genuinely separate pooled connections released together by
//! a [`Barrier`], and takes a full census afterwards: domain rows, ledger entries, outbox events.
//! One purchase's worth, whatever the concurrency.
//!
//! **The concurrency control runs on every try.** A race that did not race proves nothing, and
//! with the locks in place its outcomes are indistinguishable from a serial run's — so each
//! attempt records the window every call occupied and requires two of them to have genuinely
//! overlapped. Without it this whole file could go green by being slow.
//!
//! That control is not a fatal assertion on the FIRST miss, which would be wrong in the way a
//! one-sample verdict is always wrong. The window a loser has to land in is bounded by the
//! winner's own work; on a loaded runner — a parallel `cargo build` is enough — a task can be
//! descheduled past it. The suite would then die on "2 bids did not overlap in time", a true
//! statement about one sample read as a verdict about the code. So the callers are
//! released together on a [`Barrier`] and a miss is RE-RACED up to [`OVERLAP_TRIES`] times; only
//! when every try serialises does the attempt fail, in those same words plus the count.
//!
//! **The retry can only turn a miss into a hit, never a failure into a pass**: the behavioural
//! assertions run on EVERY try, overlapping or not, because a serialised run must satisfy exactly
//! the same contract. A re-race adds evidence and discards none.
//!
//! And because a detector nobody has watched fail is indistinguishable from a broken one,
//! [`the_overlap_gate_refuses_a_race_that_was_released_one_caller_at_a_time`] releases the same
//! race [`Release::Staggered`] with a budget of one try and asserts on the refusal.
//!
//! Every actor is named uniquely, so the shared test database cannot make one of these pass or
//! fail for somebody else's reasons.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use core::future::Future;
use core::sync::atomic::{AtomicU64, Ordering};
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use ever_now_core::{Currency, Money};
use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_api::MigrationSet;
use ever_now_plugin_auction::engine::{AuctionPolicy, BidRequest};
use ever_now_plugin_host::{MoneyScope, apply};
use ever_now_plugin_ranks::{ClaimRequest, RankPolicy, place_claim};
use sqlx::pool::PoolConnection;
use sqlx::{Acquire, PgPool, Postgres, Row};
use time::{Duration, OffsetDateTime};
use tokio::sync::{Barrier, Mutex};

const USD: Currency = Currency::Usd;

/// A $60 slot at D32's 5% buyer fee.
const BID_MINOR: i64 = 6_000;

/// A $20 rank claim, comfortably over D55's $5 entry price.
const CLAIM_MINOR: i64 = 2_000;

/// What one accepted purchase writes to the ledger: a capture and a settle.
const LEDGER_ENTRIES_PER_PURCHASE: i64 = 2;

/// How many outbox rows ONE rank claim writes: one per audience.
///
/// The tag board, the global board — and the seller who paid. The third is the newest and the
/// least obvious: both board topics belong to nobody (they are places, not people), and the
/// outbound webhook fan-out only addresses an endpoint events on topics its own account owns. So
/// without a publication on `seller/{handle}` the one party who spent money on a claim was the
/// only one no machine could tell about it.
///
/// Named rather than written as a literal because `2` and `3` look identical in an assertion and
/// this number is a statement about who gets told, not an arithmetic detail.
const CLAIM_AUDIENCES: i64 = 3;

/// Enough callers that "it happened to serialise" stops being an explanation for a green run.
const WIDE: usize = 32;

/// The width of the *conflicting* races.
///
/// Deliberately smaller than [`WIDE`]. A conflicting race needs one distinct fixture per caller —
/// 32 sellers, each with a listing, or 32 tags — and `ever_now_test` is shared by the whole
/// workspace; eight callers already defeat the per-seller lock as thoroughly as thirty-two would,
/// because the defect is that two of them never meet, not that many do.
const WIDE_CONFLICTING: usize = 8;

/// How many times a narrow race is re-run before it is believed.
///
/// A two-way race is timing-dependent: the loser has to reach its key lookup inside the window
/// between the winner's lookup and the winner's COMMIT. That window spans six or more statements
/// plus the host's ledger work, so a barrier release lands inside it nearly every time — but
/// "nearly" is not a test. The contract is asserted on EVERY attempt, so the loop is only for
/// reliability of detection: it can turn a miss into a hit, never a hit into a pass.
const ATTEMPTS: usize = 8;

/// How many times ONE attempt may be re-raced while trying to make the callers genuinely
/// overlap.
///
/// [`ATTEMPTS`] and this are different quantities and neither replaces the other. `ATTEMPTS`
/// re-runs a race that DID overlap, to give the timing more chances to expose the defect. This
/// re-runs a race that did NOT overlap, because a race that serialised observed nothing at all.
///
/// It exists because the overlap assertion was fatal on the first miss. The window a loser must
/// land in is bounded by the winner's own work, and on a loaded runner — a parallel `cargo
/// build` is enough — a task can be descheduled long enough to arrive after the winner
/// committed. The result was a panic reading "2 bids did not overlap in time, so this attempt
/// raced nothing and can prove nothing", which is a true statement about ONE sample being read
/// as a verdict about the code.
///
/// **This can only turn a miss into a hit, never a failure into a pass.** The contract is
/// asserted on EVERY try, overlapping or not — a serialised run must satisfy exactly the same
/// assertions — so a re-race adds evidence and can never discard any. Only the overlap CONTROL
/// is retried, and when every try serialises the attempt still fails, in those words.
const OVERLAP_TRIES: usize = 6;

fn usd(minor: i64) -> Money {
    Money::from_minor(minor, USD)
}

/// A pool sized to one race, plus the connection its census and fixtures use.
///
/// The size is an argument rather than a constant because a 32-way race must hold 32 connections
/// at once: every racer acquires BEFORE the barrier (see [`race`]), and a pool that cannot supply
/// them all deadlocks the barrier instead of failing. `ever_now_test` allows 100 connections in
/// total and is shared, which is what [`wide_lane`] exists to respect.
async fn pool(connections: u32) -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — two concurrent callers of one idempotency key are \
             answered by a unique index rather than by the contract, and skipping the proof of it \
             silently is how that reaches money"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, connections)
        .await
        .expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    apply_migrations(
        &pool,
        &MigrationSet {
            schema: "p_auction",
            migrations: ever_now_plugin_auction::MIGRATIONS,
        },
    )
    .await
    .expect("auction migrations");
    apply_migrations(
        &pool,
        &MigrationSet {
            schema: "p_ranks",
            migrations: ever_now_plugin_ranks::MIGRATIONS,
        },
    )
    .await
    .expect("ranks migrations");
    Some(pool)
}

/// Serialises the wide races against each other.
///
/// `ever_now_test` is shared by the whole workspace and allows 100 connections. Two 32-way races
/// running at once would hold 68 of them while a neighbouring suite is mid-transaction; the
/// failure that produces is `too many clients already` in somebody else's test, which reads as
/// their flake and is ours. Runtime-agnostic on purpose — each `#[tokio::test]` builds its own
/// runtime, and a [`tokio::sync::Mutex`] does not care which one is polling it.
fn wide_lane() -> &'static Mutex<()> {
    static LANE: OnceLock<Mutex<()>> = OnceLock::new();
    LANE.get_or_init(|| Mutex::new(()))
}

/// A name no other run, and no other call in this run, can collide with.
///
/// The nanosecond stamp separates runs; the counter separates calls *within* a run, and it is not
/// decoration. These tests mint fixtures in a loop of [`ATTEMPTS`] iterations, microseconds apart
/// — on a clock whose resolution is coarser than that gap, the stamp alone hands two attempts the
/// same seller and the second one collides on a primary key for a reason that has nothing to do
/// with what is being tested.
fn unique(label: &str) -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let ordinal = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{label}-{nanos}-{ordinal}")
}

/// One `bigint` from a counting query with text parameters.
async fn scalar(pool: &PgPool, sql: &'static str, args: &[&str]) -> i64 {
    let mut conn = pool.acquire().await.expect("connection");
    let mut query = sqlx::query(sql);
    for arg in args {
        query = query.bind((*arg).to_owned());
    }
    query
        .fetch_one(&mut *conn)
        .await
        .expect("census query")
        .try_get(0)
        .expect("census column")
}

/// Ledger entries minted from one caller key, whichever plugin qualified it.
///
/// Matched as a substring because every reference in this system is built around the key —
/// `auction:bid:{key}:capture`, `ranks:claim:{key}:settle`. The keys carry a nanosecond stamp and
/// a counter, so the match is this attempt's and nobody else's.
async fn ledger_entries_on_key(pool: &PgPool, key: &str) -> i64 {
    scalar(
        pool,
        "SELECT COUNT(*)::bigint FROM ledger_entry WHERE reference LIKE '%' || $1 || '%'",
        &[key],
    )
    .await
}

/// A seller's listing, at the floor every bid in this file is placed at.
async fn list_seller(pool: &PgPool, seller: &str) {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    ever_now_plugin_auction::store::upsert_listing(
        &mut tx,
        seller,
        Duration::hours(1),
        usd(BID_MINOR),
        Duration::ZERO,
        false,
    )
    .await
    .expect("listing");
    tx.commit().await.expect("commit");
}

/// What a plugin call did: the response it would send the caller, or the refusal it raised.
type Outcome = Result<serde_json::Value, String>;

/// A refusal, in either shape a correct implementation could take: an error, or a response whose
/// outcome is not a success.
///
/// Written to accept both — as in `conflicting_idempotent_replay.rs`, and for the same reason: the
/// ruling is about what a losing caller must NOT receive, and which shape carries the refusal is
/// an implementation choice the fix is free to make.
fn refusal(outcome: &Outcome) -> Option<String> {
    match outcome {
        Err(error) => Some(error.clone()),
        Ok(response) => match response["outcome"].as_str() {
            Some("won" | "leading" | "claimed") => None,
            _ => Some(response.to_string()),
        },
    }
}

/// Whether this text is the database talking to a stranger.
///
/// Constraint names, SQLSTATEs and `upstream postgres:` are internal identifiers: they name a
/// table and an index the caller has no business knowing, and they say nothing the caller can act
/// on. A refusal that reads like this one is not a contract, it is a leak of the schema that
/// happened to also be an answer.
fn leaks_the_database(text: &str) -> bool {
    let lower = text.to_lowercase();
    [
        "upstream postgres",
        "duplicate key",
        "unique constraint",
        "_pkey",
        "sqlstate",
        "23505",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

// ── The race harness ────────────────────────────────────────────────────────────────────────

/// How the callers are let go.
///
/// `Staggered` exists so the overlap control can be shown to FAIL. `overlapped()` is the one
/// piece of evidence that survives a fix — after it, a race that overlapped and a race that
/// quietly serialised return identical outcomes — so a control nobody has seen fail is
/// indistinguishable from one that is broken. With this, the suite proves its own detector:
/// released one at a time the windows cannot touch, and the gate must say so.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Release {
    /// All at once, on a [`Barrier`] — how every real race in this file runs.
    Together,
    /// One after another, each call finished before the next begins. Never a real race.
    Staggered,
}

/// One racer's observation: what its call returned, and the window the call occupied.
struct Ran {
    /// The response, or the refusal.
    outcome: Outcome,
    /// When the barrier released it.
    started: Instant,
    /// When it committed, or dropped its transaction.
    finished: Instant,
}

/// Runs every call at once and collects what each one saw.
///
/// Two details are load-bearing. **Connections are acquired before the barrier**, in this task:
/// a racer that blocked on the pool while holding a barrier ticket would hang the barrier
/// forever, and a pool smaller than the race is a deadlock rather than a failure. And each racer
/// owns its own connection for the whole call, so the transactions are genuinely concurrent — the
/// defect under test does not exist on one connection, where the statements are already ordered.
async fn race<T, Fut>(
    pool: &PgPool,
    calls: Vec<T>,
    run: fn(PoolConnection<Postgres>, T) -> Fut,
) -> Vec<Ran>
where
    T: Send + 'static,
    Fut: Future<Output = Outcome> + Send + 'static,
{
    race_released(pool, calls, run, Release::Together).await
}

/// [`race`], with the release mode named — see [`Release`] for why anything but `Together`
/// exists.
async fn race_released<T, Fut>(
    pool: &PgPool,
    calls: Vec<T>,
    run: fn(PoolConnection<Postgres>, T) -> Fut,
    release: Release,
) -> Vec<Ran>
where
    T: Send + 'static,
    Fut: Future<Output = Outcome> + Send + 'static,
{
    let mut connections = Vec::with_capacity(calls.len());
    for _ in &calls {
        connections.push(pool.acquire().await.expect("a connection per racer"));
    }

    // The control path: each call is awaited to completion before the next one starts, on its
    // own connection still, so the ONLY thing that differs from a real race is that the windows
    // cannot touch. Whatever the overlap gate says about this is a statement about the gate.
    if release == Release::Staggered {
        let mut ran = Vec::with_capacity(connections.len());
        for (connection, call) in connections.into_iter().zip(calls) {
            let started = Instant::now();
            let outcome = run(connection, call).await;
            ran.push(Ran {
                outcome,
                started,
                finished: Instant::now(),
            });
        }
        return ran;
    }

    let barrier = Arc::new(Barrier::new(calls.len()));
    let mut racers = Vec::with_capacity(calls.len());
    for (connection, call) in connections.into_iter().zip(calls) {
        let barrier = Arc::clone(&barrier);
        racers.push(tokio::spawn(async move {
            // Every racer parks here until the last one arrives, so they are released in one
            // instant rather than in whatever order the runtime happened to poll them.
            barrier.wait().await;
            let started = Instant::now();
            let outcome = run(connection, call).await;
            Ran {
                outcome,
                started,
                finished: Instant::now(),
            }
        }));
    }

    let mut ran = Vec::with_capacity(racers.len());
    for racer in racers {
        ran.push(racer.await.expect("a racer must not panic"));
    }
    ran
}

/// Whether at least two of these calls were genuinely in flight at the same moment.
///
/// **The control this whole file rests on.** Once the defect is fixed, a race that overlapped and
/// a race that quietly serialised return the same outcomes, so nothing in the results can tell
/// them apart — and a machine under load, or a pool that handed out one connection at a time,
/// would turn every test here green while proving nothing. Overlapping windows are the one piece
/// of evidence that survives the fix.
fn overlapped(ran: &[Ran]) -> bool {
    ran.iter().enumerate().any(|(index, one)| {
        ran.iter()
            .skip(index + 1)
            .any(|other| one.started < other.finished && other.started < one.finished)
    })
}

/// What a race helper reports back: `Ok` once some try genuinely overlapped, `Err` when every
/// try serialised.
///
/// A `Result` rather than a panic, so the control test can assert on the REFUSAL. A gate that
/// can only be observed by dying takes the test process with it, and `#[should_panic]` would
/// pass vacuously on a machine with no `DATABASE_URL`, where the body returns early and panics
/// for no reason at all. The production tests unwrap it, so they fail exactly as loudly as
/// before.
type Raced = Result<(), String>;

/// Said out loud on the way past: a re-raced attempt is otherwise invisible, and a suite that
/// sometimes takes six times as long is a thing the next reader should be able to explain.
fn note_missed_overlap(what: &str, attempt: usize, try_number: usize, tries: usize, width: usize) {
    eprintln!(
        "note: attempt {attempt}, try {try_number}/{tries}: the {width} {what} did not overlap \
         in time (the contract was asserted on them anyway) — re-racing"
    );
}

/// The verdict when no try overlapped: the one-sample sentence, saying how many times it was
/// attempted.
fn never_overlapped(what: &str, attempt: usize, tries: usize, width: usize) -> Raced {
    Err(format!(
        "attempt {attempt}: the {width} {what} failed to overlap in time on any of {tries} \
         tries, so this attempt raced nothing and can prove nothing"
    ))
}

/// One bid, the way the API runs it: decide and record in the plugin, apply the effects in the
/// host, commit once — and on a refusal, drop the transaction unfinished, exactly as an API layer
/// returning an error does.
///
/// The commit is reported rather than asserted: under concurrency a commit is a thing that can
/// fail, and a caller sees that failure. Swallowing it with `expect` would turn a contract
/// violation into a panic in the harness, attributed to the harness.
async fn bid_once(mut connection: PoolConnection<Postgres>, call: BidCall) -> Outcome {
    let BidCall {
        seller,
        bidder,
        minor,
        key,
    } = call;
    let mut tx = connection.begin().await.expect("begin");
    let placed = match ever_now_plugin_auction::service::place_bid(
        &mut tx,
        &seller,
        &BidRequest {
            bidder,
            amount: usd(minor),
            idempotency_key: key,
            rail_hold: None,
            buyer_fee: None,
        },
        OffsetDateTime::now_utc(),
        &AuctionPolicy::defaults(),
    )
    .await
    {
        Ok(placed) => placed,
        Err(error) => return Err(error.to_string()),
    };
    if let Err(error) = apply(
        &mut tx,
        ever_now_plugin_auction::MANIFEST.id,
        ever_now_plugin_auction::MANIFEST.capabilities,
        &MoneyScope::launch_defaults(),
        &placed.effects,
    )
    .await
    {
        return Err(error.to_string());
    }
    match tx.commit().await {
        Ok(()) => Ok(placed.response),
        Err(error) => Err(error.to_string()),
    }
}

/// One rank claim, through the same two steps.
async fn claim_once(mut connection: PoolConnection<Postgres>, request: ClaimRequest) -> Outcome {
    let mut tx = connection.begin().await.expect("begin");
    let claimed = match place_claim(
        &mut tx,
        &request,
        OffsetDateTime::now_utc(),
        &RankPolicy::defaults(),
    )
    .await
    {
        Ok(claimed) => claimed,
        Err(error) => return Err(error.to_string()),
    };
    if let Err(error) = apply(
        &mut tx,
        ever_now_plugin_ranks::MANIFEST.id,
        ever_now_plugin_ranks::MANIFEST.capabilities,
        &MoneyScope::launch_defaults(),
        &claimed.effects,
    )
    .await
    {
        return Err(error.to_string());
    }
    match tx.commit().await {
        Ok(()) => Ok(claimed.response),
        Err(error) => Err(error.to_string()),
    }
}

/// One caller's bid.
#[derive(Debug, Clone)]
struct BidCall {
    /// Whose hour is being bought.
    seller: String,
    /// Who is buying it.
    bidder: String,
    /// The bid, in minor units.
    minor: i64,
    /// The idempotency key — the same string for every racer, always.
    key: String,
}

// ── The rulings, asserted the same way for both plugins ─────────────────────────────────────

/// No caller, winner or loser, may be answered by Postgres.
///
/// The universal ruling: it holds for identical races (where nobody should be refused at all) and
/// for conflicting ones (where all but one must be). `crates/api/src/claims.rs` puts this string
/// in a `409` body verbatim, so whatever is asserted here is what a stranger reads.
fn assert_no_caller_saw_the_database(ran: &[Ran], attempt: usize, what: &str) {
    // Counted before it is reported, not asserted caller by caller. In a wide race the number of
    // callers the database answered is the size of the hole — one is a lost retry, thirty-one is
    // every retry — and stopping at the first one throws that number away.
    let leaked: Vec<String> = ran
        .iter()
        .filter_map(|one| refusal(&one.outcome))
        .filter(|text| leaks_the_database(text))
        .collect();
    assert!(
        leaked.is_empty(),
        "attempt {attempt}: {} of {} callers raced {what} and were answered by the database \
         instead of by the domain — `crates/api/src/claims.rs` returns this string as a 409 body, \
         constraint name and all: {}",
        leaked.len(),
        ran.len(),
        leaked[0]
    );
}

/// Everyone who sent the SAME request under the SAME key receives the SAME stored response.
///
/// Exactly one of them did the work; which one is unknowable from here and does not matter. What
/// matters is that no caller is left holding an error for a purchase that succeeded — the state
/// an idempotency key exists to make impossible.
fn assert_all_received_the_stored_response(ran: &[Ran], attempt: usize, what: &str) {
    let width = ran.len();
    let mut answers = Vec::with_capacity(width);
    for (index, one) in ran.iter().enumerate() {
        match &one.outcome {
            Ok(response) => answers.push(response),
            Err(text) => panic!(
                "attempt {attempt}: caller {index} of {width} sent the SAME {what} under the SAME \
                 key — the retry an idempotency key exists for — and was handed an error instead \
                 of the stored response: {text}"
            ),
        }
    }
    for (index, answer) in answers.iter().enumerate().skip(1) {
        assert_eq!(
            *answer, answers[0],
            "attempt {attempt}: caller {index} of {width} sent the same {what} under the same key \
             as caller 0 and got a different answer — a client that cannot tell which of the two \
             is what it bought"
        );
    }
    // Without this, a build that answered every racer `{"outcome":"rejected"}` would satisfy
    // everything above: identical answers, no errors, nobody shown the database. The census
    // below would catch it, but only after this assertion's much clearer failure.
    assert!(
        refusal(&ran[0].outcome).is_none(),
        "attempt {attempt}: all {width} callers agreed, but on a refusal — a {what} every one of \
         them was entitled to have succeed: {:?}",
        answers[0]
    );
}

/// Exactly one caller succeeded, and every other was refused.
fn assert_exactly_one_succeeded(ran: &[Ran], attempt: usize, what: &str) {
    let winners = ran
        .iter()
        .filter(|one| refusal(&one.outcome).is_none())
        .count();
    assert_eq!(
        winners,
        1,
        "attempt {attempt}: {} callers raced {what} under one key and {winners} of them \
         succeeded; the outcomes were {:?}",
        ran.len(),
        ran.iter().map(|one| &one.outcome).collect::<Vec<_>>()
    );
}

// ── Censuses ────────────────────────────────────────────────────────────────────────────────
//
// Everything a race could have created, counted as a whole. Both censuses are keyed on a STEM —
// a unique prefix shared by every fixture in one attempt — so the same query serves a race whose
// callers all name one seller and a race whose callers each name their own.

/// The countable footprint of an auction race.
#[derive(Debug, PartialEq, Eq)]
struct AuctionCensus {
    /// Slots sold by any seller in this attempt.
    slots: i64,
    /// Idempotency claims held under the key. Exactly one, ever.
    claims_on_key: i64,
    /// Ledger entries this key has minted.
    ledger_entries_on_key: i64,
    /// Outbox events published about any seller in this attempt, of every type.
    outbox: i64,
    /// The same events by type — so a type published twice is a red census even when the total
    /// happens to come out right (spec 033).
    outbox_by_type: BTreeMap<String, i64>,
    /// Slots sold ABOVE the floor every listing here starts at — a sale whose bid raised the floor
    /// (the D9 ratchet), which is a change to the listing's terms and publishes `listing.updated`
    /// (spec 033 FR-015).
    ratchets: i64,
}

async fn auction_census(pool: &PgPool, stem: &str, key: &str) -> AuctionCensus {
    AuctionCensus {
        slots: scalar(
            pool,
            "SELECT COUNT(*)::bigint FROM p_auction.slot WHERE seller LIKE $1 || '%'",
            &[stem],
        )
        .await,
        claims_on_key: scalar(
            pool,
            "SELECT COUNT(*)::bigint FROM p_auction.bid_claim WHERE idempotency_key = $1",
            &[key],
        )
        .await,
        ledger_entries_on_key: ledger_entries_on_key(pool, key).await,
        outbox: scalar(
            pool,
            "SELECT COUNT(*)::bigint FROM ever_now_outbox WHERE data->>'seller' LIKE $1 || '%'",
            &[stem],
        )
        .await,
        outbox_by_type: sqlx::query_as::<_, (String, i64)>(
            "SELECT event_type, COUNT(*)::bigint FROM ever_now_outbox
              WHERE data->>'seller' LIKE $1 || '%' GROUP BY event_type",
        )
        .bind(stem)
        .fetch_all(pool)
        .await
        .expect("the outbox by type")
        .into_iter()
        .collect(),
        ratchets: scalar(
            pool,
            "SELECT COUNT(*)::bigint FROM p_auction.slot
              WHERE seller LIKE $1 || '%' AND amount_minor > $2::bigint",
            &[stem, &BID_MINOR.to_string()],
        )
        .await,
    }
}

/// The countable footprint of a ranks race.
#[derive(Debug, PartialEq, Eq)]
struct RanksCensus {
    /// Board rows across every tag in this attempt.
    board_rows: i64,
    /// What those board positions have been paid — the ranking number itself.
    board_paid_minor: i64,
    /// Idempotency claims held under the key. Exactly one, ever.
    claims_on_key: i64,
    /// Ledger entries this key has minted.
    ledger_entries_on_key: i64,
    /// Outbox events published about any tag in this attempt — the tag board's and the global
    /// board's, since a claim publishes to each.
    outbox: i64,
}

async fn ranks_census(pool: &PgPool, stem: &str, key: &str) -> RanksCensus {
    RanksCensus {
        board_rows: scalar(
            pool,
            "SELECT COUNT(*)::bigint FROM p_ranks.claim WHERE tag LIKE $1 || '%'",
            &[stem],
        )
        .await,
        board_paid_minor: scalar(
            pool,
            "SELECT COALESCE(SUM(amount_minor), 0)::bigint FROM p_ranks.claim
             WHERE tag LIKE $1 || '%'",
            &[stem],
        )
        .await,
        claims_on_key: scalar(
            pool,
            "SELECT COUNT(*)::bigint FROM p_ranks.claim_key WHERE idempotency_key = $1",
            &[key],
        )
        .await,
        ledger_entries_on_key: ledger_entries_on_key(pool, key).await,
        outbox: scalar(
            pool,
            "SELECT COUNT(*)::bigint FROM ever_now_outbox WHERE data->>'tag' LIKE $1 || '%'",
            &[stem],
        )
        .await,
    }
}

/// One bid's worth of consequences, whatever the concurrency was.
fn assert_one_bid_happened(census: &AuctionCensus, attempt: usize, width: usize) {
    // Whichever caller won decides whether the floor moved: a winner above the floor raises it,
    // which is one listing change; a winner at the floor changes nothing and publishes none.
    assert!(census.ratchets <= 1, "attempt {attempt}: {census:?}");
    let mut by_type = BTreeMap::from([("time.slot_won".to_owned(), 1)]);
    if census.ratchets > 0 {
        by_type.insert("listing.updated".to_owned(), census.ratchets);
    }
    assert_eq!(
        census,
        &AuctionCensus {
            slots: 1,
            claims_on_key: 1,
            ledger_entries_on_key: LEDGER_ENTRIES_PER_PURCHASE,
            outbox: 1 + census.ratchets,
            outbox_by_type: by_type,
            ratchets: census.ratchets,
        },
        "attempt {attempt}: {width} callers raced one key, so exactly one hour was sold, one key \
         claimed, one capture and one settle posted, and one SLOT_WON published"
    );
}

/// One claim's worth of consequences, whatever the concurrency was.
fn assert_one_claim_happened(census: &RanksCensus, attempt: usize, width: usize) {
    assert_eq!(
        census,
        &RanksCensus {
            board_rows: 1,
            board_paid_minor: CLAIM_MINOR,
            claims_on_key: 1,
            ledger_entries_on_key: LEDGER_ENTRIES_PER_PURCHASE,
            outbox: CLAIM_AUDIENCES,
        },
        "attempt {attempt}: {width} callers raced one key, so exactly one board position was \
         bought at {CLAIM_MINOR} — a board that summed two of them would rank this seller above \
         everyone who paid once, and one claim announces itself to exactly \
         {CLAIM_AUDIENCES} audiences however many callers raced for it"
    );
}

// ── The auction ─────────────────────────────────────────────────────────────────────────────

/// Identical bids racing: every caller gets the stored response, nobody gets an error.
///
/// **This passes today, and the reason is an accident.** `store::lock_listing` takes the seller's
/// row `FOR UPDATE` before the key is looked at, and identical bids name one seller by
/// definition, so they queue and the losers replay. It is here as the regression guard for that
/// accident and as the shape the ranks version of this test fails.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_identical_bids_racing_both_receive_the_stored_response() {
    let Some(pool) = pool(4).await else { return };
    for attempt in 1..=ATTEMPTS {
        identical_bid_race(&pool, 2, attempt).await;
    }
}

/// **The control for the overlap gate**: with the barrier removed and one try, it must refuse.
///
/// `overlapped()` is the only evidence in this file that survives the fix it guards — afterwards
/// a race that overlapped and a race that quietly serialised return identical outcomes, so a
/// green suite says nothing about whether anything actually raced. That makes the gate itself
/// the thing that has to be tested, and the only way to test a detector is to show it firing.
///
/// So: the same race, released [`Release::Staggered`] — one call finished before the next
/// begins, on its own connection still — with the try budget cut to 1 so a retry cannot rescue
/// it. Everything else is identical, and the contract assertions inside still run and still
/// pass, because a serial run must satisfy them. The ONLY thing that changes is the verdict,
/// which must be the refusal.
///
/// A `Result` rather than `#[should_panic]` deliberately: with no `DATABASE_URL` the body
/// returns early and panics for no reason at all, so `#[should_panic]` would report the skip as
/// a failure — and `EVER_NOW_ALLOW_NO_DB` would turn the whole control into a test that passes by
/// not running.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_overlap_gate_refuses_a_race_that_was_released_one_caller_at_a_time() {
    let Some(pool) = pool(4).await else { return };

    let verdict = identical_bid_race_released(&pool, 2, 1, Release::Staggered, 1).await;

    let why = verdict.expect_err(
        "two bids released one at a time cannot have overlapped, so the gate that this whole \
         file rests on must refuse the attempt — it did not, which means it would also accept a \
         race that serialised itself on a loaded runner and prove nothing while reporting green",
    );
    assert!(
        why.contains("failed to overlap in time") && why.contains("can prove nothing"),
        "the refusal must say what was not proved, since it is the only thing a reader of a red \
         run has to go on: {why}"
    );

    // And the other half of a control: the SAME call released together is accepted. Without
    // this, a gate wired to refuse everything would pass the assertions above.
    identical_bid_race_released(&pool, 2, 1, Release::Together, OVERLAP_TRIES)
        .await
        .expect(
            "the same race released together must be accepted — a gate that refuses every race \
             is not a control, it is a broken test",
        );
}

/// The same, thirty-two ways.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn thirty_two_identical_bids_racing_all_receive_the_stored_response() {
    let _lane = wide_lane().lock().await;
    let Some(pool) = pool(u32::try_from(WIDE).expect("a race width fits a u32") + 2).await else {
        return;
    };
    identical_bid_race(&pool, WIDE, 1).await;
}

async fn identical_bid_race(pool: &PgPool, width: usize, attempt: usize) {
    identical_bid_race_released(pool, width, attempt, Release::Together, OVERLAP_TRIES)
        .await
        .unwrap_or_else(|why| panic!("{why}"));
}

/// The body, with the release mode and the try budget named so the control can vary them.
///
/// Every try mints its OWN seller, bidder and key, so the census it takes is about that try and
/// nothing else — a re-race is a fresh race, never a second pass over rows the last one left.
async fn identical_bid_race_released(
    pool: &PgPool,
    width: usize,
    attempt: usize,
    release: Release,
    tries: usize,
) -> Raced {
    for try_number in 1..=tries {
        let seller = unique("same-seller");
        let bidder = unique("same-bidder");
        let key = unique("same-bid-key");
        list_seller(pool, &seller).await;

        let calls = (0..width)
            .map(|_| BidCall {
                seller: seller.clone(),
                bidder: bidder.clone(),
                minor: BID_MINOR,
                key: key.clone(),
            })
            .collect();
        let ran = race_released(pool, calls, bid_once, release).await;

        // BEFORE the overlap verdict, and on every try: a race that serialised must satisfy the
        // identical contract a race that overlapped does. Asserting it only on the try that
        // overlapped would throw away evidence this loop went and fetched.
        assert_no_caller_saw_the_database(&ran, attempt, "an identical bid");
        assert_all_received_the_stored_response(&ran, attempt, "bid");
        assert_one_bid_happened(&auction_census(pool, &seller, &key).await, attempt, width);

        if overlapped(&ran) {
            return Ok(());
        }
        note_missed_overlap("bids", attempt, try_number, tries, width);
    }
    never_overlapped("bids", attempt, tries, width)
}

/// Conflicting bids naming DIFFERENT sellers: the case the per-seller lock cannot see.
///
/// Two bids, one key, differing in nothing but the seller — so they take different listing locks,
/// never meet, and both find the key free. Served serially, the second is refused by the domain
/// in the caller's own vocabulary. Served concurrently, it is refused by
/// `bid_claim_pkey`, and the API hands that string to the caller as a `409` body.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_conflicting_bids_naming_different_sellers_are_refused_by_the_domain() {
    let Some(pool) = pool(4).await else { return };
    for attempt in 1..=ATTEMPTS {
        conflicting_bid_race(&pool, 2, attempt).await;
    }
}

/// The same, eight ways: eight sellers, eight listing locks, one key.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn many_conflicting_bids_naming_different_sellers_leave_one_purchase() {
    let _lane = wide_lane().lock().await;
    let Some(pool) =
        pool(u32::try_from(WIDE_CONFLICTING).expect("a race width fits a u32") + 2).await
    else {
        return;
    };
    conflicting_bid_race(&pool, WIDE_CONFLICTING, 1).await;
}

async fn conflicting_bid_race(pool: &PgPool, width: usize, attempt: usize) {
    for try_number in 1..=OVERLAP_TRIES {
        // One stem, one seller per caller. The census counts by prefix, so it sees every seller
        // in the try and none from any other — including none from the previous try.
        let stem = unique("rival-seller");
        let bidder = unique("rival-bidder");
        let key = unique("rival-bid-key");
        let mut calls = Vec::with_capacity(width);
        for index in 0..width {
            let seller = format!("{stem}-{index}");
            list_seller(pool, &seller).await;
            calls.push(BidCall {
                seller,
                bidder: bidder.clone(),
                minor: BID_MINOR,
                key: key.clone(),
            });
        }

        let ran = race(pool, calls, bid_once).await;

        assert_no_caller_saw_the_database(&ran, attempt, "a conflicting bid");
        assert_exactly_one_succeeded(&ran, attempt, "different sellers");
        assert_one_bid_happened(&auction_census(pool, &stem, &key).await, attempt, width);

        if overlapped(&ran) {
            return;
        }
        note_missed_overlap("bids", attempt, try_number, OVERLAP_TRIES, width);
    }
    panic!(
        "{}",
        never_overlapped("bids", attempt, OVERLAP_TRIES, width).unwrap_err()
    );
}

/// The contrast that names the mechanism: conflicting bids on ONE seller are already safe.
///
/// Same key, same bidder, different amounts — and the same seller, so `store::lock_listing`
/// serialises them and the loser reaches `check_replay` after the winner committed. It is
/// refused, correctly and in the domain's own words. This passes today and must keep passing;
/// paired with the different-seller test above, it says the defect is the missing lock and not
/// conflicting bids as such — which is what stops a fix from being aimed at the wrong thing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_conflicting_bids_naming_the_same_seller_are_already_serialised() {
    let Some(pool) = pool(4).await else { return };
    // Counted rather than asserted per attempt. This test races the SAME seller, so the listing
    // lock genuinely serialises the two calls once the loser reaches it — the windows still
    // overlap, because the loser starts while the winner holds the lock, but a descheduled task
    // can miss that window as easily here as anywhere. One miss is a sample; eight misses is a
    // harness that raced nothing all run, and only the second is worth failing on.
    let mut overlapping_attempts = 0_usize;
    for attempt in 1..=ATTEMPTS {
        let seller = unique("locked-seller");
        let bidder = unique("locked-bidder");
        let key = unique("locked-bid-key");
        list_seller(&pool, &seller).await;

        let calls = vec![
            BidCall {
                seller: seller.clone(),
                bidder: bidder.clone(),
                minor: BID_MINOR,
                key: key.clone(),
            },
            BidCall {
                seller: seller.clone(),
                bidder: bidder.clone(),
                minor: BID_MINOR + 1_000,
                key: key.clone(),
            },
        ];
        let ran = race(&pool, calls, bid_once).await;

        assert_no_caller_saw_the_database(&ran, attempt, "a conflicting bid on one seller");
        assert_exactly_one_succeeded(&ran, attempt, "one seller");
        assert_one_bid_happened(&auction_census(&pool, &seller, &key).await, attempt, 2);
        // Not fatal on a miss, for the reason OVERLAP_TRIES documents — but this attempt is
        // then a serial run wearing a race's name, so it is counted and the loop is required to
        // land the overlap somewhere across its ATTEMPTS.
        if overlapped(&ran) {
            overlapping_attempts += 1;
        } else {
            note_missed_overlap("bids on one seller", attempt, 1, 1, 2);
        }
    }
    assert!(
        overlapping_attempts > 0,
        "none of the {ATTEMPTS} attempts overlapped in time, so this test raced nothing and can \
         prove nothing about the listing lock"
    );
}

// ── The ranks board ─────────────────────────────────────────────────────────────────────────

/// A claim, spelled out so a race can vary exactly one thing about it.
fn claim(seller: &str, tag: &str, key: &str, minor: i64) -> ClaimRequest {
    ClaimRequest {
        seller: seller.to_owned(),
        payer: seller.to_owned(),
        tag: tag.to_owned(),
        locale: String::new(),
        market: "human".to_owned(),
        amount: usd(minor),
        idempotency_key: key.to_owned(),
        rail_ref: None,
    }
}

/// Identical claims racing: every caller must get the stored response.
///
/// The ranks plugin has no equivalent of the listing lock. `replay_of` is a plain `SELECT`, and
/// the `SELECT … FOR UPDATE` that follows it locks nothing when the board row does not exist yet
/// — which is precisely the first claim of the day, the case where two retries are most likely.
/// So both callers pass the key check, both write the board row, and the loser dies on
/// `claim_key_pkey`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_identical_claims_racing_both_receive_the_stored_response() {
    let Some(pool) = pool(4).await else { return };
    for attempt in 1..=ATTEMPTS {
        identical_claim_race(&pool, 2, attempt).await;
    }
}

/// The same, thirty-two ways.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn thirty_two_identical_claims_racing_all_receive_the_stored_response() {
    let _lane = wide_lane().lock().await;
    let Some(pool) = pool(u32::try_from(WIDE).expect("a race width fits a u32") + 2).await else {
        return;
    };
    identical_claim_race(&pool, WIDE, 1).await;
}

async fn identical_claim_race(pool: &PgPool, width: usize, attempt: usize) {
    for try_number in 1..=OVERLAP_TRIES {
        let seller = unique("same-ranker");
        let tag = unique("same-tag");
        let key = unique("same-claim-key");

        let calls = (0..width)
            .map(|_| claim(&seller, &tag, &key, CLAIM_MINOR))
            .collect();
        let ran = race(pool, calls, claim_once).await;

        assert_no_caller_saw_the_database(&ran, attempt, "an identical claim");
        assert_all_received_the_stored_response(&ran, attempt, "claim");
        assert_one_claim_happened(&ranks_census(pool, &tag, &key).await, attempt, width);

        if overlapped(&ran) {
            return;
        }
        note_missed_overlap("claims", attempt, try_number, OVERLAP_TRIES, width);
    }
    panic!(
        "{}",
        never_overlapped("claims", attempt, OVERLAP_TRIES, width).unwrap_err()
    );
}

/// Conflicting claims racing: one wins, the rest are refused by the domain.
///
/// The callers differ in tag, which is a different board and therefore a different row — the
/// ranks analogue of the auction's different sellers. Nothing serialises them, so both reach the
/// key insert and the loser is answered by a unique index rather than by the domain's refusal
/// written for exactly this caller.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_conflicting_claims_racing_are_refused_by_the_domain() {
    let Some(pool) = pool(4).await else { return };
    for attempt in 1..=ATTEMPTS {
        conflicting_claim_race(&pool, 2, attempt).await;
    }
}

/// The same, eight ways: eight boards, one key.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn many_conflicting_claims_racing_leave_one_purchase() {
    let _lane = wide_lane().lock().await;
    let Some(pool) =
        pool(u32::try_from(WIDE_CONFLICTING).expect("a race width fits a u32") + 2).await
    else {
        return;
    };
    conflicting_claim_race(&pool, WIDE_CONFLICTING, 1).await;
}

async fn conflicting_claim_race(pool: &PgPool, width: usize, attempt: usize) {
    for try_number in 1..=OVERLAP_TRIES {
        let seller = unique("rival-ranker");
        let stem = unique("rival-tag");
        let key = unique("rival-claim-key");

        let calls = (0..width)
            .map(|index| claim(&seller, &format!("{stem}-{index}"), &key, CLAIM_MINOR))
            .collect();
        let ran = race(pool, calls, claim_once).await;

        assert_no_caller_saw_the_database(&ran, attempt, "a conflicting claim");
        assert_exactly_one_succeeded(&ran, attempt, "different tags");
        assert_one_claim_happened(&ranks_census(pool, &stem, &key).await, attempt, width);

        if overlapped(&ran) {
            return;
        }
        note_missed_overlap("claims", attempt, try_number, OVERLAP_TRIES, width);
    }
    panic!(
        "{}",
        never_overlapped("claims", attempt, OVERLAP_TRIES, width).unwrap_err()
    );
}

/// Two claims on a FRESH board, under different keys, must both publish the true running total.
///
/// The day's first claim has no row to lock, so before the board-day advisory lock both callers
/// read `standing = 0` and each stored and published `total_today_minor` as its own amount. The
/// database summed correctly the whole time — the number the product SHOWS was the wrong one, on a
/// paid public board and on every `rank.claimed` subscriber's feed.
#[tokio::test]
async fn two_first_claims_of_the_day_publish_the_true_running_total() {
    // Two racers, so two connections plus room for the census read.
    let Some(pool) = pool(4).await else { return };
    let _lane = wide_lane().lock().await;

    let seller = unique("first-claim-seller");
    let tag = unique("first-claim-tag");
    let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(2));
    let amounts = [2_000_i64, 3_000_i64];

    let mut racers = Vec::new();
    for amount in amounts {
        let barrier = std::sync::Arc::clone(&barrier);
        let request = ClaimRequest {
            seller: seller.clone(),
            payer: seller.clone(),
            tag: tag.clone(),
            locale: String::new(),
            market: "human".to_owned(),
            amount: usd(amount),
            idempotency_key: unique("first-claim-key"),
            rail_ref: None,
        };
        let connection = pool.acquire().await.expect("connection");
        racers.push(tokio::spawn(async move {
            barrier.wait().await;
            claim_once(connection, request).await
        }));
    }

    let mut totals = Vec::new();
    for racer in racers {
        let outcome = racer.await.expect("racer");
        let response = outcome.expect("both first claims of a fresh board are legitimate");
        totals.push(
            response["total_today_minor"]
                .as_i64()
                .expect("a claim response carries the board total"),
        );
    }
    totals.sort_unstable();

    // Whoever went first sees their own amount; whoever went second must see the SUM. Before the
    // lock, both saw only their own — the board held 5000 while telling two callers 2000 and 3000.
    let expected_sum: i64 = amounts.iter().sum();
    assert_eq!(
        totals[1], expected_sum,
        "the second claim must publish the board's true total, not its own contribution: {totals:?}"
    );
    assert!(
        totals[0] == amounts[0] || totals[0] == amounts[1],
        "the first claim publishes its own amount: {totals:?}"
    );

    // The control: the row really does hold the sum, so the assertion above is about what was
    // PUBLISHED rather than about the database having lost a claim.
    let stored = scalar(
        &pool,
        "SELECT COALESCE(SUM(amount_minor), 0)::bigint FROM p_ranks.claim
         WHERE seller = $1 AND tag = $2",
        &[&seller, &tag],
    )
    .await;
    assert_eq!(stored, expected_sum, "the board itself holds both claims");
}

// SPDX-License-Identifier: Apache-2.0
//! How fast can the ledger actually accept entries — measured, not inferred.
//!
//! # Why this file exists
//!
//! [`ever_now_ledger::post`] reads the chain's tail with `SELECT … ORDER BY id DESC LIMIT 1 FOR
//! UPDATE`. That row lock is held until the caller's transaction commits, which is exactly what
//! stops two writers building on the same predecessor and forking the hash chain. It also means
//! **every money write in the marketplace serialises against every other one** — auctions, refunds,
//! payouts and (once it exists) every metering settlement pass through the same lock, one at a time.
//!
//! Reading the code identifies this, and labels it *inferred, not
//! measured*. An inference about throughput is a guess with a citation. This file turns it into a
//! number, and — more importantly — into a number that can be **re-measured** when the design
//! changes, so a future claim that batching or sharding helped is evidence rather than optimism.
//!
//! # Running it
//!
//! Ignored by default: it is a measurement, not an assertion about correctness, and a throughput
//! threshold in CI fails on a noisy runner and gets disabled within a week.
//!
//! ```text
//! cargo test -p ever-now-ledger --test throughput -- --ignored --nocapture
//! ```
//!
//! # Reading the result
//!
//! The comparison that matters is **ledger versus control**, not ledger versus itself. The control
//! is an equivalent transaction against a table with no chain lock; it establishes that the harness
//! can actually produce concurrency. Only when the control scales does the ledger's failure to
//! scale mean anything.
//!
//! If ledger throughput *does* scale alongside the control, the inference was wrong and the reading
//! needs correcting — which is an outcome this test is deliberately capable of producing.
//!
//! # A recorded result
//!
//! Release build, local Docker Postgres 17, Windows host, 200 operations per run:
//!
//! ```text
//!  writers │ ledger op/s │ control op/s │  ratio
//! ─────────┼─────────────┼──────────────┼────────
//!        1 │       102.1 │        274.3 │  2.69×
//!        2 │       134.0 │        561.7 │  4.19×
//!        8 │       120.2 │        930.3 │  7.74×
//!       32 │       102.2 │       1084.9 │ 10.62×
//!
//! scaling 1 → best concurrent:  ledger 1.31×   control 3.95×
//! ```
//!
//! **Confirmed.** The control scaled nearly 4×; the ledger did not scale at all, and at 32 writers
//! it had fallen back to its single-writer rate while the control was ten times faster.
//!
//! Two things this does and does not say. The **shape** — writes serialise — is architectural and
//! will reproduce anywhere. The **absolute number** (~100–130/s) is host-specific and dominated by
//! per-transaction round-trip latency on this machine; a server with Postgres on the same host will
//! be far higher. Do not quote the absolute figure as a property of the design. Quote the shape.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::cast_precision_loss,
    reason = "a measurement harness reports to an operator and asserts on nothing"
)]

use std::time::Instant;

use ever_now_core::{Currency, Money, PlatformEntity};
use ever_now_db::{apply as migrate, connect, core_migration_set};
use ever_now_ledger::{NewEntry, Posting, ensure_account, post};
use sqlx::{Acquire, PgPool};

const USD: Currency = Currency::Usd;

/// The launch merchant of record (D66).
fn entity() -> PlatformEntity {
    PlatformEntity::new("ever-technologies-ltd").unwrap()
}

/// Entries per measurement. Small enough to run in seconds, large enough that a single slow
/// transaction does not dominate the mean.
const ENTRIES: usize = 200;

/// Writer counts to compare. 1 is the serial baseline; the rest test whether concurrency helps.
const WRITERS: [usize; 4] = [1, 2, 8, 32];

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        eprintln!("SKIPPED: DATABASE_URL is not set — this measurement requires real Postgres");
        return None;
    };
    // Enough connections that the pool is never the bottleneck being measured; a pool smaller
    // than the writer count would serialise the writers itself and manufacture the very result
    // the test is trying to detect.
    let pool = connect(&url, 64).await.expect("DATABASE_URL unreachable");
    migrate(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    Some(pool)
}

/// Posts one balanced entry in its own transaction, the way real callers do.
async fn post_one(pool: &PgPool, seq: usize, writer: usize) {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");

    let debit = "bench:source";
    let credit = "bench:sink";
    ensure_account(&mut tx, debit, "asset", "USD")
        .await
        .expect("debit account");
    ensure_account(&mut tx, credit, "liability", "USD")
        .await
        .expect("credit account");

    let amount = Money::from_minor(100, USD);
    let entry = NewEntry::new(
        "bench.entry",
        entity(),
        vec![
            Posting::debit(debit, amount),
            Posting::credit(credit, amount).expect("credit"),
        ],
    )
    // Unique per (writer, seq) so a retry or a duplicate is visible rather than silently merged.
    .with_reference(format!("bench-{writer}-{seq}"));

    post(&mut tx, &entry).await.expect("post");
    tx.commit().await.expect("commit");
}

/// Creates the control table: no lock of any kind on its write path.
///
/// # Why a control at all
///
/// Without one, "concurrency did not help" is unfalsifiable — it looks identical whether the chain
/// lock serialises writes or the harness simply cannot generate concurrency (a pool cap, a
/// single-threaded runtime, Docker networking). **The control must scale. If it does not, the
/// harness is broken and the ledger figures mean nothing**, which is why the report bails out
/// rather than drawing a conclusion in that case.
///
/// Deliberately *not* the outbox: `ever_now_outbox` assigns a gapless per-topic sequence under the
/// topic's row lock, so it has serialisation semantics of its own and would make a muddy control.
/// This is the simplest possible concurrent insert, so when it fails to scale the only remaining
/// explanation is the harness.
async fn create_control_table(pool: &PgPool) {
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS bench_control (
             id     BIGSERIAL PRIMARY KEY,
             writer INT NOT NULL,
             seq    INT NOT NULL
         )",
    )
    .execute(pool)
    .await
    .expect("control table");
}

async fn insert_unchained(pool: &PgPool, seq: usize, writer: usize) {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    sqlx::query("INSERT INTO bench_control (writer, seq) VALUES ($1, $2)")
        .bind(i32::try_from(writer).expect("writer fits"))
        .bind(i32::try_from(seq).expect("seq fits"))
        .execute(&mut *tx)
        .await
        .expect("control insert");
    tx.commit().await.expect("commit");
}

/// Runs `ENTRIES` operations spread over `writers` concurrent tasks; returns operations/second.
async fn measure(pool: &PgPool, writers: usize, chained: bool) -> f64 {
    let per_writer = ENTRIES / writers;
    let started = Instant::now();

    let mut handles = Vec::with_capacity(writers);
    for writer in 0..writers {
        let pool = pool.clone();
        handles.push(tokio::spawn(async move {
            for seq in 0..per_writer {
                if chained {
                    post_one(&pool, seq, writer).await;
                } else {
                    insert_unchained(&pool, seq, writer).await;
                }
            }
        }));
    }
    for handle in handles {
        handle.await.expect("writer task");
    }

    let elapsed = started.elapsed().as_secs_f64();
    (per_writer * writers) as f64 / elapsed
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
#[ignore = "measurement, not an assertion — run explicitly with --ignored"]
async fn ledger_write_throughput_under_concurrency() {
    let Some(pool) = pool().await else { return };

    create_control_table(&pool).await;

    // A warm-up pass: the first transaction pays for connection setup and plan caching, and
    // charging that to the serial baseline would flatter every concurrent figure after it.
    let _ = measure(&pool, 1, true).await;

    println!("\n  {ENTRIES} operations per run · each in its own transaction\n");
    println!(
        "  {:>8} │ {:>13} │ {:>13} │ {:>9}",
        "writers", "ledger op/s", "control op/s", "ratio"
    );
    println!("  {:─>9}┼{:─>15}┼{:─>15}┼{:─>11}", "", "", "", "");

    let (mut ledger_serial, mut control_serial) = (0.0_f64, 0.0_f64);
    let (mut ledger_best, mut control_best) = (0.0_f64, 0.0_f64);

    for writers in WRITERS {
        let ledger = measure(&pool, writers, true).await;
        let control = measure(&pool, writers, false).await;
        if writers == 1 {
            ledger_serial = ledger;
            control_serial = control;
        }
        ledger_best = ledger_best.max(ledger);
        control_best = control_best.max(control);
        println!(
            "  {writers:>8} │ {ledger:>13.1} │ {control:>13.1} │ {:>8.2}×",
            control / ledger
        );
    }

    let ledger_scaling = ledger_best / ledger_serial;
    let control_scaling = control_best / control_serial;

    println!("\n  scaling from 1 writer to the best concurrent run:");
    println!("    ledger  (chain-tail FOR UPDATE): {ledger_scaling:.2}×");
    println!("    control (no chain lock):         {control_scaling:.2}×");

    // The control is what makes the ledger result meaningful. Read it FIRST.
    if control_scaling < 2.0 {
        println!(
            "\n  ⚠ INCONCLUSIVE — the control did not scale either ({control_scaling:.2}×). The \
             harness, the pool or the host is the bottleneck, not the chain lock. The ledger \
             figures above prove nothing about serialisation; fix the harness before believing \
             them.\n"
        );
        return;
    }

    println!(
        "\n  {}\n",
        if ledger_scaling < control_scaling / 2.0 {
            "→ CONFIRMED (control scaled, ledger did not): the chain-tail lock serialises writes. \
             Batching settlements into one transaction is mandatory, not an optimisation."
        } else {
            "→ NOT CONFIRMED: ledger writes scaled comparably to the control. Doc 30's inference \
             is wrong and must be corrected — do not leave the stale claim standing."
        }
    );
}

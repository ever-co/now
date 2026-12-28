// SPDX-License-Identifier: Apache-2.0
//! `rail_calls::position` against real Postgres — the READ half of the money-state rule.
//!
//! `crates/db/src/rail_calls.rs`'s own unit tests prove the state→position map exhaustively, over
//! every outcome including the two no `ever_now_rail_call` row can currently hold. They cannot prove
//! the thing this file is for: **that the query actually carries both stored columns into that
//! map**. A `SELECT` that dropped `resolution_kind`, or a row read by the wrong key, is invisible
//! to a pure test and would make every refund mail in the product read one fact stale.
//!
//! So each case here writes a real row and asks the real function, and each absence carries its
//! control in the same test: a state or resolution that maps somewhere else, written by the same
//! helper and read by the same call, so a green assertion cannot be a query that finds nothing.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use ever_now_core::MoneyPosition;
use ever_now_db::{apply, connect, core_migration_set, rail_calls};
use sqlx::{PgConnection, PgPool};
use ulid::Ulid;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — silently skipping the \
             money-state read would make a green run meaningless"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 4)
        .await
        .expect("DATABASE_URL is set but unreachable");
    apply(&pool, &core_migration_set())
        .await
        .expect("core migrations");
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
    format!("money.refund_committed|test:{label}-{nanos}-{seq}")
}

/// Writes one movement in a chosen state, and returns its key.
///
/// `resolved_at` is derived from `resolution_kind` in SQL rather than passed, because
/// `ever_now_rail_call_resolution_pair` requires the two to be null together and a test that could
/// violate that would fail on the constraint instead of on the behaviour.
async fn write_movement(conn: &mut PgConnection, state: &str, resolution: Option<&str>) -> String {
    let key = unique(state);
    sqlx::query(
        "INSERT INTO ever_now_rail_call
             (movement_key, entry_id, entry_ulid, op, rail, plugin, command, state,
              idempotency_key, resolution_kind, resolved_at)
         VALUES ($1, 0, $2, 'refund', 'fake', 'auction', '{}'::jsonb, $3, $2, $4,
                 CASE WHEN $4::text IS NULL THEN NULL ELSE now() END)",
    )
    .bind(&key)
    .bind(Ulid::new().to_string())
    .bind(state)
    .bind(resolution)
    .execute(&mut *conn)
    .await
    .expect("rail call insert");
    key
}

/// A movement nobody has recorded is `Unknown` — an absence, not a success.
///
/// This is the case a caller is most likely to read as "fine": the ledger has booked the refund
/// and the worker has not run yet. `MoneyPosition::Unknown` states the obligation and refuses to
/// state an arrival, which is only possible because the read distinguishes "no row" from "a row
/// saying nothing happened".
#[tokio::test]
async fn a_movement_with_no_row_reads_as_unknown() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let position = rail_calls::position(&mut conn, &unique("never-written"))
        .await
        .expect("position");
    assert_eq!(position, MoneyPosition::Unknown);
}

/// The `state` column reaches the map: a succeeded call is an acceptance, a declined one is not.
///
/// The declined half is the one that matters. A map that read every terminal state as `Accepted`
/// mails **"a refund of $X is on its way back to the card you paid with"** for money that was
/// never returned; the succeeded half beside it is what proves this query can see a difference at
/// all rather than answering `Failed` to everything.
#[tokio::test]
async fn the_state_column_reaches_the_position() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let succeeded = write_movement(&mut conn, rail_calls::STATE_SUCCEEDED, None).await;
    assert_eq!(
        rail_calls::position(&mut conn, &succeeded)
            .await
            .expect("position"),
        MoneyPosition::Accepted
    );

    let declined = write_movement(&mut conn, rail_calls::STATE_DECLINED, None).await;
    assert_eq!(
        rail_calls::position(&mut conn, &declined)
            .await
            .expect("position"),
        MoneyPosition::Failed,
        "a declined refund must never read as one that is on its way"
    );

    let waiting = write_movement(&mut conn, rail_calls::STATE_WAITING, None).await;
    assert_eq!(
        rail_calls::position(&mut conn, &waiting)
            .await
            .expect("position"),
        MoneyPosition::InFlight
    );
}

/// The `resolution_kind` column reaches the map too, and outranks the state beside it.
///
/// Both rows below are `succeeded` — a query that selected only `state` would answer `Accepted`
/// for both and this test would fail on each, which is exactly the drift it is here to catch.
#[tokio::test]
async fn the_resolution_column_reaches_the_position_and_wins() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let settled = write_movement(
        &mut conn,
        rail_calls::STATE_SUCCEEDED,
        Some("refund_settled"),
    )
    .await;
    assert_eq!(
        rail_calls::position(&mut conn, &settled)
            .await
            .expect("position"),
        MoneyPosition::Settled,
        "the rail confirmed arrival, so the position is the arrival"
    );

    let failed = write_movement(
        &mut conn,
        rail_calls::STATE_SUCCEEDED,
        Some("refund_failed"),
    )
    .await;
    assert_eq!(
        rail_calls::position(&mut conn, &failed)
            .await
            .expect("position"),
        MoneyPosition::Failed,
        "a call that succeeded and was later reported failed is FAILED — the terminal fact is the \
         later one, and it is the one the buyer is living with"
    );
}

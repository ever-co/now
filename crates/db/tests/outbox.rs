// SPDX-License-Identifier: Apache-2.0
//! Outbox tests against real Postgres.
//!
//! The property under test is the one the entire real-time layer rests on: **an event exists if
//! and only if the transaction that produced it committed.**

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use ever_now_core::ports::PendingEvent;
use ever_now_db::{OutboxWriter, apply, connect, core_migration_set};
use serde_json::json;
use sqlx::{Acquire, PgPool};

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — silently skipping these would make a green run \
             meaningless"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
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

fn unique_topic(prefix: &str) -> String {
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
    format!("test:{prefix}:{nanos}-{seq}")
}

/// The load-bearing property, stated as a test: a rolled-back transaction publishes nothing.
///
/// If this ever fails, the system can announce a bid that did not happen — and no amount of
/// downstream care recovers from that, because the lie is already on the wire.
#[tokio::test]
async fn a_rolled_back_transaction_publishes_nothing() {
    let Some(pool) = pool().await else { return };
    let topic = unique_topic("rollback");

    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let row = OutboxWriter::append(
        &mut tx,
        &PendingEvent::new(topic.clone(), "time.bid_placed", json!({ "amount": 9_500 })),
    )
    .await
    .expect("append inside the transaction succeeds");
    assert_eq!(row.seq, 1, "the writer assigned a sequence");

    tx.rollback().await.expect("rollback");

    // Nothing must survive: not the event, and not a consumed sequence number.
    let replayed = OutboxWriter::replay(&mut conn, &topic, 0, 100)
        .await
        .expect("replay");
    assert!(
        replayed.is_empty(),
        "a rolled-back event must not be readable"
    );

    let mut tx2 = conn.begin().await.expect("begin");
    let next = OutboxWriter::append(
        &mut tx2,
        &PendingEvent::new(topic.clone(), "time.bid_placed", json!({ "amount": 9_600 })),
    )
    .await
    .expect("append");
    tx2.commit().await.expect("commit");
    assert_eq!(
        next.seq, 1,
        "the rollback must return the sequence number too — no gap"
    );
}

#[tokio::test]
async fn a_committed_event_is_readable_and_replayable() {
    let Some(pool) = pool().await else { return };
    let topic = unique_topic("commit");

    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    for amount in [9_500, 9_600, 9_700] {
        OutboxWriter::append(
            &mut tx,
            &PendingEvent::new(
                topic.clone(),
                "time.bid_placed",
                json!({ "amount": amount }),
            ),
        )
        .await
        .expect("append");
    }
    tx.commit().await.expect("commit");

    let all = OutboxWriter::replay(&mut conn, &topic, 0, 100)
        .await
        .expect("replay");
    assert_eq!(all.len(), 3);
    assert_eq!(
        all.iter().map(|r| r.seq).collect::<Vec<_>>(),
        vec![1, 2, 3],
        "gapless, ascending"
    );

    // A subscriber resuming from seq 1 gets exactly what it missed — the resume contract.
    let gap = OutboxWriter::replay(&mut conn, &topic, 1, 100)
        .await
        .expect("replay");
    assert_eq!(gap.iter().map(|r| r.seq).collect::<Vec<_>>(), vec![2, 3]);
}

/// Sequences are per-topic, so a busy topic cannot advance a quiet one's numbering and a
/// subscriber's resume position means only what it says.
#[tokio::test]
async fn sequences_are_independent_per_topic() {
    let Some(pool) = pool().await else { return };
    let busy = unique_topic("busy");
    let quiet = unique_topic("quiet");

    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    for _ in 0..5 {
        OutboxWriter::append(&mut tx, &PendingEvent::new(busy.clone(), "x", json!({})))
            .await
            .expect("append");
    }
    let first_quiet =
        OutboxWriter::append(&mut tx, &PendingEvent::new(quiet.clone(), "x", json!({})))
            .await
            .expect("append");
    tx.commit().await.expect("commit");

    assert_eq!(
        first_quiet.seq, 1,
        "a quiet topic starts at 1 regardless of a busy neighbour"
    );
}

/// Concurrent writers to one topic must serialise on the counter, never duplicate a sequence.
#[tokio::test]
async fn concurrent_writers_to_one_topic_produce_no_duplicate_sequences() {
    let Some(pool) = pool().await else { return };
    let topic = unique_topic("concurrent");

    let mut handles = Vec::new();
    for amount in 0..10_i64 {
        let pool = pool.clone();
        let topic = topic.clone();
        handles.push(tokio::spawn(async move {
            let mut conn = pool.acquire().await.expect("connection");
            let mut tx = conn.begin().await.expect("begin");
            let row = OutboxWriter::append(
                &mut tx,
                &PendingEvent::new(topic, "time.bid_placed", json!({ "amount": amount })),
            )
            .await
            .expect("append");
            tx.commit().await.expect("commit");
            row.seq
        }));
    }

    let mut seqs = Vec::new();
    for handle in handles {
        seqs.push(handle.await.expect("writer panicked"));
    }
    seqs.sort_unstable();
    assert_eq!(
        seqs,
        (1..=10).collect::<Vec<_>>(),
        "ten writers, ten distinct gapless sequences"
    );
}

#[tokio::test]
async fn dispatch_marks_rows_once() {
    let Some(pool) = pool().await else { return };
    let topic = unique_topic("dispatch");

    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let row = OutboxWriter::append(&mut tx, &PendingEvent::new(topic, "x", json!({})))
        .await
        .expect("append");
    tx.commit().await.expect("commit");

    let first = OutboxWriter::mark_dispatched(&mut conn, &[row.id])
        .await
        .expect("mark");
    assert_eq!(first, 1, "the row was undelivered and is now delivered");

    // Marking again must be a no-op: the dispatcher retries after a crash, and a second delivery
    // must not look like a new event.
    let second = OutboxWriter::mark_dispatched(&mut conn, &[row.id])
        .await
        .expect("mark");
    assert_eq!(
        second, 0,
        "re-marking an already-dispatched row changes nothing"
    );
}

/// Commits two undispatched rows whose heap order is the reverse of their id order, and returns
/// their ids in id order.
///
/// An index scan visits rows by id, a sequential scan by heap position; the two only lock in
/// opposite orders when those differ. Inserting the higher id first almost always puts it first
/// on the page, but the free-space map may hand the second insert an earlier page, so the order is
/// read back from `ctid` rather than assumed, and a pair that did not land reversed is set aside.
async fn two_rows_heap_reversed(pool: &PgPool) -> [String; 2] {
    for _ in 0..20 {
        let topic = unique_topic("lock-order");
        let (a, b) = (ulid::Ulid::new().to_string(), ulid::Ulid::new().to_string());
        let mut tx = pool.begin().await.expect("begin");
        for (seq, id) in [(1_i64, &a), (2, &b)] {
            sqlx::query(
                "INSERT INTO ever_now_outbox (id, topic, seq, event_type, data)
                 VALUES ($1, $2, $3, 'x', '{}')",
            )
            .bind(id)
            .bind(&topic)
            .bind(seq)
            .execute(&mut *tx)
            .await
            .expect("insert");
        }
        tx.commit().await.expect("commit");

        let pair = vec![a, b];
        // Both orders come from the database, so the collation decides "id order" here exactly
        // as it does for the index and for the sort under test.
        let by_id: Vec<String> =
            sqlx::query_scalar("SELECT id FROM ever_now_outbox WHERE id = ANY($1) ORDER BY id")
                .bind(&pair)
                .fetch_all(pool)
                .await
                .expect("id order");
        let by_heap: Vec<String> =
            sqlx::query_scalar("SELECT id FROM ever_now_outbox WHERE id = ANY($1) ORDER BY ctid")
                .bind(&pair)
                .fetch_all(pool)
                .await
                .expect("heap order");
        if by_heap.iter().rev().eq(by_id.iter()) {
            return [by_id[0].clone(), by_id[1].clone()];
        }
        sqlx::query("UPDATE ever_now_outbox SET dispatched_at = now() WHERE id = ANY($1)")
            .bind(&pair)
            .execute(pool)
            .await
            .expect("set the pair aside");
    }
    panic!("twenty pairs never landed in reverse heap order; this test cannot set up its race");
}

/// Waits until `pid` is blocked on a lock, so the next step of a race starts from a known state.
async fn until_waiting_on_a_lock(pool: &PgPool, pid: i32) {
    for _ in 0..200 {
        let waiting: Option<String> =
            sqlx::query_scalar("SELECT wait_event_type FROM pg_stat_activity WHERE pid = $1")
                .bind(pid)
                .fetch_optional(pool)
                .await
                .expect("pg_stat_activity")
                .flatten();
        if waiting.as_deref() == Some("Lock") {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("backend {pid} never blocked on the row lock it was set up to wait for");
}

async fn backend_pid(conn: &mut sqlx::PgConnection) -> i32 {
    sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(conn)
        .await
        .expect("pid")
}

/// Plans `SELECT … WHERE id = ANY($1)` on `conn` and returns the plan text.
async fn scan_plan(conn: &mut sqlx::PgConnection, ids: &[String]) -> String {
    let lines: Vec<String> = sqlx::query_scalar(
        "EXPLAIN SELECT id FROM ever_now_outbox WHERE id = ANY($1) AND dispatched_at IS NULL",
    )
    .bind(ids)
    .fetch_all(&mut *conn)
    .await
    .expect("explain");
    lines.join("\n")
}

/// Two dispatchers marking the same rows must not deadlock, whatever plan each statement gets.
///
/// Every API pod runs a dispatcher over the one outbox, and the plan of the marking statement
/// moves with the batch size and the table (an Index Scan for a few ids, a Bitmap Heap Scan for a
/// full batch, an Index Scan again once the generic plan kicks in). This pins two sessions to the
/// two orders — one by index, one by heap, over two rows stored in reverse — and makes each reach
/// the contested row at a known moment:
///
/// 1. a third session holds the lower id;
/// 2. the index-ordered marker waits on it, holding nothing;
/// 3. the heap-ordered marker takes the higher id, then waits on the lower;
/// 4. the third session lets go.
///
/// Locking as the scan visits, step 4 hands the lower id to the index-ordered marker, which then
/// waits on the higher id the heap-ordered one holds: `deadlock detected`, deterministically.
/// Locking in id order, the heap-ordered marker reaches for the lower id first and holds nothing
/// while it waits, so one marker marks both rows and the other marks none.
#[tokio::test]
async fn two_markers_on_opposite_scan_orders_do_not_deadlock() {
    let Some(pool) = pool().await else { return };
    let [lower, higher] = two_rows_heap_reversed(&pool).await;
    let ids = [lower.clone(), higher.clone()];
    let ulids: Vec<ulid::Ulid> = ids
        .iter()
        .map(|id| ulid::Ulid::from_string(id).expect("ulid"))
        .collect();

    // Planner settings stay on a connection, so these never return to the shared pool.
    let mut by_index = pool.acquire().await.expect("connection").detach();
    let mut by_heap = pool.acquire().await.expect("connection").detach();
    let mut holder = pool.acquire().await.expect("connection").detach();
    sqlx::raw_sql(
        "SET enable_seqscan = off; SET enable_bitmapscan = off; SET enable_indexonlyscan = off;",
    )
    .execute(&mut by_index)
    .await
    .expect("pin the index order");
    sqlx::raw_sql(
        "SET enable_indexscan = off; SET enable_indexonlyscan = off; \
         SET enable_bitmapscan = off; SET synchronize_seqscans = off;",
    )
    .execute(&mut by_heap)
    .await
    .expect("pin the heap order");

    // The control: the two sessions really do scan these rows in opposite orders. Without it a
    // planner that ignored the settings would let this test pass on the old statement too.
    let index_plan = scan_plan(&mut by_index, &ids).await;
    assert!(index_plan.contains("Index Scan"), "{index_plan}");
    let heap_plan = scan_plan(&mut by_heap, &ids).await;
    assert!(heap_plan.contains("Seq Scan"), "{heap_plan}");

    let index_pid = backend_pid(&mut by_index).await;
    let heap_pid = backend_pid(&mut by_heap).await;

    let mut held = holder.begin().await.expect("begin");
    sqlx::query("SELECT id FROM ever_now_outbox WHERE id = $1 FOR UPDATE")
        .bind(&lower)
        .execute(&mut *held)
        .await
        .expect("hold the lower id");

    let marks = ulids.clone();
    let index_marker =
        tokio::spawn(async move { OutboxWriter::mark_dispatched(&mut by_index, &marks).await });
    until_waiting_on_a_lock(&pool, index_pid).await;

    let marks = ulids.clone();
    let heap_marker =
        tokio::spawn(async move { OutboxWriter::mark_dispatched(&mut by_heap, &marks).await });
    until_waiting_on_a_lock(&pool, heap_pid).await;

    held.commit().await.expect("let go");

    let within = std::time::Duration::from_secs(30);
    let by_index_marked = tokio::time::timeout(within, index_marker)
        .await
        .expect("the index-ordered marker finished")
        .expect("task");
    let by_heap_marked = tokio::time::timeout(within, heap_marker)
        .await
        .expect("the heap-ordered marker finished")
        .expect("task");
    let (by_index_marked, by_heap_marked) = match (by_index_marked, by_heap_marked) {
        (Ok(a), Ok(b)) => (a, b),
        (a, b) => panic!("a marker failed: index-ordered {a:?}, heap-ordered {b:?}"),
    };
    assert_eq!(
        by_index_marked + by_heap_marked,
        2,
        "each row is marked exactly once between the two"
    );

    let left: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ever_now_outbox WHERE id = ANY($1) AND dispatched_at IS NULL",
    )
    .bind(&ids[..])
    .fetch_one(&pool)
    .await
    .expect("count");
    assert_eq!(left, 0, "both rows are marked");
}

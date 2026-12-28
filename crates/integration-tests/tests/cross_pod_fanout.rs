// SPDX-License-Identifier: Apache-2.0
//! Every API pod's subscribers get every committed event, whichever pod's dispatcher marked it.
//!
//! Each pod owns a process-local hub, and a row is marked by exactly one dispatcher. When the
//! marking pod was also the only publisher, a visitor whose stream sat on another pod never saw the
//! event while the page went on calling itself live. With two pods, of ten
//! committed events one pod's stream could receive nine and the other's four.
//!
//! Here two "pods" — a hub, a relay and a dispatcher each, wired as `main.rs` wires them — share one
//! real database, and the tests assert what a visitor on either pod sees: every event, once, in
//! sequence order; and when a pod's listener drops, an explicit resync rather than silence.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ever_now_core::ports::PendingEvent;
use ever_now_db::{
    ListenSettings, OutboxWriter, PgAnnouncements, PgOutboxSource, apply, connect,
    core_migration_set,
};
use ever_now_realtime::{Delivery, Dispatcher, Hub, Relay, Subscriber};
use serde_json::json;
use sqlx::{Acquire, PgPool};
use ulid::Ulid;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — a silently skipped \
             multi-pod test is the most misleading kind of green"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — this test requires real Postgres");
        return None;
    };
    let pool = connect(&url, 16)
        .await
        .expect("DATABASE_URL is set but unreachable");
    apply(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    Some(pool)
}

fn unique(prefix: &str) -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("test:{prefix}:{nanos}-{seq}")
}

/// One API process: its hub, its relay (listening before anything is dispatched, as in
/// `main.rs`), and its own dispatcher.
struct Pod {
    hub: Hub,
    dispatcher: Dispatcher<Arc<PgOutboxSource>>,
    /// The listener connection's `application_name`, so a test can find and kill it.
    listener: String,
    cancel: tokio_util::sync::CancellationToken,
}

impl Pod {
    async fn start(pool: &PgPool) -> Self {
        let hub = Hub::new();
        let listener = unique("relay");
        let settings = ListenSettings {
            application_name: listener.clone(),
            ..ListenSettings::default()
        };
        let feed = PgAnnouncements::connect(pool.clone(), settings)
            .await
            .expect("the relay listens");
        let cancel = tokio_util::sync::CancellationToken::new();
        tokio::spawn(Relay::new(feed, hub.clone()).run(cancel.clone()));
        Self {
            hub,
            dispatcher: Dispatcher::new(Arc::new(PgOutboxSource::new(pool.clone()))),
            listener,
            cancel,
        }
    }

    /// Runs this pod's dispatcher until a pass reads nothing. Bounded, so a database that refills
    /// as fast as it drains fails the test instead of hanging it.
    async fn drain(&self) {
        for _ in 0..1_000 {
            if self.dispatcher.run_once().await.expect("pass").read == 0 {
                return;
            }
        }
        panic!("the outbox never drained");
    }
}

impl Drop for Pod {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// Commits one public event per transaction on `topic`, as separate domain changes would.
async fn commit(pool: &PgPool, topic: &str, n: u64) {
    let mut conn = pool.acquire().await.expect("connection");
    for amount in 0..n {
        let mut tx = conn.begin().await.expect("begin");
        OutboxWriter::append(
            &mut tx,
            &PendingEvent::new(
                topic.to_owned(),
                "rank.claimed",
                json!({ "amount_minor": amount }),
            ),
        )
        .await
        .expect("append");
        tx.commit().await.expect("commit");
    }
}

/// Reads `n` events off a subscription, failing on a gap or a lag, and returns `(seq, id)` pairs.
async fn receive(subscriber: &mut Subscriber, n: usize, pod: &str) -> Vec<(u64, Ulid)> {
    let mut got = Vec::with_capacity(n);
    while got.len() < n {
        match tokio::time::timeout(Duration::from_secs(10), subscriber.recv()).await {
            Ok(Some(Delivery::Event(event))) => got.push((event.seq, event.id)),
            Ok(other) => panic!("pod {pod}: expected an event, got {other:?} after {got:?}"),
            Err(elapsed) => panic!(
                "pod {pod} received {} of {n} events; the rest never came ({elapsed}): {got:?}",
                got.len()
            ),
        }
    }
    got
}

/// How many events the racing test writes while both dispatchers run.
const EVENTS: u64 = 60;

/// Runs a pod's dispatcher until the writer is done and a pass then finds nothing.
async fn race(pod: &Pod, done: &AtomicBool) {
    loop {
        let finished = done.load(Ordering::Acquire);
        let pass = pod.dispatcher.run_once().await.expect("pass");
        if pass.read == 0 {
            if finished {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

/// Nothing more arrives on `subscriber` for a short while.
async fn quiet(subscriber: &mut Subscriber, pod: &str) {
    let more = tokio::time::timeout(Duration::from_millis(500), subscriber.recv()).await;
    assert!(more.is_err(), "pod {pod} received more: {more:?}");
}

/// A visitor on a pod whose dispatcher did no work at all still sees every event the other pod's
/// dispatcher marked. Before the relay, pod B's subscriber received none of them.
#[tokio::test]
async fn events_one_pod_marked_reach_a_subscriber_on_the_other_pod() {
    let Some(pool) = pool().await else { return };
    let topic = unique("cross-pod");
    let a = Pod::start(&pool).await;
    let b = Pod::start(&pool).await;
    let mut on_a = a.hub.subscribe(&topic);
    let mut on_b = b.hub.subscribe(&topic);

    commit(&pool, &topic, 3).await;
    a.drain().await; // pod B's dispatcher never runs

    let seen_a = receive(&mut on_a, 3, "A").await;
    let seen_b = receive(&mut on_b, 3, "B").await;
    assert_eq!(
        seen_a.iter().map(|(seq, _)| *seq).collect::<Vec<_>>(),
        vec![1, 2, 3]
    );
    assert_eq!(
        seen_b, seen_a,
        "both pods saw the same events, in the same order"
    );
    quiet(&mut on_a, "A").await;
    quiet(&mut on_b, "B").await;
}

/// Both dispatchers racing over the same rows while they are written: each pod's subscriber gets
/// every event exactly once, in sequence order — the pod that dispatched a row and also hears it
/// announced publishes it once, and a row both dispatchers read is announced by the one that
/// marked it.
#[tokio::test]
async fn two_racing_dispatchers_give_every_subscriber_each_event_once_in_order() {
    let Some(pool) = pool().await else { return };
    let topic = unique("race");
    let a = Pod::start(&pool).await;
    let b = Pod::start(&pool).await;
    let mut on_a = a.hub.subscribe(&topic);
    let mut on_b = b.hub.subscribe(&topic);

    let done = AtomicBool::new(false);
    let write = async {
        commit(&pool, &topic, EVENTS).await;
        done.store(true, Ordering::Release);
    };
    tokio::join!(race(&a, &done), race(&b, &done), write);

    let n = usize::try_from(EVENTS).expect("small");
    let seen_a = receive(&mut on_a, n, "A").await;
    let seen_b = receive(&mut on_b, n, "B").await;
    let in_order: Vec<u64> = (1..=EVENTS).collect();
    assert_eq!(
        seen_a.iter().map(|(seq, _)| *seq).collect::<Vec<_>>(),
        in_order
    );
    assert_eq!(
        seen_b, seen_a,
        "both pods saw the same events, once each, in order"
    );
    quiet(&mut on_a, "A").await;
    quiet(&mut on_b, "B").await;
}

/// A pod whose database listener is killed tells its streams to resynchronise — never silence —
/// and then hears again without a restart. The other pod, whose listener was untouched, tells its
/// streams nothing and misses nothing.
#[tokio::test]
async fn a_pod_whose_listener_drops_tells_its_streams_and_then_hears_again() {
    let Some(pool) = pool().await else { return };
    let topic = unique("listener-drop");
    let a = Pod::start(&pool).await;
    let b = Pod::start(&pool).await;
    let mut on_a = a.hub.subscribe(&topic);
    let mut on_b = b.hub.subscribe(&topic);

    commit(&pool, &topic, 1).await;
    a.drain().await;
    receive(&mut on_b, 1, "B").await;

    let killed: i64 = sqlx::query_scalar(
        "SELECT count(pg_terminate_backend(pid)) FROM pg_stat_activity WHERE application_name = $1",
    )
    .bind(&b.listener)
    .fetch_one(&pool)
    .await
    .expect("terminate");
    assert_eq!(killed, 1, "pod B's listener was found by its name");

    // Committed while pod B's listener is down or coming back: it may be heard or not, and either
    // way the stream must be told.
    commit(&pool, &topic, 1).await;
    a.drain().await;
    match tokio::time::timeout(Duration::from_secs(10), on_b.recv()).await {
        Ok(Some(Delivery::Gap)) => {}
        other => panic!("pod B's stream was not told to resynchronise: {other:?}"),
    }

    commit(&pool, &topic, 1).await;
    a.drain().await;
    let mut after_gap = Vec::new();
    while !after_gap.contains(&3) {
        match tokio::time::timeout(Duration::from_secs(10), on_b.recv()).await {
            Ok(Some(Delivery::Event(event))) => after_gap.push(event.seq),
            other => panic!("pod B did not hear again: {other:?} after {after_gap:?}"),
        }
    }
    assert!(
        after_gap == vec![3] || after_gap == vec![2, 3],
        "after the gap, only events after the last one seen, once each: {after_gap:?}"
    );

    // The control: pod A was never interrupted, so it saw everything and was told nothing.
    let seen_a = receive(&mut on_a, 3, "A").await;
    assert_eq!(
        seen_a.iter().map(|(seq, _)| *seq).collect::<Vec<_>>(),
        vec![1, 2, 3]
    );
    quiet(&mut on_a, "A").await;
}

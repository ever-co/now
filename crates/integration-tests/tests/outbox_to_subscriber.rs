// SPDX-License-Identifier: Apache-2.0
//! End-to-end: a committed database transaction reaches a live subscriber.
//!
//! Every piece of the real-time chain has its own unit tests. This asserts the property those
//! tests cannot: that the pieces are wired together correctly, against real Postgres.
//!
//! ```text
//! transaction commits ──► outbox row ──► dispatcher marks + announces ──► relay ──► hub ──► subscriber
//! ```
//!
//! The fixture is a **shipped** event type rather than an invented one, because the dispatcher
//! projects what it publishes (D74 §2.14): an unclassified type crosses as a bare envelope, so a
//! made-up type here would assert nothing about whether the facts travel. Using `time.slot_won`
//! also lets the first test carry the other half of that property — the buyer's account id is in
//! the committed row and not on the hub — against the real wiring rather than a fake source.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::Arc;

use ever_now_core::ports::PendingEvent;
use ever_now_db::{
    ListenSettings, OutboxWriter, PgAnnouncements, PgOutboxSource, apply, connect,
    core_migration_set,
};
use ever_now_realtime::{Delivery, Dispatcher, Hub, Relay};
use serde_json::json;
use sqlx::{Acquire, PgPool};

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — a silently skipped end-to-end test is the most \
             misleading kind of green"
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

/// One API process as `main.rs` wires it: a hub, a relay that hears every row any dispatcher marks,
/// and this process's own dispatcher.
///
/// The tests in this file run at once, each with its own pod over the one database, so whichever
/// pod's dispatcher marks a row, every pod's relay publishes it — which is the property the
/// deployment depends on, exercised here for free.
struct Pod {
    hub: Hub,
    dispatcher: Dispatcher<Arc<PgOutboxSource>>,
    cancel: tokio_util::sync::CancellationToken,
}

impl Pod {
    async fn start(pool: &PgPool) -> Self {
        let hub = Hub::new();
        let feed = PgAnnouncements::connect(pool.clone(), ListenSettings::default())
            .await
            .expect("the relay listens");
        let cancel = tokio_util::sync::CancellationToken::new();
        tokio::spawn(Relay::new(feed, hub.clone()).run(cancel.clone()));
        Self {
            hub,
            dispatcher: Dispatcher::new(Arc::new(PgOutboxSource::new(pool.clone()))),
            cancel,
        }
    }
}

impl Drop for Pod {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// Runs dispatcher passes until one reads nothing, and returns how many rows they read in all.
///
/// One pass reads at most `BATCH_SIZE` rows, oldest first, and a shared test database holds the
/// undispatched rows of every test that wrote events without running a dispatcher — hundreds after
/// a workspace run. A single pass then drains only the oldest of them and never reaches this
/// test's own row, which is a timeout that has nothing to do with delivery. Bounded, so a database
/// that refills as fast as it drains fails the test instead of hanging it.
async fn drain<S: ever_now_core::OutboxSource>(dispatcher: &Dispatcher<S>) -> usize {
    let mut read = 0;
    for _ in 0..1_000 {
        let pass = dispatcher.run_once().await.expect("pass");
        if pass.read == 0 {
            return read;
        }
        read += pass.read;
    }
    panic!("the outbox never drained: something keeps writing faster than one dispatcher reads");
}

/// A sale as the auction engine commits it: the public facts and the buyer's account id together.
fn sale(amount_minor: i64) -> serde_json::Value {
    json!({
        "seller": "maria",
        "buyer": "01M1AKS5P05AQT31GFFXQA9SCS",
        "amount_minor": amount_minor,
        "currency": "USD",
        "escrow": false,
        "slot": { "start": "2026-08-29T13:00:00Z", "end": "2026-08-29T13:30:00Z" },
    })
}

#[tokio::test]
async fn a_committed_bid_reaches_a_live_subscriber() {
    let Some(pool) = pool().await else { return };
    let topic = unique_topic("e2e");

    let pod = Pod::start(&pool).await;
    let mut subscriber = pod.hub.subscribe(&topic);

    // Drain anything another test left behind, so the assertions below are about this test only.
    // Deliberately not asserted: a shared database makes "idle" a property of the whole suite,
    // and an assertion that can only be true is worse than none.
    drain(&pod.dispatcher).await;

    // A sale is committed: domain change and event in one transaction.
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let row = OutboxWriter::append(
        &mut tx,
        &PendingEvent::new(topic.clone(), "time.slot_won", sale(9_600)),
    )
    .await
    .expect("append");
    tx.commit().await.expect("commit");
    assert_eq!(
        row.data["buyer"], "01M1AKS5P05AQT31GFFXQA9SCS",
        "the committed row names the buyer — the notification fan-out reads it from here"
    );

    // A dispatcher moves it — this pod's, or another test's that got there first, which is the
    // multi-pod case — and the subscriber sees it.
    drain(&pod.dispatcher).await;

    let delivery = tokio::time::timeout(std::time::Duration::from_secs(5), subscriber.recv())
        .await
        .expect("the event must arrive promptly")
        .expect("a delivery");

    match delivery {
        Delivery::Event(event) => {
            assert_eq!(
                event.id, row.id,
                "the same event, carrying the same idempotency key"
            );
            assert_eq!(event.topic, topic);
            assert_eq!(event.event_type, "time.slot_won");
            assert_eq!(event.data["amount_minor"], 9_600);
            assert_eq!(event.data["slot"]["start"], "2026-08-29T13:00:00Z");
            // The other half of the same wiring: what the subscriber gets is the projection, and
            // the identity the committed row asserts above stopped at the dispatcher.
            assert!(
                event.data.get("buyer").is_none(),
                "the buyer's account id reached the hub: {}",
                event.data
            );
        }
        Delivery::Lagged { skipped } => panic!("expected the sale event, but lagged by {skipped}"),
        Delivery::Gap => panic!("expected the sale event, but the relay reported a gap"),
    }
}

/// The negative half, end to end: a bid that rolls back must never reach a subscriber.
///
/// This is the property the whole outbox design exists for, tested across every layer at once
/// rather than at the database boundary alone.
#[tokio::test]
async fn a_rolled_back_bid_never_reaches_a_subscriber() {
    let Some(pool) = pool().await else { return };
    let topic = unique_topic("e2e-rollback");

    let pod = Pod::start(&pool).await;
    let mut subscriber = pod.hub.subscribe(&topic);

    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    OutboxWriter::append(
        &mut tx,
        &PendingEvent::new(topic.clone(), "time.slot_won", sale(9_600)),
    )
    .await
    .expect("append");
    tx.rollback().await.expect("rollback");

    drain(&pod.dispatcher).await;

    // A control alongside the assertion: after proving nothing arrived, commit a real event and
    // prove the same subscriber DOES receive that one. Otherwise "nothing arrived" could equally
    // mean the subscriber was never wired up.
    let quiet =
        tokio::time::timeout(std::time::Duration::from_millis(300), subscriber.recv()).await;
    assert!(quiet.is_err(), "a rolled-back bid must never be delivered");

    let mut tx2 = conn.begin().await.expect("begin");
    OutboxWriter::append(
        &mut tx2,
        &PendingEvent::new(topic.clone(), "time.slot_won", sale(9_700)),
    )
    .await
    .expect("append");
    tx2.commit().await.expect("commit");
    drain(&pod.dispatcher).await;

    let delivery = tokio::time::timeout(std::time::Duration::from_secs(5), subscriber.recv())
        .await
        .expect("the control event must arrive — otherwise the silence above proved nothing")
        .expect("a delivery");
    match delivery {
        Delivery::Event(event) => assert_eq!(event.data["amount_minor"], 9_700),
        Delivery::Lagged { skipped } => {
            panic!("expected the control event, but lagged by {skipped}")
        }
        Delivery::Gap => panic!("expected the control event, but the relay reported a gap"),
    }
}

/// A listing change as the auction plugin commits it: the whole listing, and the names of what moved.
fn listing_change(changed: &[&str]) -> serde_json::Value {
    json!({
        "schema_version": 1, "seller": "maria", "seller_handle": "maria", "workspace_id": null,
        "listing": { "block_nanos": "3600000000000", "floor_minor": 8_000, "currency": "USD",
                     "pending_floor_minor": 5_000, "lead_offset_nanos": "0", "escrow": true,
                     "paused": false, "start_rule": "queue" },
        "changed": changed, "source": "console", "version": "4f1c0a9be27d3c55",
        "updated_at": "2026-10-31T09:12:44Z",
    })
}

/// End to end: a change of the private pending floor reset alone
/// crosses nothing to a public subscriber — not a payload, not an envelope — and a change that
/// moved a public term crosses with only the public names in `changed`. The second is the control:
/// the subscriber is wired, and a listing change does reach it.
#[tokio::test]
async fn a_private_listing_change_crosses_nothing_and_a_public_one_crosses_narrowed() {
    let Some(pool) = pool().await else { return };
    let topic = unique_topic("e2e-listing");
    let pod = Pod::start(&pool).await;
    let mut subscriber = pod.hub.subscribe(&topic);
    drain(&pod.dispatcher).await;

    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let private = OutboxWriter::append(
        &mut tx,
        &PendingEvent::new(
            topic.clone(),
            "listing.updated",
            listing_change(&["pending_floor_minor"]),
        ),
    )
    .await
    .expect("append");
    let public = OutboxWriter::append(
        &mut tx,
        &PendingEvent::new(
            topic.clone(),
            "listing.updated",
            listing_change(&["floor_minor", "pending_floor_minor"]),
        ),
    )
    .await
    .expect("append");
    tx.commit().await.expect("commit");
    drain(&pod.dispatcher).await;

    let delivery = tokio::time::timeout(std::time::Duration::from_secs(5), subscriber.recv())
        .await
        .expect("the public change must arrive promptly")
        .expect("a delivery");
    match delivery {
        Delivery::Event(event) => {
            assert_ne!(event.id, private.id, "the private-only change crossed");
            assert_eq!(event.id, public.id);
            assert_eq!(
                event.data["changed"],
                json!(["floor_minor"]),
                "{}",
                event.data
            );
            assert_eq!(event.data["listing"]["floor_minor"], 8_000);
            assert!(
                event.data["listing"].get("pending_floor_minor").is_none(),
                "{}",
                event.data
            );
        }
        Delivery::Lagged { skipped } => panic!("lagged by {skipped}"),
        Delivery::Gap => panic!("the relay reported a gap"),
    }
    let quiet =
        tokio::time::timeout(std::time::Duration::from_millis(300), subscriber.recv()).await;
    assert!(quiet.is_err(), "something more crossed: {quiet:?}");
}

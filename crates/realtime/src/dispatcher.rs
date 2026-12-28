// SPDX-License-Identifier: Apache-2.0
//! The dispatcher — it claims committed outbox rows and announces them; it publishes nothing.
//!
//! Every API process runs one. A pass reads undelivered rows and marks them, and the marking
//! announces exactly the rows it changed to every process ([`OutboxSource::mark_dispatched`]); each
//! process's [`Relay`](crate::Relay) hears the announcement and publishes into its own hub. So
//! whichever dispatcher wins a row, every hub gets it — once, because only the winning statement
//! announces it.
//!
//! # Why the dispatcher does not publish what it read
//!
//! Publishing on read alone would make the marking pod the only pod whose hub sees the row: with
//! two pods, one pod's streams would miss every event the other pod marked. Publishing on read as
//! well as on announcement would add a second path whose order differs from the first — a pod could
//! publish a later event it read before an earlier one it heard — so there is one path.
//!
//! # Delivery semantics: committed, then announced, then published everywhere
//!
//! The announcement commits with the marking or not at all, so a row is never marked unannounced. A
//! process that misses an announcement — its listener dropped — cannot vouch for continuity, and its
//! relay tells its subscribers to resynchronise rather than letting them go on calling a stale page
//! current.

use std::time::Duration;

use ever_now_core::OutboxSource;
use tracing::{debug, warn};

/// How many rows one pass may claim. Bounds both the query and the burst a slow subscriber sees.
pub const BATCH_SIZE: i64 = 128;

/// What one pass did. Returned so callers — and tests — can assert progress rather than infer it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PassReport {
    /// Events read from the source.
    pub read: usize,
    /// Rows this pass marked delivered, and so announced. Fewer than `read` when another process's
    /// dispatcher marked some of them first.
    pub marked: u64,
}

impl PassReport {
    /// Whether the pass found nothing to do.
    #[must_use]
    pub const fn is_idle(&self) -> bool {
        self.read == 0
    }
}

/// Claims committed events from the outbox and announces them.
pub struct Dispatcher<S: OutboxSource> {
    source: S,
}

impl<S: OutboxSource> Dispatcher<S> {
    /// Builds a dispatcher over a source.
    pub const fn new(source: S) -> Self {
        Self { source }
    }

    /// Runs one pass: read a batch, mark it delivered (which announces it).
    ///
    /// # Errors
    /// Propagates a source failure. A failed marking leaves the rows undelivered and unannounced,
    /// so the next pass claims them again.
    pub async fn run_once(&self) -> ever_now_core::Result<PassReport> {
        let events = self.source.undispatched(BATCH_SIZE).await?;
        if events.is_empty() {
            return Ok(PassReport::default());
        }
        let ids: Vec<ulid::Ulid> = events.iter().map(|event| event.id).collect();
        let marked = self.source.mark_dispatched(&ids).await?;
        let report = PassReport {
            read: ids.len(),
            marked,
        };
        debug!(?report, "dispatcher pass");
        Ok(report)
    }

    /// Runs until cancelled, sleeping `idle_delay` whenever there is nothing to do.
    ///
    /// A failed pass is logged and retried after the same delay rather than ending the loop: the
    /// dispatcher going quietly missing would stop every live surface in the product while every
    /// health check stayed green.
    pub async fn run(&self, idle_delay: Duration, cancel: tokio_util::sync::CancellationToken) {
        loop {
            if cancel.is_cancelled() {
                return;
            }

            let idle = match self.run_once().await {
                Ok(report) => report.is_idle(),
                Err(error) => {
                    warn!(%error, "dispatcher pass failed; retrying");
                    true
                }
            };

            if idle {
                tokio::select! {
                    () = tokio::time::sleep(idle_delay) => {},
                    () = cancel.cancelled() => return,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use ever_now_core::{Announcement, Announcements, Event, EverNowError, OutboxSource};
    use serde_json::json;
    use time::macros::datetime;
    use ulid::Ulid;

    use super::{Dispatcher, PassReport};
    use crate::hub::{Delivery, Hub};
    use crate::relay::Relay;

    /// An in-memory outbox and its announcement channel — the reason both are ports: the
    /// dispatcher and the relay are testable with no database in the build graph.
    #[derive(Default)]
    struct FakeOutbox {
        pending: Mutex<Vec<Event>>,
        announced: Arc<Mutex<VecDeque<Announcement>>>,
        fail_next_read: Mutex<bool>,
    }

    impl FakeOutbox {
        fn push(&self, topic: &str, seq: u64) -> Ulid {
            let id = Ulid::new();
            self.pending.lock().expect("lock").push(Event::new(
                id,
                seq,
                topic,
                "time.bid_placed",
                datetime!(2026-08-29 12:00:00 UTC),
                json!({ "amount": 9_500 }),
            ));
            id
        }

        /// A listener on this outbox, as another process would have.
        fn listener(&self) -> Listener {
            Listener(Arc::clone(&self.announced))
        }
    }

    #[async_trait]
    impl OutboxSource for FakeOutbox {
        async fn undispatched(&self, limit: i64) -> ever_now_core::Result<Vec<Event>> {
            if std::mem::replace(&mut *self.fail_next_read.lock().expect("lock"), false) {
                return Err(EverNowError::Upstream {
                    service: "outbox".into(),
                    message: "connection reset".into(),
                });
            }
            let pending = self.pending.lock().expect("lock");
            let take = usize::try_from(limit.max(0)).unwrap_or(usize::MAX);
            Ok(pending.iter().take(take).cloned().collect())
        }

        async fn mark_dispatched(&self, ids: &[Ulid]) -> ever_now_core::Result<u64> {
            let mut pending = self.pending.lock().expect("lock");
            let (marked, kept): (Vec<Event>, Vec<Event>) =
                pending.drain(..).partition(|event| ids.contains(&event.id));
            *pending = kept;
            let count = marked.len() as u64;
            if !marked.is_empty() {
                self.announced
                    .lock()
                    .expect("lock")
                    .push_back(Announcement::Dispatched(marked));
            }
            Ok(count)
        }
    }

    /// What one process hears. Every listener here shares one queue, so tests use one at a time.
    struct Listener(Arc<Mutex<VecDeque<Announcement>>>);

    #[async_trait]
    impl Announcements for Listener {
        async fn next(&mut self) -> ever_now_core::Result<Announcement> {
            Ok(self
                .0
                .lock()
                .expect("lock")
                .pop_front()
                .unwrap_or(Announcement::Dispatched(Vec::new())))
        }
    }

    #[tokio::test]
    async fn a_committed_event_is_marked_announced_and_then_reaches_a_live_subscriber() {
        let hub = Hub::new();
        let mut subscriber = hub.subscribe("profile:maria");
        let outbox = Arc::new(FakeOutbox::default());
        let id = outbox.push("profile:maria", 1);
        let dispatcher = Dispatcher::new(Arc::clone(&outbox));
        let mut relay = Relay::new(outbox.listener(), hub);

        assert_eq!(
            dispatcher.run_once().await.expect("pass"),
            PassReport { read: 1, marked: 1 }
        );
        assert_eq!(relay.step().await.expect("step").published, 1);
        match subscriber.recv().await {
            Some(Delivery::Event(event)) => assert_eq!(event.id, id),
            other => panic!("expected the dispatched event, got {other:?}"),
        }

        // A second pass has nothing to do — the row was marked.
        assert!(dispatcher.run_once().await.expect("pass").is_idle());
    }

    /// Nothing is marked, and so nothing announced, when the read itself failed — and the next
    /// pass recovers it.
    #[tokio::test]
    async fn a_failed_pass_leaves_the_rows_undelivered_and_unannounced() {
        let outbox = Arc::new(FakeOutbox::default());
        outbox.push("profile:maria", 1);
        *outbox.fail_next_read.lock().expect("lock") = true;

        let dispatcher = Dispatcher::new(Arc::clone(&outbox));
        assert!(
            dispatcher.run_once().await.is_err(),
            "the source failure must surface"
        );
        assert!(
            outbox.announced.lock().expect("lock").is_empty(),
            "nothing may be announced"
        );

        let report = dispatcher.run_once().await.expect("pass");
        assert_eq!(
            report,
            PassReport { read: 1, marked: 1 },
            "the event survived the failure and is claimed next pass"
        );
    }

    #[tokio::test]
    async fn the_loop_stops_when_cancelled() {
        let dispatcher = Dispatcher::new(Arc::new(FakeOutbox::default()));
        let cancel = tokio_util::sync::CancellationToken::new();

        cancel.cancel();
        // Would hang for ever if cancellation were not observed.
        tokio::time::timeout(
            std::time::Duration::from_secs(2),
            dispatcher.run(std::time::Duration::from_millis(10), cancel),
        )
        .await
        .expect("the dispatcher must observe cancellation");
    }
}

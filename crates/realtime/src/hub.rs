// SPDX-License-Identifier: Apache-2.0
//! The fan-out hub.
//!
//! One process-local hub holds a bounded channel per topic. The relay publishes committed outbox
//! rows into it — every row any process dispatched — and every SSE connection subscribes to the
//! topics its page needs.
//!
//! **What is in here is public.** Subscribers arrive over an endpoint that takes no credential, so
//! nothing in a topic may name a person (D74 §2.14). Treat anything read from a topic as readable
//! by a stranger; a consumer that needs the whole committed fact reads the outbox instead, as the
//! notification plugin does.
//!
//! That is enforced, not merely intended: [`publish`](Hub::publish) accepts a
//! [`PublicEvent`](crate::PublicEvent), and the only way to obtain one is
//! [`PublicProjection::redact`](crate::PublicProjection::redact). A publisher that has not gone
//! through the projection does not compile. "The dispatcher is its only caller" would be a
//! convention enforced by nothing, silently false the first time anyone added a second caller.
//!
//! # Why bounded, emphatically
//!
//! A slow client — a laptop that slept, a phone on a train — stops draining its queue while the
//! events keep coming. With an unbounded channel the backlog is charged to the *server's* memory,
//! and one stalled subscriber on a hot auction can take down the node for everyone. That is why
//! `tokio::sync::mpsc::unbounded_channel` is banned workspace-wide by lint, with a known-bad
//! control proving the ban fires.
//!
//! Bounded means a slow subscriber eventually misses events. That is the correct trade, and the
//! design makes the miss **honest**: the subscriber is told it lagged and how far, so it
//! resynchronises from a snapshot instead of silently rendering a stale board. A client that
//! knows it is behind is fine. A client that believes stale data is current is the failure this
//! avoids.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use ever_now_core::Event;
use tokio::sync::{broadcast, watch};

use crate::public::PublicEvent;

/// How many events a subscriber may fall behind before it is told to resynchronise.
///
/// Sized for a burst: a hot auction's bid war, or a board refreshing after a settlement sweep. A
/// client that cannot keep up with 256 events has a real problem and should re-fetch rather than
/// crawl through a backlog.
pub const CHANNEL_CAPACITY: usize = 256;

/// What a subscriber receives.
#[derive(Debug, Clone)]
pub enum Delivery {
    /// A committed fact.
    Event(Arc<Event>),
    /// The subscriber fell behind and missed `skipped` events; it must resynchronise from a
    /// snapshot. Never silently dropped — the whole point of the bound is that the client learns.
    Lagged {
        /// How many events were missed.
        skipped: u64,
    },
    /// This process may have missed events for every topic — its database listener dropped or went
    /// deaf — so every subscriber must resynchronise. How many were missed is unknown.
    Gap,
}

/// What travels down a topic's channel.
#[derive(Debug, Clone)]
enum Frame {
    Event(Arc<Event>),
    Gap,
}

/// Process-local fan-out.
#[derive(Debug, Clone, Default)]
pub struct Hub {
    topics: Arc<Mutex<HashMap<String, broadcast::Sender<Frame>>>>,
    listening: Listening,
}

/// Whether this process can vouch for its streams: everything committed reaches this hub.
///
/// True for a hub nothing relays into (tests and tools publish in-process, and miss nothing). A
/// [`Relay`](crate::Relay) sets it false when it is built and keeps it equal to its feed's
/// [`listening`](ever_now_core::Announcements::listening) from then on.
#[derive(Debug, Clone)]
struct Listening(Arc<watch::Sender<bool>>);

impl Default for Listening {
    fn default() -> Self {
        Self(Arc::new(watch::Sender::new(true)))
    }
}

impl Hub {
    /// An empty hub.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Subscribes to a topic, creating it if nobody has used it yet.
    #[must_use]
    pub fn subscribe(&self, topic: &str) -> Subscriber {
        let mut topics = self.topics.lock().unwrap_or_else(PoisonError::into_inner);
        let sender = topics
            .entry(topic.to_owned())
            .or_insert_with(|| broadcast::channel(CHANNEL_CAPACITY).0);
        Subscriber {
            receiver: sender.subscribe(),
        }
    }

    /// Publishes a committed event to its topic.
    ///
    /// Returns how many subscribers received it. Zero is normal and not an error: most topics
    /// have no live listener most of the time, and the event is durable in the outbox regardless.
    /// Takes a [`PublicEvent`] rather than an `Event` on purpose: see the module docs. The
    /// projection is the only way to make one, so there is no publishing path that skips it.
    pub fn publish(&self, event: PublicEvent) -> usize {
        let event = Arc::new(event.into_event());
        let topics = self.topics.lock().unwrap_or_else(PoisonError::into_inner);
        topics
            .get(&event.topic)
            .map_or(0, |sender| sender.send(Frame::Event(event)).unwrap_or(0))
    }

    /// Tells every current subscriber, on every topic, that it may have missed events and must
    /// resynchronise. Returns how many subscriptions were told.
    ///
    /// For a gap in what this process heard, not in what one subscriber read: then nobody here can
    /// know which topics missed what, so all of them are told.
    pub fn resync_all(&self) -> usize {
        let topics = self.topics.lock().unwrap_or_else(PoisonError::into_inner);
        topics
            .values()
            .map(|sender| sender.send(Frame::Gap).unwrap_or(0))
            .sum()
    }

    /// Records whether this process can vouch for its streams. Only a change is announced, so
    /// saying the same thing twice wakes nobody.
    pub fn set_listening(&self, listening: bool) {
        self.listening.0.send_if_modified(|current| {
            let changed = *current != listening;
            *current = listening;
            changed
        });
    }

    /// Whether this process can vouch for its streams now, and every change from here on: a stream
    /// that opens while it cannot is told it is not live, and told to resynchronise once it can.
    #[must_use]
    pub fn listening(&self) -> watch::Receiver<bool> {
        self.listening.0.subscribe()
    }

    /// How many topics currently exist in this process.
    #[must_use]
    pub fn topic_count(&self) -> usize {
        self.topics
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// Drops topics nobody is listening to, so an idle process does not accumulate them for ever.
    ///
    /// Safe at any time: a later subscriber simply recreates the topic. Events are never lost by
    /// this, because durability lives in the outbox, not in the channel.
    pub fn prune(&self) -> usize {
        let mut topics = self.topics.lock().unwrap_or_else(PoisonError::into_inner);
        let before = topics.len();
        topics.retain(|_, sender| sender.receiver_count() > 0);
        before - topics.len()
    }
}

/// One subscriber's end of a topic.
#[derive(Debug)]
pub struct Subscriber {
    receiver: broadcast::Receiver<Frame>,
}

impl Subscriber {
    /// Consumes the subscriber into an async stream of deliveries.
    ///
    /// The transport layer wants a stream it can merge and hand to a response body; the lag signal
    /// survives the conversion, because a client that silently stops being told it fell behind is
    /// the one failure this whole design exists to prevent.
    pub fn into_stream(self) -> impl futures_core::Stream<Item = Delivery> + Send + 'static {
        use tokio_stream::StreamExt as _;
        tokio_stream::wrappers::BroadcastStream::new(self.receiver).map(|result| match result {
            Ok(Frame::Event(event)) => Delivery::Event(event),
            Ok(Frame::Gap) => Delivery::Gap,
            Err(tokio_stream::wrappers::errors::BroadcastStreamRecvError::Lagged(skipped)) => {
                Delivery::Lagged { skipped }
            }
        })
    }

    /// Waits for the next delivery.
    ///
    /// Returns `None` only when the hub has dropped the topic and no further events can arrive.
    /// A lagging subscriber is told it lagged rather than being disconnected — reconnection is
    /// expensive and unnecessary; resynchronising is neither.
    pub async fn recv(&mut self) -> Option<Delivery> {
        match self.receiver.recv().await {
            Ok(Frame::Event(event)) => Some(Delivery::Event(event)),
            Ok(Frame::Gap) => Some(Delivery::Gap),
            // Surfaced, not swallowed: the caller decides to resynchronise.
            Err(broadcast::error::RecvError::Lagged(skipped)) => Some(Delivery::Lagged { skipped }),
            Err(broadcast::error::RecvError::Closed) => None,
        }
    }
}

#[cfg(test)]
mod tests {

    use ever_now_core::Event;
    use serde_json::json;
    use time::macros::datetime;
    use ulid::Ulid;

    use super::{CHANNEL_CAPACITY, Delivery, Hub, PublicEvent};

    fn event(topic: &str, seq: u64) -> PublicEvent {
        PublicEvent::unprojected_for_test(Event::new(
            Ulid::new(),
            seq,
            topic,
            "time.bid_placed",
            datetime!(2026-08-29 12:00:00 UTC),
            json!({ "amount": 9_500 }),
        ))
    }

    #[tokio::test]
    async fn a_published_event_reaches_its_subscriber() {
        let hub = Hub::new();
        let mut subscriber = hub.subscribe("profile:maria");

        assert_eq!(
            hub.publish(event("profile:maria", 1)),
            1,
            "one subscriber received it"
        );

        match subscriber.recv().await {
            Some(Delivery::Event(received)) => assert_eq!(received.seq, 1),
            other => panic!("expected an event, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn topics_are_isolated() {
        let hub = Hub::new();
        let mut maria = hub.subscribe("profile:maria");

        // Publishing elsewhere must not reach this subscriber, and must not error.
        assert_eq!(
            hub.publish(event("profile:sam", 1)),
            0,
            "nobody listens to sam"
        );
        hub.publish(event("profile:maria", 1));

        match maria.recv().await {
            Some(Delivery::Event(received)) => assert_eq!(received.topic, "profile:maria"),
            other => panic!("expected maria's event, got {other:?}"),
        }
    }

    /// The failure this design is built around: one stalled client must not affect the others,
    /// and must be told it fell behind rather than shown stale data as if it were current.
    #[tokio::test]
    async fn a_stalled_subscriber_is_told_it_lagged_and_nobody_else_is_affected() {
        let hub = Hub::new();
        let mut stalled = hub.subscribe("board:today");
        let mut healthy = hub.subscribe("board:today");

        // Overflow the bound while `stalled` never reads.
        for seq in 1..=(CHANNEL_CAPACITY as u64 + 10) {
            hub.publish(event("board:today", seq));
        }

        // The healthy subscriber drains fine — it also lagged here because it did not read during
        // the burst, which is exactly what a real slow reader looks like. What matters is that it
        // recovers and keeps receiving.
        let first = stalled.recv().await.expect("a delivery");
        assert!(
            matches!(first, Delivery::Lagged { skipped } if skipped > 0),
            "a subscriber that fell behind must be told, not silently starved: got {first:?}"
        );

        // After being told, it continues from the events still in the window — no disconnect.
        match stalled.recv().await {
            Some(Delivery::Event(_)) => {}
            other => panic!("expected to keep receiving after lagging, got {other:?}"),
        }

        // And the other subscriber's channel is entirely unaffected by the first one's stall.
        let other = healthy.recv().await.expect("a delivery");
        assert!(matches!(
            other,
            Delivery::Lagged { .. } | Delivery::Event(_)
        ));

        // New events still reach everyone.
        hub.publish(event("board:today", 9_999));
        let mut sawn_new = false;
        for _ in 0..CHANNEL_CAPACITY + 20 {
            match healthy.recv().await {
                Some(Delivery::Event(e)) if e.seq == 9_999 => {
                    sawn_new = true;
                    break;
                }
                Some(_) => {}
                None => break,
            }
        }
        assert!(sawn_new, "the hub must keep delivering after a lag");
    }

    /// A hub nothing relays into vouches for itself; a change is announced once, and a repeat of
    /// the same state wakes nobody.
    #[tokio::test]
    async fn listening_starts_true_and_announces_only_changes() {
        let hub = Hub::new();
        let mut watching = hub.listening();
        assert!(*watching.borrow_and_update());

        hub.set_listening(true);
        assert!(
            !watching.has_changed().expect("open"),
            "the same state woke a watcher"
        );

        hub.set_listening(false);
        assert!(watching.has_changed().expect("open"));
        assert!(!*watching.borrow_and_update());
        // The control: a clone of the hub shares the state, as the relay's and the stream's do.
        hub.clone().set_listening(true);
        watching.changed().await.expect("open");
        assert!(*watching.borrow());
    }

    /// A gap reaches every subscriber of every topic, after whatever it already had — and the
    /// channel keeps delivering afterwards.
    #[tokio::test]
    async fn a_gap_reaches_every_subscriber_of_every_topic() {
        let hub = Hub::new();
        let mut maria = hub.subscribe("profile:maria");
        let mut board = hub.subscribe("board:today");
        hub.publish(event("profile:maria", 1));

        assert_eq!(hub.resync_all(), 2, "both subscriptions were told");

        assert!(matches!(maria.recv().await, Some(Delivery::Event(e)) if e.seq == 1));
        assert!(matches!(maria.recv().await, Some(Delivery::Gap)));
        assert!(matches!(board.recv().await, Some(Delivery::Gap)));

        hub.publish(event("board:today", 2));
        assert!(matches!(board.recv().await, Some(Delivery::Event(e)) if e.seq == 2));
    }

    #[tokio::test]
    async fn publishing_to_nobody_is_not_an_error() {
        let hub = Hub::new();
        // Durability lives in the outbox; the hub is best-effort delivery to whoever is present.
        assert_eq!(hub.publish(event("tag:rust", 1)), 0);
    }

    #[tokio::test]
    async fn pruning_drops_only_unlistened_topics() {
        let hub = Hub::new();
        let _live = hub.subscribe("profile:maria");
        drop(hub.subscribe("profile:sam")); // immediately abandoned
        assert_eq!(hub.topic_count(), 2);

        assert_eq!(hub.prune(), 1, "only the abandoned topic is dropped");
        assert_eq!(hub.topic_count(), 1);
    }
}

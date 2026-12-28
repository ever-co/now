// SPDX-License-Identifier: Apache-2.0
//! The relay — the only thing that publishes into the hub.
//!
//! It publishes what this process **hears was dispatched**, by any process, never what this
//! process's own dispatcher read. Every API pod runs a dispatcher and owns a hub, and a row is
//! marked by exactly one dispatcher; when the marking pod also did the publishing, a visitor whose
//! stream sat on another pod missed the event while the page went on saying "live". Every pod hears
//! every announcement, so every hub publishes every event — once, in the order the markings
//! committed, through one path.
//!
//! # Being the only crossing makes this the place to redact
//!
//! The outbox and the hub have different audiences. The notification plugin reads the table
//! directly and must know whom to mail; every hub subscriber arrives over `/rt/sse`, which takes no
//! credential and accepts any topic string. Since this loop is the only thing that carries a row
//! from one to the other, applying the [`PublicProjection`] here redacts **everything** that can
//! reach a public subscriber — including surfaces nobody has written yet — while leaving the
//! committed fact whole for the consumer that needs it (D74 §2.14).
//!
//! # A gap is told, never absorbed
//!
//! When the announcements cannot vouch for continuity ([`Announcement::Gap`]), the relay tells
//! every subscriber on this process to resynchronise ([`Hub::resync_all`]). A stream that missed
//! events it could have had must not go on presenting itself as current.
//!
//! # Nor is "not listening" left unsaid
//!
//! A gap tells the streams that exist. A stream that opens afterwards, while the listener is still
//! being replaced — or for ever, if it can never hear — would otherwise show "live" with nothing to
//! say it is not. So the relay keeps the hub's [`listening`](Hub::listening) state equal to its
//! feed's: false from the moment it is built until the feed has heard something, false again from
//! any gap that leaves it unable to vouch. The stream endpoint reads it.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;

use ever_now_core::{Announcement, Announcements};
use tracing::{debug, info, warn};
use ulid::Ulid;

use crate::hub::Hub;
use crate::public::PublicProjection;

/// How many recently published ids the relay remembers, to publish none of them twice.
///
/// A row is announced once by construction (only the statement that marked it announces it), so
/// this is the second line, not the first: it bounds what a repeated announcement could cost a
/// subscriber to one copy, for as long as a repeat could plausibly arrive.
pub const RECENT_IDS: usize = 4_096;

/// What one announcement did. Returned so callers — and tests — assert progress rather than infer
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RelayReport {
    /// Events the announcement carried.
    pub received: usize,
    /// Events that reached at least one subscriber.
    pub published: usize,
    /// Events already published here, and skipped.
    pub duplicates: usize,
    /// Whether this was a gap, and every subscriber was told to resynchronise.
    pub gap: bool,
    /// Whether, after this announcement, this process can vouch for its streams.
    pub listening: bool,
}

/// Publishes what this process hears was dispatched into its hub.
pub struct Relay<A: Announcements> {
    feed: A,
    hub: Hub,
    projection: PublicProjection,
    recent: RecentIds,
}

impl<A: Announcements> Relay<A> {
    /// Builds a relay over an announcement feed and a hub.
    ///
    /// The shipped projection is the default rather than a parameter, so a caller cannot wire a
    /// relay that publishes raw payloads by saying nothing.
    ///
    /// The hub stops vouching for its streams here, before anything is heard: until the feed says
    /// otherwise, nothing proves this process misses nothing.
    pub fn new(feed: A, hub: Hub) -> Self {
        hub.set_listening(false);
        Self {
            feed,
            hub,
            projection: PublicProjection::ever_now_defaults(),
            recent: RecentIds::default(),
        }
    }

    /// Replaces the projection this relay publishes through.
    ///
    /// For a deployment — or a test — that classifies a different set. Narrowing is always safe;
    /// widening is a disclosure decision, so it is spelled out at the call site.
    #[must_use]
    pub fn with_projection(mut self, projection: PublicProjection) -> Self {
        self.projection = projection;
        self
    }

    /// Handles one announcement: publishes its events, or tells every subscriber about a gap.
    ///
    /// # Errors
    /// Propagates a feed failure.
    pub async fn step(&mut self) -> ever_now_core::Result<RelayReport> {
        let mut report = RelayReport::default();
        let announcement = self.feed.next().await?;
        // Before anything is told or published, so a stream reading a gap reads the state the gap
        // left: one that can still vouch is told to resynchronise, one that cannot is told it is not
        // live and resynchronised once it can.
        report.listening = self.feed.listening();
        self.hub.set_listening(report.listening);
        match announcement {
            Announcement::Heard => {
                info!(
                    "the relay hears again; this process's streams that could not be vouched for resynchronise"
                );
            }
            Announcement::Gap => {
                report.gap = true;
                let told = self.hub.resync_all();
                warn!(
                    told,
                    "relay gap: every stream on this process resynchronises"
                );
            }
            Announcement::Dispatched(mut events) => {
                in_sequence_within_topics(&mut events);
                for event in events {
                    report.received += 1;
                    if !self.recent.insert(event.id) {
                        report.duplicates += 1;
                        continue;
                    }
                    // A payload whose only news is private crosses nothing at all (`withholds`).
                    if self.projection.withholds(&event.event_type, &event.data) {
                        continue;
                    }
                    // The row stays whole in the database; only the copy that crosses into the hub
                    // is projected.
                    report.published +=
                        usize::from(self.hub.publish(self.projection.redact(event)) > 0);
                }
            }
        }
        debug!(?report, "relay step");
        Ok(report)
    }

    /// Runs until cancelled.
    ///
    /// A failed step is logged and retried rather than ending the loop: the relay going quietly
    /// missing would stop every live surface on this process while every health check stayed green.
    pub async fn run(mut self, cancel: tokio_util::sync::CancellationToken) {
        loop {
            let stepped = tokio::select! {
                biased;
                () = cancel.cancelled() => return,
                stepped = self.step() => stepped,
            };
            if let Err(error) = stepped {
                warn!(%error, "relay step failed; retrying");
                tokio::select! {
                    () = tokio::time::sleep(Duration::from_millis(250)) => {},
                    () = cancel.cancelled() => return,
                }
            }
        }
    }
}

/// Puts each topic's events in sequence order, leaving every topic in the positions it held.
///
/// One marking's rows arrive in id order, which is the order they were written in — except that
/// two rows written in the same millisecond can have their ids the other way round, and a topic's
/// order is its sequence. Sorting the whole announcement by topic would fix that and move every
/// topic's events to an alphabetical place among the others; this reorders within each topic only.
fn in_sequence_within_topics(events: &mut [ever_now_core::Event]) {
    let mut positions: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, event) in events.iter().enumerate() {
        positions
            .entry(event.topic.clone())
            .or_default()
            .push(index);
    }
    for slots in positions.values().filter(|slots| slots.len() > 1) {
        let mut ordered: Vec<ever_now_core::Event> =
            slots.iter().map(|&index| events[index].clone()).collect();
        ordered.sort_by_key(|event| event.seq);
        for (&index, event) in slots.iter().zip(ordered) {
            events[index] = event;
        }
    }
}

/// The last [`RECENT_IDS`] ids published, oldest evicted first.
#[derive(Debug, Default)]
struct RecentIds {
    seen: HashSet<Ulid>,
    order: VecDeque<Ulid>,
}

impl RecentIds {
    /// Remembers `id`; `false` if it was already remembered.
    fn insert(&mut self, id: Ulid) -> bool {
        if !self.seen.insert(id) {
            return false;
        }
        self.order.push_back(id);
        if self.order.len() > RECENT_IDS
            && let Some(oldest) = self.order.pop_front()
        {
            self.seen.remove(&oldest);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use async_trait::async_trait;
    use ever_now_core::{Announcement, Announcements, Event};
    use serde_json::json;
    use time::macros::datetime;
    use ulid::Ulid;

    use super::{RECENT_IDS, RecentIds, Relay, RelayReport};
    use crate::hub::{Delivery, Hub};

    /// Announcements from a script.
    #[derive(Default)]
    struct Script(VecDeque<Announcement>);

    #[async_trait]
    impl Announcements for Script {
        async fn next(&mut self) -> ever_now_core::Result<Announcement> {
            Ok(self
                .0
                .pop_front()
                .unwrap_or(Announcement::Dispatched(Vec::new())))
        }
    }

    fn sale(topic: &str, seq: u64, buyer: &str) -> Event {
        Event::new(
            Ulid::new(),
            seq,
            topic,
            "time.slot_won",
            datetime!(2026-08-29 12:00:00 UTC),
            json!({
                "seller": "maria",
                "buyer": buyer,
                "amount_minor": 9_500,
                "currency": "USD",
                "escrow": false,
                "slot": { "start": "2026-08-29T13:00:00Z", "end": "2026-08-29T13:30:00Z" },
            }),
        )
    }

    fn relay(script: Vec<Announcement>, hub: &Hub) -> Relay<Script> {
        Relay::new(Script(script.into()), hub.clone())
    }

    /// Announcements from a script, each with whether the feed can vouch after it.
    struct Moods(VecDeque<(Announcement, bool)>, bool);

    #[async_trait]
    impl Announcements for Moods {
        async fn next(&mut self) -> ever_now_core::Result<Announcement> {
            let (announcement, listening) = self.0.pop_front().expect("scripted");
            self.1 = listening;
            Ok(announcement)
        }

        fn listening(&self) -> bool {
            self.1
        }
    }

    /// The hub's state follows the feed: not vouched for from the relay's construction, vouched
    /// for once the feed hears, not again after a gap that left it unable to, and still after a
    /// gap that did not.
    #[tokio::test]
    async fn the_hub_vouches_for_its_streams_exactly_when_the_feed_does() {
        let hub = Hub::new();
        let watching = hub.listening();
        assert!(
            *watching.borrow(),
            "a hub nothing relays into vouches for itself"
        );

        let mut relay = Relay::new(
            Moods(
                vec![
                    (Announcement::Gap, false),
                    (Announcement::Heard, true),
                    (Announcement::Gap, true),
                    (Announcement::Gap, false),
                    (Announcement::Dispatched(Vec::new()), true),
                ]
                .into(),
                false,
            ),
            hub.clone(),
        );
        assert!(
            !*watching.borrow(),
            "nothing heard yet, so nothing vouched for"
        );

        let mut states = Vec::new();
        for _ in 0..5 {
            let report = relay.step().await.expect("step");
            assert_eq!(report.listening, *watching.borrow(), "{report:?}");
            states.push((report.gap, report.listening));
        }
        assert_eq!(
            states,
            vec![
                (true, false), // the first open: told, and not vouched for
                (false, true), // heard
                (true, true),  // a fetch that failed: told, the listener is fine
                (true, false), // the listener lost
                (false, true), // rows heard: vouched for again
            ]
        );
    }

    /// The crossing redacts. A subscriber gets the sale without the person who made it.
    #[tokio::test]
    async fn what_crosses_into_the_hub_is_the_public_projection() {
        const BUYER: &str = "01M1AKS5P05AQT31GFFXQA9SCS";
        let hub = Hub::new();
        let mut subscriber = hub.subscribe("seller/maria");
        let event = sale("seller/maria", 1, BUYER);
        let id = event.id;
        let mut relay = relay(vec![Announcement::Dispatched(vec![event])], &hub);

        assert_eq!(relay.step().await.expect("step").published, 1);
        match subscriber.recv().await {
            Some(Delivery::Event(event)) => {
                assert_eq!(event.id, id, "the envelope is the same event");
                assert!(event.data.get("buyer").is_none(), "{}", event.data);
                // The control: redacting by publishing nothing would pass the line above.
                assert_eq!(event.data["amount_minor"], 9_500);
                assert_eq!(event.data["seller"], "maria");
            }
            other => panic!("expected the sale, got {other:?}"),
        }
    }

    /// An event type nobody classified crosses as a bare envelope — the fail-closed default.
    #[tokio::test]
    async fn an_unclassified_event_type_crosses_with_no_payload() {
        let hub = Hub::new();
        let mut subscriber = hub.subscribe("profile:maria");
        let event = Event::new(
            Ulid::new(),
            1,
            "profile:maria",
            "time.bid_placed",
            datetime!(2026-08-29 12:00:00 UTC),
            json!({ "amount": 9_500 }),
        );
        let mut relay = relay(vec![Announcement::Dispatched(vec![event])], &hub);
        relay.step().await.expect("step");
        match subscriber.recv().await {
            Some(Delivery::Event(event)) => assert_eq!(event.data, json!({})),
            other => panic!("expected the event, got {other:?}"),
        }
    }

    /// The same event announced twice reaches a subscriber once; the second copy is counted.
    #[tokio::test]
    async fn an_event_announced_twice_is_published_once() {
        let hub = Hub::new();
        let mut subscriber = hub.subscribe("seller/maria");
        let event = sale("seller/maria", 1, "01M1AKS5P05AQT31GFFXQA9SCS");
        let mut relay = relay(
            vec![
                Announcement::Dispatched(vec![event.clone()]),
                Announcement::Dispatched(vec![event.clone()]),
            ],
            &hub,
        );

        assert_eq!(relay.step().await.expect("step").published, 1);
        let second = relay.step().await.expect("step");
        assert_eq!(
            second,
            RelayReport {
                received: 1,
                published: 0,
                duplicates: 1,
                gap: false,
                listening: true,
            }
        );

        assert!(matches!(subscriber.recv().await, Some(Delivery::Event(e)) if e.id == event.id));
        let quiet =
            tokio::time::timeout(std::time::Duration::from_millis(100), subscriber.recv()).await;
        assert!(quiet.is_err(), "a second copy arrived: {quiet:?}");
    }

    /// Within one announcement a topic's events go out in sequence order, whatever their ids say.
    #[tokio::test]
    async fn a_topic_is_published_in_sequence_order() {
        let hub = Hub::new();
        let mut subscriber = hub.subscribe("seller/maria");
        let buyer = "01M1AKS5P05AQT31GFFXQA9SCS";
        let (first, second) = (
            sale("seller/maria", 1, buyer),
            sale("seller/maria", 2, buyer),
        );
        let mut relay = relay(vec![Announcement::Dispatched(vec![second, first])], &hub);
        relay.step().await.expect("step");

        for expected in [1, 2] {
            assert!(
                matches!(subscriber.recv().await, Some(Delivery::Event(e)) if e.seq == expected)
            );
        }
    }

    /// A gap tells every subscriber, and the relay goes on publishing after it.
    #[tokio::test]
    async fn a_gap_tells_every_subscriber_and_publishing_continues() {
        let hub = Hub::new();
        let mut maria = hub.subscribe("seller/maria");
        let mut board = hub.subscribe("board:today");
        let after = sale("seller/maria", 7, "01M1AKS5P05AQT31GFFXQA9SCS");
        let mut relay = relay(
            vec![
                Announcement::Gap,
                Announcement::Dispatched(vec![after.clone()]),
            ],
            &hub,
        );

        assert!(relay.step().await.expect("step").gap);
        assert!(matches!(maria.recv().await, Some(Delivery::Gap)));
        assert!(matches!(board.recv().await, Some(Delivery::Gap)));

        assert_eq!(relay.step().await.expect("step").published, 1);
        assert!(matches!(maria.recv().await, Some(Delivery::Event(e)) if e.id == after.id));
    }

    /// Each topic in sequence order, and the topics where they were: commit order across topics is
    /// kept, which a sort of the whole announcement by topic would lose.
    #[test]
    fn a_topic_is_reordered_only_among_its_own_positions() {
        let buyer = "01M1AKS5P05AQT31GFFXQA9SCS";
        let mut events = vec![
            sale("seller/zed", 2, buyer),
            sale("board/a", 1, buyer),
            sale("seller/zed", 1, buyer),
            sale("board/a", 2, buyer),
        ];
        super::in_sequence_within_topics(&mut events);
        let order: Vec<(&str, u64)> = events
            .iter()
            .map(|event| (event.topic.as_str(), event.seq))
            .collect();
        assert_eq!(
            order,
            vec![
                ("seller/zed", 1),
                ("board/a", 1),
                ("seller/zed", 2),
                ("board/a", 2)
            ]
        );
    }

    #[test]
    fn recent_ids_forget_the_oldest_beyond_the_bound() {
        let mut recent = RecentIds::default();
        let first = Ulid::new();
        assert!(recent.insert(first));
        assert!(!recent.insert(first), "a repeat is recognised");
        for _ in 0..RECENT_IDS {
            assert!(recent.insert(Ulid::new()));
        }
        assert!(recent.insert(first), "the oldest was evicted");
        assert_eq!(recent.order.len(), RECENT_IDS);
        assert_eq!(recent.seen.len(), RECENT_IDS);
    }

    #[tokio::test]
    async fn the_loop_stops_when_cancelled() {
        let hub = Hub::new();
        let relay = relay(Vec::new(), &hub);
        let cancel = tokio_util::sync::CancellationToken::new();
        cancel.cancel();
        tokio::time::timeout(std::time::Duration::from_secs(2), relay.run(cancel))
            .await
            .expect("the relay must observe cancellation");
    }
}

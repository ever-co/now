// SPDX-License-Identifier: Apache-2.0
//! Collapsing a burst of updates into what a reader can actually use.
//!
//! Ruling **D64** makes live update a requirement on every page, which turns fan-out into a cost
//! that scales with viewers rather than with sellers. A hot auction can emit tens of events a
//! second; nobody reads tens of updates a second. Sending them all is not "more real-time", it is
//! bandwidth and wakeups spent to render frames no human perceives.
//!
//! # The rule that keeps this from becoming a data-loss bug
//!
//! **Not every event may be collapsed, and the difference is not a performance judgement.**
//!
//! - A **state** event carries the current value of something: a rank, a counter, a price. Ten of
//!   them in a row are nine stale readings and one truth, so keeping the last is lossless.
//! - A **record** event carries a thing that happened: a bid was placed, a slot was won. Ten of
//!   them are ten facts. Collapsing them silently deletes nine, and on a bid feed that is a
//!   fabricated history rather than a slow one.
//!
//! The type system cannot tell these apart, so a policy must, and **the default is to collapse
//! nothing.** A new event kind added a year from now passes through intact until someone
//! deliberately marks it collapsible. The opposite default — collapse unless excluded — would make
//! every future event type a silent-data-loss candidate, discovered by a user noticing their bid
//! never appeared.

use std::collections::HashMap;
use std::sync::Arc;

use ever_now_core::Event;

use crate::hub::Delivery;

/// Which event types may have intermediate values dropped.
///
/// Deliberately a set of what IS collapsible rather than what is not: see the module docs. An
/// empty policy is a valid policy and means "change nothing", which is what an unconfigured
/// deployment should do.
#[derive(Debug, Clone, Default)]
pub struct CoalescePolicy {
    collapsible: Vec<String>,
}

impl CoalescePolicy {
    /// A policy that collapses nothing.
    #[must_use]
    pub fn none() -> Self {
        Self::default()
    }

    /// Marks an event type as carrying current state rather than a record of a fact.
    #[must_use]
    pub fn collapsing(mut self, event_type: impl Into<String>) -> Self {
        self.collapsible.push(event_type.into());
        self
    }

    /// The types Ever Now ships with.
    ///
    /// Every entry is a value that is *replaced* by its successor. Notice what is absent:
    /// `time.bid_placed`, `time.slot_won` and every money event, because each is a fact a reader
    /// may be counting rather than a gauge they are watching.
    ///
    /// `earnings.settled` (D114) is the exception: emitted, classified (it publishes nothing), and
    /// collapsed, because it is a re-read signal and the latest one says what every earlier one did.
    ///
    /// **None of the other five is classified in `PublicProjection::ever_now_defaults` — deliberately, for
    /// now.** Nothing emits them yet; this table is written ahead of the publishers. The day one of
    /// them is emitted it will reach subscribers as an empty envelope and log an unclassified-type
    /// warning, which is the deny-by-default rule working rather than a bug — but the symptom is a
    /// page that does not update, so classify the type in the same change that starts publishing
    /// it. The two tables disagreeing looks like an oversight, which is why this paragraph says
    /// so.
    #[must_use]
    pub fn ever_now_defaults() -> Self {
        Self::none()
            .collapsing("rank.changed")
            .collapsing("board.position_changed")
            .collapsing("profile.stats_changed")
            .collapsing("auction.price_changed")
            .collapsing("presence.count_changed")
            // D114's re-read signal carries nothing, so the latest says everything the earlier
            // ones did: a burst of settlements is one re-read, not one per sale.
            .collapsing("earnings.settled")
    }

    /// Whether this type may be collapsed.
    #[must_use]
    pub fn is_collapsible(&self, event_type: &str) -> bool {
        self.collapsible.iter().any(|t| t == event_type)
    }

    /// How many types this policy collapses.
    #[must_use]
    pub fn len(&self) -> usize {
        self.collapsible.len()
    }

    /// Whether this policy collapses nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.collapsible.is_empty()
    }
}

/// Collapses a drained batch, preserving order and every non-collapsible event.
///
/// For a collapsible `(topic, type)` the **last** value wins and takes the **first** occurrence's
/// position. Keeping the earlier slot matters: it preserves where the change sits relative to the
/// records around it, so a bid and the price change it caused do not swap places in the feed.
///
/// [`Delivery::Lagged`] and [`Delivery::Gap`] are never collapsed and never reordered. It is the signal that tells a
/// client its view is incomplete, and a lag notice that arrives after the events it applies to is
/// worse than no notice at all.
#[must_use]
pub fn coalesce(batch: Vec<Delivery>, policy: &CoalescePolicy) -> Vec<Delivery> {
    // Fast path: nothing configured means nothing to scan for.
    if policy.is_empty() {
        return batch;
    }

    let mut out: Vec<Delivery> = Vec::with_capacity(batch.len());
    // (topic, type) -> index in `out` holding the slot to overwrite.
    let mut slots: HashMap<(String, String), usize> = HashMap::new();

    for delivery in batch {
        let Delivery::Event(ref event) = delivery else {
            out.push(delivery);
            continue;
        };
        if !policy.is_collapsible(&event.event_type) {
            out.push(delivery);
            continue;
        }

        let key = (event.topic.clone(), event.event_type.clone());
        if let Some(&index) = slots.get(&key) {
            // Overwrite in place so the newest value keeps the oldest slot's position.
            out[index] = delivery;
        } else {
            slots.insert(key, out.len());
            out.push(delivery);
        }
    }

    out
}

/// How much a pass collapsed, for the metric that proves the fan-out budget is being met.
///
/// Reported rather than inferred: "the update rate looks fine" is not a measurement, and D64's
/// non-functional requirement is explicitly that fan-out is measured rather than assumed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoalesceReport {
    /// Deliveries that went in.
    pub received: usize,
    /// Deliveries that came out.
    pub emitted: usize,
}

impl CoalesceReport {
    /// How many intermediate values were dropped.
    #[must_use]
    pub const fn collapsed(self) -> usize {
        self.received.saturating_sub(self.emitted)
    }
}

/// Collapses and reports in one pass.
#[must_use]
pub fn coalesce_reporting(
    batch: Vec<Delivery>,
    policy: &CoalescePolicy,
) -> (Vec<Delivery>, CoalesceReport) {
    let received = batch.len();
    let out = coalesce(batch, policy);
    let emitted = out.len();
    (out, CoalesceReport { received, emitted })
}

/// Convenience for callers holding owned events rather than deliveries.
#[must_use]
pub fn coalesce_events(events: Vec<Arc<Event>>, policy: &CoalescePolicy) -> Vec<Arc<Event>> {
    coalesce(events.into_iter().map(Delivery::Event).collect(), policy)
        .into_iter()
        .filter_map(|d| match d {
            Delivery::Event(e) => Some(e),
            Delivery::Lagged { .. } | Delivery::Gap => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ever_now_core::Event;
    use serde_json::json;
    use time::macros::datetime;
    use ulid::Ulid;

    use super::{CoalescePolicy, coalesce, coalesce_reporting};
    use crate::hub::Delivery;

    fn ev(topic: &str, event_type: &str, seq: u64) -> Delivery {
        Delivery::Event(Arc::new(Event::new(
            Ulid::new(),
            seq,
            topic,
            event_type,
            datetime!(2026-08-29 12:00:00 UTC),
            json!({ "seq": seq }),
        )))
    }

    fn seqs(batch: &[Delivery]) -> Vec<u64> {
        batch
            .iter()
            .filter_map(|d| match d {
                Delivery::Event(e) => Some(e.seq),
                Delivery::Lagged { .. } | Delivery::Gap => None,
            })
            .collect()
    }

    /// The whole point: ten rank updates are nine stale readings and one truth.
    #[test]
    fn a_run_of_state_updates_collapses_to_the_latest() {
        let batch = (1..=10)
            .map(|seq| ev("board:today", "rank.changed", seq))
            .collect();
        let out = coalesce(batch, &CoalescePolicy::ever_now_defaults());

        assert_eq!(seqs(&out), vec![10], "only the current value survives");
    }

    /// **The control.** If this ever passes with a collapsed result, the policy has grown a hole
    /// and a bid feed is silently deleting bids.
    #[test]
    fn records_of_facts_are_never_collapsed() {
        let batch = (1..=10)
            .map(|seq| ev("profile:maria", "time.bid_placed", seq))
            .collect();
        let out = coalesce(batch, &CoalescePolicy::ever_now_defaults());

        assert_eq!(
            seqs(&out),
            (1..=10).collect::<Vec<_>>(),
            "every bid is a fact somebody may be counting; none may be dropped"
        );
    }

    /// The default must be the safe direction, so an event type nobody has classified yet is
    /// delivered whole rather than quietly deduplicated.
    #[test]
    fn an_unclassified_event_type_passes_through_untouched() {
        let batch = (1..=5)
            .map(|seq| ev("board:today", "some.future.event", seq))
            .collect();

        let defaults = coalesce(batch, &CoalescePolicy::ever_now_defaults());
        assert_eq!(seqs(&defaults), (1..=5).collect::<Vec<_>>());
    }

    #[test]
    fn an_empty_policy_changes_nothing() {
        let batch = (1..=5)
            .map(|seq| ev("board:today", "rank.changed", seq))
            .collect();
        let out = coalesce(batch, &CoalescePolicy::none());

        assert_eq!(
            seqs(&out),
            (1..=5).collect::<Vec<_>>(),
            "an unconfigured deployment must not silently start dropping data"
        );
    }

    /// Different topics are different values, however alike their type.
    #[test]
    fn topics_collapse_independently() {
        let batch = vec![
            ev("board:rust", "rank.changed", 1),
            ev("board:design", "rank.changed", 2),
            ev("board:rust", "rank.changed", 3),
            ev("board:design", "rank.changed", 4),
        ];
        let out = coalesce(batch, &CoalescePolicy::ever_now_defaults());

        assert_eq!(
            seqs(&out),
            vec![3, 4],
            "each board keeps its own latest, in the order the boards first appeared"
        );
    }

    /// Ordering is the subtle one: a collapsed value must not jump past the records around it.
    #[test]
    fn a_collapsed_value_keeps_its_place_among_the_facts() {
        let batch = vec![
            ev("profile:maria", "rank.changed", 1),
            ev("profile:maria", "time.bid_placed", 2),
            ev("profile:maria", "rank.changed", 3),
            ev("profile:maria", "time.bid_placed", 4),
        ];
        let out = coalesce(batch, &CoalescePolicy::ever_now_defaults());

        assert_eq!(
            seqs(&out),
            vec![3, 2, 4],
            "the rank keeps the first slot with the latest value; both bids keep their order"
        );
    }

    /// A lag notice explains why a view is incomplete. Arriving after the events it applies to,
    /// or not at all, is worse than never having sent it.
    #[test]
    fn a_lag_notice_is_never_collapsed_or_reordered() {
        let batch = vec![
            ev("board:today", "rank.changed", 1),
            Delivery::Lagged { skipped: 42 },
            ev("board:today", "rank.changed", 2),
        ];
        let out = coalesce(batch, &CoalescePolicy::ever_now_defaults());

        assert_eq!(out.len(), 2, "one collapsed value plus the lag notice");
        assert!(
            matches!(out[1], Delivery::Lagged { skipped: 42 }),
            "the notice keeps its position: {out:?}"
        );
    }

    #[test]
    fn the_report_counts_what_was_dropped() {
        let batch = (1..=10)
            .map(|seq| ev("board:today", "rank.changed", seq))
            .collect();
        let (out, report) = coalesce_reporting(batch, &CoalescePolicy::ever_now_defaults());

        assert_eq!(out.len(), 1);
        assert_eq!(report.received, 10);
        assert_eq!(report.emitted, 1);
        assert_eq!(report.collapsed(), 9);
    }

    /// Every default must be a gauge, never a record — this is the list's own invariant, and it
    /// is easier to violate by adding a line than by changing the algorithm.
    #[test]
    fn no_record_event_is_in_the_default_policy() {
        let policy = CoalescePolicy::ever_now_defaults();
        for record in [
            "time.bid_placed",
            "time.slot_won",
            "money.settled",
            "money.refunded",
            "rank.claimed",
        ] {
            assert!(
                !policy.is_collapsible(record),
                "{record} is a fact, not a gauge — collapsing it deletes history"
            );
        }
        assert!(
            !policy.is_empty(),
            "the defaults must actually collapse something"
        );
    }
}

// SPDX-License-Identifier: Apache-2.0
//! Laying out one Gauzy employee's day so that no two of its intervals overlap (spec 041 FR-009).
//!
//! # Why this is a correctness rule and not tidiness
//!
//! Gauzy resolves an overlap on a manual write by **deleting** the overlapped time of the
//! employee's other logs (`addManualTime`, and the update's own conflict check). Two records of one
//! employee written over the same minutes do not sit side by side — one erases the other. So the
//! connector decides every interval before it writes one.
//!
//! # The rule (OP-041-2, as built)
//!
//! - A **slot** record keeps its real window (D89: a block sale is one log of its window). It is
//!   fixed; if it would land on time another record already holds and that record cannot move, it
//!   is not written and waits in `needs_mapping` ([`Decision::Overlap`]).
//! - **Usage** records are laid back to back from 00:00 of the billing day, in `record_key` order,
//!   around the slot windows of that day.
//! - A usage record already in Gauzy **keeps its start** while its minutes still fit there. Moving
//!   it would mean asking Gauzy to hold two intervals over the same minutes for the instant between
//!   two writes — which Gauzy resolves by deleting — so a correction never shuffles its neighbours.
//!   A record that no longer fits (it grew into the next one, or a slot now needs its place) moves
//!   to the first free span.
//! - Every new or moved interval also avoids the place every OTHER record holds in Gauzy right now,
//!   so the order the writes are made in cannot create a transient overlap; a slot that needs the
//!   place a moved record is leaving is written after the move (the writer orders deletes, then
//!   updates, then creates).
//! - A day that cannot hold a record — over 1,440 minutes, or no gap long enough — leaves it
//!   [`Decision::Full`]: nothing partial is written, and the record waits in `needs_mapping` for the
//!   seller to map parallel instances to more employees (US3.2).
//! - **Time this connector did not write is an obstacle too**. Gauzy deletes
//!   whatever it overlaps, not only this connector's logs — a seller's own desktop-timer time during
//!   the sold block, another integration's — so the writer lists the employee's logs for the day
//!   and passes the ones not in its map as `foreign`. Usage records are placed around them; a slot
//!   whose window lands on one is [`Decision::Blocked`] and is not written.

use std::collections::BTreeMap;

use time::{Duration, OffsetDateTime};

/// A half-open interval `[start, end)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interval {
    /// Inclusive start.
    pub start: OffsetDateTime,
    /// Exclusive end.
    pub end: OffsetDateTime,
}

impl Interval {
    /// `[start, start + minutes)`.
    #[must_use]
    pub fn of_minutes(start: OffsetDateTime, minutes: i64) -> Self {
        Self {
            start,
            end: start + Duration::minutes(minutes),
        }
    }

    /// Whether the two share any instant.
    #[must_use]
    pub fn overlaps(&self, other: &Self) -> bool {
        self.start < other.end && other.start < self.end
    }

    /// Whether `self` lies wholly inside `outer`.
    #[must_use]
    pub fn within(&self, outer: &Self) -> bool {
        self.start >= outer.start && self.end <= outer.end
    }

    /// Its length in whole minutes.
    #[must_use]
    pub fn minutes(&self) -> i64 {
        (self.end - self.start).whole_minutes()
    }
}

/// How a record occupies its day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// A slot's real window.
    Fixed(Interval),
    /// A number of minutes the layout places.
    Flow(i64),
}

/// One record of the employee-day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// The record key — the layout's order.
    pub key: String,
    /// Fixed window or minutes to place.
    pub shape: Shape,
    /// Where Gauzy holds it now, if it was written.
    pub current: Option<Interval>,
    /// Corrected to zero minutes: it leaves Gauzy (soft delete).
    pub zero: bool,
}

/// What the writer does with one record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Soft-delete it (a correction to zero).
    Delete,
    /// Hold this interval: create it, update it to here, or leave it as it is.
    Place(Interval),
    /// The day has no room for it.
    Full,
    /// A fixed window lands on time another record holds and cannot give up.
    Overlap,
    /// A fixed window lands on time Gauzy holds that this connector did not write.
    Blocked,
}

/// The first `[s, s + minutes)` inside `window` that overlaps none of `obstacles`.
fn first_fit(window: Interval, minutes: i64, obstacles: &[Interval]) -> Option<Interval> {
    let length = Duration::minutes(minutes);
    let mut blocks: Vec<Interval> = obstacles
        .iter()
        .copied()
        .filter(|block| block.overlaps(&window))
        .collect();
    blocks.sort_by_key(|block| block.start);
    let mut cursor = window.start;
    for block in blocks {
        if cursor + length <= block.start {
            return Some(Interval::of_minutes(cursor, minutes));
        }
        if block.end > cursor {
            cursor = block.end;
        }
    }
    (cursor + length <= window.end).then(|| Interval::of_minutes(cursor, minutes))
}

/// The places Gauzy will still hold after the writes: those of records that neither stay put
/// under a new decision nor move.
fn stuck(held: &[(&str, Interval)], decided: &BTreeMap<&str, Decision>) -> Vec<Interval> {
    held.iter()
        .filter(|(key, _)| {
            matches!(
                decided.get(key),
                Some(Decision::Full | Decision::Overlap | Decision::Blocked) | None
            )
        })
        .map(|(_, interval)| *interval)
        .collect()
}

/// Lays out one employee-day.
///
/// `window` is `[00:00, 24:00)` of the billing day in its zone; `outside` is every interval this
/// connector holds in Gauzy for the employee that is not one of `items` (another day's slot
/// crossing midnight, a record counted in another zone); `foreign` is every interval Gauzy holds
/// for the employee that this connector did not write. Both are immovable here.
#[must_use]
pub fn plan(
    window: Interval,
    items: &[Item],
    outside: &[Interval],
    foreign: &[Interval],
) -> Vec<(String, Decision)> {
    let mut sorted: Vec<&Item> = items.iter().collect();
    sorted.sort_by(|a, b| a.key.cmp(&b.key));
    let mut decided: BTreeMap<&str, Decision> = BTreeMap::new();

    // What Gauzy holds now, other than what is about to be deleted.
    let held: Vec<(&str, Interval)> = sorted
        .iter()
        .filter(|item| !item.zero)
        .filter_map(|item| item.current.map(|current| (item.key.as_str(), current)))
        .collect();
    let held_by_others = |key: &str| -> Vec<Interval> {
        held.iter()
            .filter(|(owner, _)| *owner != key)
            .map(|(_, interval)| *interval)
            .collect()
    };
    let mut taken: Vec<Interval> = Vec::new();

    for item in sorted.iter().filter(|item| item.zero) {
        decided.insert(&item.key, Decision::Delete);
    }
    // Fixed windows: the written ones first (they are where they are), then the new ones.
    let fixed = |written: bool| {
        sorted.iter().filter(move |item| {
            !item.zero && item.current.is_some() == written && matches!(item.shape, Shape::Fixed(_))
        })
    };
    for item in fixed(true).chain(fixed(false)) {
        let Shape::Fixed(window_of_slot) = item.shape else {
            continue;
        };
        let lands_on =
            |others: &[Interval]| others.iter().any(|other| other.overlaps(&window_of_slot));
        if item.current.is_none() && lands_on(foreign) {
            decided.insert(&item.key, Decision::Blocked);
        } else if item.current.is_none() && (lands_on(outside) || lands_on(&taken)) {
            decided.insert(&item.key, Decision::Overlap);
        } else {
            taken.push(window_of_slot);
            decided.insert(&item.key, Decision::Place(window_of_slot));
        }
    }
    // Usage records already in Gauzy stay where they start, while they still fit there.
    let mut movers: Vec<&Item> = Vec::new();
    for item in sorted.iter().filter(|item| !item.zero) {
        let (Shape::Flow(minutes), Some(current)) = (item.shape, item.current) else {
            continue;
        };
        let wanted = Interval::of_minutes(current.start, minutes);
        let fits = wanted.within(&window)
            && !outside
                .iter()
                .chain(foreign)
                .any(|other| other.overlaps(&wanted))
            && !taken.iter().any(|other| other.overlaps(&wanted))
            && !held_by_others(&item.key)
                .iter()
                .any(|other| other.overlaps(&wanted));
        if fits {
            taken.push(wanted);
            decided.insert(&item.key, Decision::Place(wanted));
        } else {
            movers.push(item);
        }
    }
    // New usage records and the ones that must move, in key order, into the first free span.
    movers.extend(sorted.iter().filter(|item| {
        !item.zero && item.current.is_none() && matches!(item.shape, Shape::Flow(_))
    }));
    movers.sort_by(|a, b| a.key.cmp(&b.key));
    for item in movers {
        let Shape::Flow(minutes) = item.shape else {
            continue;
        };
        let mut obstacles: Vec<Interval> = outside.iter().chain(foreign).copied().collect();
        obstacles.extend(taken.iter().copied());
        obstacles.extend(held_by_others(&item.key));
        match first_fit(window, minutes, &obstacles) {
            Some(place) => {
                taken.push(place);
                decided.insert(&item.key, Decision::Place(place));
            }
            None => {
                decided.insert(&item.key, Decision::Full);
            }
        }
    }
    // A record that could neither stay nor move keeps its old place in Gauzy, so a new fixed window
    // over that place cannot be written either.
    let stuck = stuck(&held, &decided);
    for item in fixed(false) {
        if let Some(Decision::Place(place)) = decided.get(item.key.as_str())
            && stuck.iter().any(|other| other.overlaps(place))
        {
            decided.insert(&item.key, Decision::Overlap);
        }
    }
    sorted
        .iter()
        .filter_map(|item| {
            decided
                .get(item.key.as_str())
                .map(|decision| (item.key.clone(), *decision))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::panic, reason = "a failed match is the test failing")]

    use time::macros::datetime;

    use super::{Decision, Interval, Item, Shape, plan};

    fn day() -> Interval {
        Interval {
            start: datetime!(2026-10-05 00:00 UTC),
            end: datetime!(2026-10-06 00:00 UTC),
        }
    }

    fn at(hour: u8, minute: u8) -> time::OffsetDateTime {
        datetime!(2026-10-05 00:00 UTC)
            + time::Duration::hours(i64::from(hour))
            + time::Duration::minutes(i64::from(minute))
    }

    fn flow(key: &str, minutes: i64, current: Option<Interval>) -> Item {
        Item {
            key: key.to_owned(),
            shape: Shape::Flow(minutes),
            current,
            zero: false,
        }
    }

    fn slot(key: &str, from: (u8, u8), to: (u8, u8), written: bool) -> Item {
        let window = Interval {
            start: at(from.0, from.1),
            end: at(to.0, to.1),
        };
        Item {
            key: key.to_owned(),
            shape: Shape::Fixed(window),
            current: written.then_some(window),
            zero: false,
        }
    }

    fn placed(decisions: &[(String, Decision)]) -> Vec<Interval> {
        decisions
            .iter()
            .filter_map(|(_, decision)| match decision {
                Decision::Place(place) => Some(*place),
                _ => None,
            })
            .collect()
    }

    fn assert_disjoint(intervals: &[Interval]) {
        for (i, a) in intervals.iter().enumerate() {
            for b in &intervals[i + 1..] {
                assert!(!a.overlaps(b), "{a:?} overlaps {b:?}");
            }
        }
    }

    #[test]
    fn usage_is_laid_back_to_back_from_midnight_around_a_slot() {
        // Two engagements of one agent (90 and 60 minutes) and a slot from 01:00 to 02:00.
        let decisions = plan(
            day(),
            &[
                flow("k-a", 90, None),
                flow("k-b", 60, None),
                slot("k-s", (1, 0), (2, 0), false),
            ],
            &[],
            &[],
        );
        let get = |key: &str| {
            decisions
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, decision)| *decision)
        };
        // 90 minutes do not fit before the slot's 01:00, so the first goes after it.
        assert_eq!(
            get("k-a"),
            Some(Decision::Place(Interval::of_minutes(at(2, 0), 90)))
        );
        assert_eq!(
            get("k-b"),
            Some(Decision::Place(Interval::of_minutes(at(0, 0), 60)))
        );
        assert_eq!(
            get("k-s"),
            Some(Decision::Place(Interval {
                start: at(1, 0),
                end: at(2, 0)
            }))
        );
        assert_disjoint(&placed(&decisions));
    }

    #[test]
    fn a_correction_keeps_its_start_while_it_fits_and_moves_when_it_does_not() {
        let a = Interval::of_minutes(at(0, 0), 120);
        let b = Interval::of_minutes(at(2, 0), 60);
        // 120 → 138 would run into b: a moves to the first free span instead, b stays put.
        let decisions = plan(
            day(),
            &[flow("k-a", 138, Some(a)), flow("k-b", 60, Some(b))],
            &[],
            &[],
        );
        assert_eq!(
            decisions[0].1,
            Decision::Place(Interval::of_minutes(at(3, 0), 138))
        );
        assert_eq!(decisions[1].1, Decision::Place(b));
        // The control: 120 → 100 fits where it is, so it keeps its start.
        let decisions = plan(
            day(),
            &[flow("k-a", 100, Some(a)), flow("k-b", 60, Some(b))],
            &[],
            &[],
        );
        assert_eq!(
            decisions[0].1,
            Decision::Place(Interval::of_minutes(at(0, 0), 100))
        );
    }

    #[test]
    fn a_day_over_1440_minutes_leaves_the_overflow_unwritten() {
        let decisions = plan(
            day(),
            &[
                flow("k-1", 900, None),
                flow("k-2", 500, None),
                flow("k-3", 60, None),
            ],
            &[],
            &[],
        );
        assert!(matches!(decisions[0].1, Decision::Place(_)));
        assert!(matches!(decisions[1].1, Decision::Place(_)));
        assert_eq!(decisions[2].1, Decision::Full);
    }

    #[test]
    fn a_new_slot_over_a_written_usage_record_moves_the_record_first() {
        let usage = Interval::of_minutes(at(0, 0), 60);
        let decisions = plan(
            day(),
            &[
                flow("k-a", 60, Some(usage)),
                slot("k-s", (0, 30), (1, 30), false),
            ],
            &[],
            &[],
        );
        assert_eq!(
            decisions[0].1,
            Decision::Place(Interval::of_minutes(at(1, 30), 60))
        );
        assert!(matches!(decisions[1].1, Decision::Place(_)));
        assert_disjoint(&placed(&decisions));
    }

    #[test]
    fn two_slots_of_one_employee_over_the_same_minutes_write_one() {
        let decisions = plan(
            day(),
            &[
                slot("k-1", (9, 0), (11, 0), true),
                slot("k-2", (10, 0), (12, 0), false),
            ],
            &[],
            &[],
        );
        assert!(matches!(decisions[0].1, Decision::Place(_)));
        assert_eq!(decisions[1].1, Decision::Overlap);
    }

    #[test]
    fn time_this_connector_did_not_write_blocks_a_slot_and_is_flowed_around() {
        // A seller's own timer log, 09:30–10:30, under a slot sold for 09:00–11:00.
        let timer = Interval {
            start: at(9, 30),
            end: at(10, 30),
        };
        let decisions = plan(
            day(),
            &[slot("k-s", (9, 0), (11, 0), false), flow("k-u", 600, None)],
            &[],
            &[timer],
        );
        assert_eq!(decisions[0].1, Decision::Blocked);
        let Decision::Place(usage) = decisions[1].1 else {
            panic!("the usage record has room around the timer: {decisions:?}");
        };
        assert!(!usage.overlaps(&timer), "{usage:?} lands on the timer");
        // The control: the same records with no foreign time — the slot is written at its window.
        let decisions = plan(
            day(),
            &[slot("k-s", (9, 0), (11, 0), false), flow("k-u", 600, None)],
            &[],
            &[],
        );
        assert!(matches!(decisions[0].1, Decision::Place(_)));
    }

    #[test]
    fn a_zero_is_deleted_and_frees_its_place() {
        let a = Interval::of_minutes(at(0, 0), 60);
        let decisions = plan(
            day(),
            &[
                Item {
                    key: "k-a".to_owned(),
                    shape: Shape::Flow(0),
                    current: Some(a),
                    zero: true,
                },
                flow("k-b", 60, None),
            ],
            &[],
            &[],
        );
        assert_eq!(decisions[0].1, Decision::Delete);
        assert_eq!(decisions[1].1, Decision::Place(a));
    }
}

// SPDX-License-Identifier: Apache-2.0
//! The time-record contract (spec 041): one record per seller, slot, billing day and worker.
//!
//! # Two sources, one shape
//!
//! - **Slot** (block sales, every seller): one record per settled slot, its window split at
//!   midnight into one record per day, `version` 1, reason "Ever Now sale", the seller's account as
//!   the worker. Built from `time.slot_ended` and HELD until the buyer's refusal window has closed
//!   ([`crate::intake`]): a refusal or an upheld dispute refunds the slot in full, and a refunded
//!   slot has no record (FR-006).
//! - **Usage** (pool sales, Feature 039): one record per accepted version's `by_member[]` or
//!   `by_instance[]` entry, minutes as reported, the report's version and `work_summary`. Built
//!   from `usage.accepted` — an event spec 039 publishes and that is not built yet. [`UsageAccepted::parse`] and [`usage_drafts`] are the plug: once spec 039 emits the event the
//!   intake routes it here unchanged.
//!
//! # No buyer in any field
//!
//! D86: nothing about the buyer reaches Gauzy. A record carries the seller's handle, the slot id,
//! the worker and the minutes; the description is "Ever Now · @{handle} · slot {id}". The
//! `time.slot_ended` payload does carry `buyer` — no function here reads it, and the intake test
//! with a dirty fixture is what holds that.
//!
//! # Times
//!
//! There is no profile time zone in this product, so slot records use the spec's fallback, UTC, and
//! split at 00:00 UTC. Usage records use the report's `billing_tz`; this build resolves `UTC` and
//! fixed offsets (`+05:30`), and parks a record in a named zone with a sentence saying so — zone
//! rules arrive with spec 039, whose own report validation needs them first.

use serde_json::Value;
use time::{Date, Duration, OffsetDateTime, Time, UtcOffset};

/// Who a record's time belongs to (FR-001's `worker_kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum WorkerKind {
    /// A seller account, by handle.
    Account,
    /// A team member, by member handle (or position when it has none).
    Member,
    /// An agent instance, by the report's `instance_ref`.
    Instance,
}

impl WorkerKind {
    /// The stored token.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::Account => "account",
            Self::Member => "member",
            Self::Instance => "instance",
        }
    }

    /// The kind a stored token names.
    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        match token {
            "account" => Some(Self::Account),
            "member" => Some(Self::Member),
            "instance" => Some(Self::Instance),
            _ => None,
        }
    }
}

/// Where a record came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A block sale's slot (`ever_now_slot`).
    Slot,
    /// An accepted usage-report version (`ever_now_usage`).
    Usage,
}

impl Source {
    /// The stored token.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::Slot => "ever_now_slot",
            Self::Usage => "ever_now_usage",
        }
    }
}

/// The reason a slot record carries.
pub const SLOT_REASON: &str = "Ever Now sale";
/// The zone slot records are split in: there is no profile time zone, so the spec's fallback.
pub const SLOT_TZ: &str = "UTC";
/// The version every slot record has: a sale is settled once, and a refund is a correction to zero.
pub const SLOT_VERSION: i32 = 1;

/// `ever-now:{workspace or seller}:{slot_id}:{billing_day}:{worker.kind}:{worker.ref}`.
#[must_use]
pub fn record_key(
    owner_ref: &str,
    slot_id: &str,
    day: Date,
    kind: WorkerKind,
    worker_ref: &str,
) -> String {
    format!(
        "ever-now:{owner_ref}:{slot_id}:{day}:{}:{worker_ref}",
        kind.token()
    )
}

/// The description every Gauzy log carries — the seller and the slot, never the buyer.
#[must_use]
pub fn description(seller: &str, slot_id: &str) -> String {
    format!("Ever Now · @{seller} · slot {slot_id}")
}

/// One record, built and not yet stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    /// The idempotency key.
    pub record_key: String,
    /// Slot or usage.
    pub source: Source,
    /// The seller whose time it is.
    pub seller_handle: String,
    /// The slot (for a usage record: the pool it drew from first).
    pub slot_id: String,
    /// The billing day.
    pub billing_day: Date,
    /// The zone the day is counted in.
    pub billing_tz: String,
    /// Whose time.
    pub worker_kind: WorkerKind,
    /// Which worker.
    pub worker_ref: String,
    /// Minutes, `0..=1440`.
    pub minutes: i32,
    /// The version — 1 for a slot ([`SLOT_VERSION`]), the report's for usage.
    pub version: i32,
    /// The usage report, when there is one.
    pub report_id: Option<String>,
    /// Gauzy's `reason`.
    pub reason: String,
    /// A slot record's real window on this day.
    pub window: Option<(OffsetDateTime, OffsetDateTime)>,
}

/// What the intake needs to know about one sold slot, read through the auction plugin's store by
/// the composition root (constitution I: this plugin reads no other plugin's tables).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotFacts {
    /// The slot id.
    pub slot_id: String,
    /// The seller's handle.
    pub seller: String,
    /// When the block starts.
    pub start: OffsetDateTime,
    /// When it ends.
    pub end: OffsetDateTime,
    /// The release gate: `none` | `pending` | `released` | `disputed` | `refunded` | `void`.
    pub release_state: String,
    /// Whether this is a pool sale (Feature 039): its minutes arrive as `usage.accepted`, so its
    /// `time.slot_ended` builds nothing. Always false until spec 039's pools are built.
    pub pool: bool,
}

/// What the gate says about a held slot record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    /// The time was given and nothing can refund it now: write the record.
    Release,
    /// A refusal is open: wait for its resolution.
    Wait,
    /// Refunded in full (a refusal upheld, or cancelled before the start), or never paid for (a
    /// `void` block, whose capture was declined): no record.
    NoRecord,
}

/// The gate's verdict for a slot whose refusal window has closed.
#[must_use]
pub fn gate(facts: &SlotFacts) -> Gate {
    if facts.pool {
        return Gate::NoRecord;
    }
    match facts.release_state.as_str() {
        // `void` (spec 033): the capture was declined, so the block was never paid for and never
        // ended — nothing was sold, so nothing reaches the seller's books.
        "refunded" | "void" => Gate::NoRecord,
        "disputed" => Gate::Wait,
        _ => Gate::Release,
    }
}

/// The pieces of `[start, end)` on each UTC day it touches.
fn utc_days(
    start: OffsetDateTime,
    end: OffsetDateTime,
) -> Vec<(Date, OffsetDateTime, OffsetDateTime)> {
    let start = start.to_offset(UtcOffset::UTC);
    let end = end.to_offset(UtcOffset::UTC);
    let mut out = Vec::new();
    let mut cursor = start;
    while cursor < end {
        let day = cursor.date();
        let next_midnight = day
            .next_day()
            .map_or(end, |next| next.with_time(Time::MIDNIGHT).assume_utc());
        let piece_end = next_midnight.min(end);
        out.push((day, cursor, piece_end));
        cursor = piece_end;
    }
    out
}

/// A slot's pieces, one per UTC day its window touches, each with the whole minutes it counts for.
///
/// The minutes are cut from the slot's own length and not from each piece, so they add up to what
/// was sold: 23:32:20 to 00:32:20 is 27 and 33, never 27 and 32. A piece shorter than a minute
/// counts as one, taken from its neighbour: 0 minutes means "corrected to zero" everywhere in this
/// plugin, and dropping the piece instead left its seconds out of Gauzy. Gauzy counts a log in
/// whole seconds, so a piece under one second would be a log of nothing; that one is left out.
fn slot_pieces(
    start: OffsetDateTime,
    end: OffsetDateTime,
) -> Vec<(Date, OffsetDateTime, OffsetDateTime, i32)> {
    let sold = (end - start).whole_minutes();
    if sold <= 0 {
        return Vec::new();
    }
    let mut days = utc_days(start, end);
    days.retain(|(_, from, to)| *to - *from >= Duration::SECOND);
    let mut later = i64::try_from(days.len()).unwrap_or(i64::MAX);
    let mut counted = 0;
    days.into_iter()
        .filter_map(|(day, from, to)| {
            later -= 1;
            // Every later piece still needs its minute; the last one takes what is left.
            let until = if later == 0 {
                sold
            } else {
                (to - start).whole_minutes().min(sold - later)
            };
            let minutes = (until - counted).max(1);
            counted += minutes;
            Some((day, from, to, i32::try_from(minutes).ok()?))
        })
        .collect()
}

/// A slot's records: one per UTC day of its window, none for a pool sale (FR-006).
#[must_use]
pub fn slot_drafts(owner_ref: &str, facts: &SlotFacts) -> Vec<Draft> {
    if facts.pool {
        return Vec::new();
    }
    slot_pieces(facts.start, facts.end)
        .into_iter()
        .map(|(day, from, to, minutes)| Draft {
            record_key: record_key(
                owner_ref,
                &facts.slot_id,
                day,
                WorkerKind::Account,
                &facts.seller,
            ),
            source: Source::Slot,
            seller_handle: facts.seller.clone(),
            slot_id: facts.slot_id.clone(),
            billing_day: day,
            billing_tz: SLOT_TZ.to_owned(),
            worker_kind: WorkerKind::Account,
            worker_ref: facts.seller.clone(),
            minutes,
            version: SLOT_VERSION,
            report_id: None,
            reason: SLOT_REASON.to_owned(),
            window: Some((from, to)),
        })
        .collect()
}

/// One accepted usage-report version (Feature 039 FR-024a), as far as this connector needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageAccepted {
    /// The report.
    pub report_id: String,
    /// Its accepted version.
    pub version: i32,
    /// The billing day.
    pub billing_day: Date,
    /// The zone the day is counted in.
    pub billing_tz: String,
    /// `(kind, ref, minutes)` per `by_member[]` / `by_instance[]` entry.
    pub entries: Vec<(WorkerKind, String, i32)>,
    /// The pools drawn from, earliest-expiring first.
    pub drawn_from: Vec<String>,
    /// The engagement the report is for.
    pub engagement_ref: String,
    /// The report's `work_summary`.
    pub work_summary: String,
    /// All the report's minutes, for the case with no per-worker entries.
    pub minutes: i32,
}

fn minutes_of(entry: &Value) -> Option<i32> {
    entry
        .get("minutes")
        .and_then(Value::as_i64)
        .and_then(|minutes| i32::try_from(minutes).ok())
        .filter(|minutes| (0..=1440).contains(minutes))
}

impl UsageAccepted {
    /// Reads a `usage.accepted` payload.
    ///
    /// # Errors
    /// A sentence naming the field that is missing or out of range.
    pub fn parse(data: &Value) -> Result<Self, String> {
        let text = |key: &str| data.get(key).and_then(Value::as_str).map(str::to_owned);
        let report_id = text("report_id").ok_or("usage.accepted has no report_id")?;
        let version = data
            .get("version")
            .and_then(Value::as_i64)
            .and_then(|version| i32::try_from(version).ok())
            .filter(|version| *version >= 1)
            .ok_or("usage.accepted has no version")?;
        let billing_day = text("billing_day")
            .and_then(|day| {
                Date::parse(
                    &day,
                    time::macros::format_description!("[year]-[month]-[day]"),
                )
                .ok()
            })
            .ok_or("usage.accepted has no billing_day")?;
        let mut entries = Vec::new();
        for entry in data
            .get("by_member")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let who = entry
                .get("member_handle")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or_else(|| {
                    entry.get("position").map(|position| {
                        position
                            .as_str()
                            .map_or_else(|| position.to_string(), str::to_owned)
                    })
                });
            if let (Some(who), Some(minutes)) = (who, minutes_of(entry)) {
                entries.push((WorkerKind::Member, who, minutes));
            }
        }
        for entry in data
            .get("by_instance")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let who = entry.get("instance_ref").and_then(Value::as_str);
            if let (Some(who), Some(minutes)) = (who, minutes_of(entry)) {
                entries.push((WorkerKind::Instance, who.to_owned(), minutes));
            }
        }
        Ok(Self {
            report_id,
            version,
            billing_day,
            billing_tz: text("billing_tz").unwrap_or_else(|| "UTC".to_owned()),
            entries,
            drawn_from: data
                .get("drawn_from")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|entry| entry.get("slot_id").and_then(Value::as_str))
                .map(str::to_owned)
                .collect(),
            engagement_ref: text("engagement_ref").unwrap_or_default(),
            work_summary: text("work_summary").unwrap_or_default(),
            minutes: minutes_of(data).unwrap_or(0),
        })
    }
}

/// A usage version's records: one per worker entry (or one for the seller's account when the
/// report names no worker), keyed on the pool the report drew from first.
///
/// The key carries a slot because the contract does. `pinned` is the slot an earlier version of the
/// same report was keyed on (`store::apply_usage` reads it): a later version that draws from
/// another pool first must still land on the same keys, or it would be a second record of the same
/// minutes. With nothing pinned, the version's first `drawn_from` pool is used; a version that drew
/// nothing (overage only) is keyed on its engagement instead.
#[must_use]
pub fn usage_drafts(
    owner_ref: &str,
    seller: &str,
    usage: &UsageAccepted,
    pinned: Option<&str>,
) -> Vec<Draft> {
    let slot_id = pinned.map_or_else(
        || {
            usage
                .drawn_from
                .first()
                .cloned()
                .unwrap_or_else(|| format!("engagement-{}", usage.engagement_ref))
        },
        str::to_owned,
    );
    let entries = if usage.entries.is_empty() {
        vec![(WorkerKind::Account, seller.to_owned(), usage.minutes)]
    } else {
        usage.entries.clone()
    };
    let reason = if usage.work_summary.trim().is_empty() {
        "Ever Now usage".to_owned()
    } else {
        usage.work_summary.chars().take(200).collect()
    };
    entries
        .into_iter()
        .map(|(kind, who, minutes)| Draft {
            record_key: record_key(owner_ref, &slot_id, usage.billing_day, kind, &who),
            source: Source::Usage,
            seller_handle: seller.to_owned(),
            slot_id: slot_id.clone(),
            billing_day: usage.billing_day,
            billing_tz: usage.billing_tz.clone(),
            worker_kind: kind,
            worker_ref: who,
            minutes,
            version: usage.version,
            report_id: Some(usage.report_id.clone()),
            reason: reason.clone(),
            window: None,
        })
        .collect()
}

/// `[00:00, 24:00)` of `day` in `tz`, or `None` for a zone this build cannot resolve.
///
/// `UTC` (and its spellings) and fixed offsets (`+05:30`, `-08:00`) are resolved; a named zone such
/// as `Europe/Paris` is not — its offset depends on the date's rules, and guessing one would lay
/// the day an hour off twice a year.
#[must_use]
pub fn day_window(day: Date, tz: &str) -> Option<(OffsetDateTime, OffsetDateTime)> {
    let offset = match tz.trim() {
        "UTC" | "Etc/UTC" | "Z" | "GMT" | "Etc/GMT" => UtcOffset::UTC,
        fixed => UtcOffset::parse(
            fixed,
            time::macros::format_description!("[offset_hour sign:mandatory]:[offset_minute]"),
        )
        .ok()?,
    };
    let start = day.with_time(Time::MIDNIGHT).assume_offset(offset);
    Some((start, start + Duration::DAY))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, reason = "a failed expect is the test failing")]

    use serde_json::json;
    use time::macros::{date, datetime};
    use time::{Duration, OffsetDateTime};

    use super::{SlotFacts, UsageAccepted, WorkerKind, day_window, slot_drafts, usage_drafts};

    fn facts(start: time::OffsetDateTime, end: time::OffsetDateTime) -> SlotFacts {
        SlotFacts {
            slot_id: "01SLOT".to_owned(),
            seller: "maria".to_owned(),
            start,
            end,
            release_state: "none".to_owned(),
            pool: false,
        }
    }

    #[test]
    fn a_slot_across_midnight_is_one_record_per_utc_day() {
        let drafts = slot_drafts(
            "ws1",
            &facts(
                datetime!(2026-10-01 22:00 UTC),
                datetime!(2026-10-02 01:30 UTC),
            ),
        );
        assert_eq!(drafts.len(), 2);
        assert_eq!(drafts[0].minutes, 120);
        assert_eq!(drafts[1].minutes, 90);
        assert_eq!(
            drafts[0].record_key,
            "ever-now:ws1:01SLOT:2026-10-01:account:maria"
        );
        assert_eq!(drafts[1].billing_day, date!(2026 - 10 - 02));
        // The control: a slot inside one day is exactly one record of its whole length.
        let one = slot_drafts(
            "ws1",
            &facts(
                datetime!(2026-10-01 09:00 UTC),
                datetime!(2026-10-01 11:00 UTC),
            ),
        );
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].minutes, 120);
    }

    /// The minutes of each record, and the time its window spans, for a slot of `start` to `end`.
    fn split(start: OffsetDateTime, end: OffsetDateTime) -> (Vec<i32>, Duration) {
        let drafts = slot_drafts("ws1", &facts(start, end));
        let logged = drafts
            .iter()
            .filter_map(|draft| draft.window)
            .map(|(from, to)| to - from)
            .sum();
        (drafts.iter().map(|draft| draft.minutes).collect(), logged)
    }

    #[test]
    fn a_slot_that_crosses_midnight_by_seconds_is_logged_whole() {
        // 24 seconds after midnight, and 24 seconds before it: neither side is dropped.
        for (start, end, minutes) in [
            (
                datetime!(2026-12-24 23:00:24 UTC),
                datetime!(2026-12-25 00:00:24 UTC),
                [59, 1],
            ),
            (
                datetime!(2026-12-24 23:59:36 UTC),
                datetime!(2026-12-25 00:59:36 UTC),
                [1, 59],
            ),
            // Both pieces are long and neither is a whole number of minutes.
            (
                datetime!(2026-12-24 23:32:20.4 UTC),
                datetime!(2026-12-25 00:32:20.4 UTC),
                [27, 33],
            ),
        ] {
            assert_eq!(
                split(start, end),
                (minutes.to_vec(), Duration::HOUR),
                "{start} to {end}"
            );
        }
        // Over a whole day in the middle, each day within the 1,440 minutes the column allows.
        assert_eq!(
            split(
                datetime!(2026-12-24 23:59:36 UTC),
                datetime!(2026-12-26 01:59:36 UTC)
            ),
            (vec![1, 1_439, 120], Duration::hours(26))
        );
    }

    #[test]
    fn a_piece_under_a_second_is_left_out_and_the_minutes_still_add_up() {
        // Gauzy counts whole seconds: 0.3 of one would be a log of nothing.
        assert_eq!(
            split(
                datetime!(2026-12-24 23:00:00.3 UTC),
                datetime!(2026-12-25 00:00:00.3 UTC)
            ),
            (vec![60], Duration::HOUR - Duration::milliseconds(300))
        );
        // The control: a slot that ends exactly at midnight has one record, on the day it ran.
        assert_eq!(
            split(
                datetime!(2026-12-24 23:00 UTC),
                datetime!(2026-12-25 00:00 UTC)
            ),
            (vec![60], Duration::HOUR)
        );
    }

    #[test]
    fn a_void_or_refunded_block_has_no_record_and_a_released_one_does() {
        use super::{Gate, gate};
        let mut block = facts(
            datetime!(2026-10-01 09:00 UTC),
            datetime!(2026-10-01 11:00 UTC),
        );
        for (state, expected) in [
            ("void", Gate::NoRecord),
            ("refunded", Gate::NoRecord),
            ("disputed", Gate::Wait),
            // The controls: a sale that settled at once, and one released from escrow.
            ("none", Gate::Release),
            ("released", Gate::Release),
        ] {
            state.clone_into(&mut block.release_state);
            assert_eq!(gate(&block), expected, "{state}");
        }
    }

    #[test]
    fn a_pool_sale_builds_no_slot_record() {
        let mut pool = facts(
            datetime!(2026-10-01 09:00 UTC),
            datetime!(2026-10-01 11:00 UTC),
        );
        pool.pool = true;
        assert!(slot_drafts("ws1", &pool).is_empty());
    }

    #[test]
    fn a_usage_version_is_one_record_per_worker_keyed_on_the_first_pool() {
        let usage = UsageAccepted::parse(&json!({
            "schema_version": 1, "report_id": "r1", "version": 2, "minutes": 138,
            "billing_day": "2026-10-03", "billing_tz": "UTC", "engagement_ref": "eng-1",
            "by_instance": [{"instance_ref": "inst-a", "minutes": 90}, {"instance_ref": "inst-b", "minutes": 48}],
            "by_member": [], "drawn_from": [{"slot_id": "01POOL", "minutes": 138}],
            "work_summary": "triaged the queue", "buyer": "01BUYER"
        }))
        .expect("parses");
        let drafts = usage_drafts("ws1", "agent-x", &usage, None);
        assert_eq!(drafts.len(), 2);
        assert_eq!(
            drafts[0].record_key,
            "ever-now:ws1:01POOL:2026-10-03:instance:inst-a"
        );
        assert_eq!((drafts[0].minutes, drafts[0].version), (90, 2));
        assert_eq!(drafts[1].worker_kind, WorkerKind::Instance);
        assert_eq!(drafts[1].reason, "triaged the queue");
        assert!(drafts.iter().all(|draft| draft.window.is_none()));
    }

    #[test]
    fn a_fixed_offset_resolves_and_a_named_zone_does_not() {
        let (start, end) = day_window(date!(2026 - 10 - 03), "+05:30").expect("a fixed offset");
        assert_eq!(start, datetime!(2026-10-03 00:00 +05:30));
        assert_eq!((end - start).whole_minutes(), 1440);
        assert!(day_window(date!(2026 - 10 - 03), "UTC").is_some());
        assert!(day_window(date!(2026 - 10 - 03), "Europe/Paris").is_none());
    }
}

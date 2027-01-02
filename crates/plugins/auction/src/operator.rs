// SPDX-License-Identifier: Apache-2.0
//! Operator windows and the scheduled start (spec 034 FR-037–FR-043, ruling D120).
//!
//! # Two start rules, one listing attribute
//!
//! Under `queue` — the default, and today's rule byte for byte — a sale starts at
//! `max(close, queue_until) + lead` ([`crate::engine::slot_commitment`]). Under `operator_slots` the
//! seller (or its Ever Ops) pushes **windows** in which its operators can start new work, each with
//! a capacity, and a sale starts at the first instant inside a window with free capacity, which it
//! then books (FR-039). The rule is chosen by the seller on the listing and is never read from a
//! kind or a badge (D50 §1).
//!
//! # How it meets the engine
//!
//! The engine stays a pure function of the listing and the round. For an operator-slot listing the
//! start is computed HERE, before the engine runs, and handed to it as a queue tail with no lead —
//! so every effect the engine composes (the events, the end-of-block job, the transfer's due date)
//! is computed from the start the buyer is committed to, not patched afterwards.
//!
//! # Capacity is serialised by the window row
//!
//! A window's capacity counts sales that START in it: `booked` plus its live holds may never
//! exceed it. Every writer locks the window rows it reads (`FOR UPDATE`) before deciding, so two
//! concurrent checkouts against the last free unit get different starts (FR-040, SC-005).

use ever_now_core::{EverNowError, Result};
use sqlx::{PgConnection, Row as _};
use time::{Duration, OffsetDateTime};
use ulid::Ulid;

use crate::store::upstream;

/// How far ahead a seller's windows are read and pushed (OP-034-10).
pub const HORIZON: Duration = Duration::days(14);
/// The most windows one push may carry (FR-041).
pub const MAX_WINDOWS: usize = 500;
/// The shortest window (FR-041).
pub const MIN_WINDOW: Duration = Duration::minutes(15);
/// The longest window (FR-041).
pub const MAX_WINDOW: Duration = Duration::hours(24);

/// The sentence a buyer reads when no start can be offered (FR-042).
pub const NO_START: &str = "No start available in the next 14 days";

/// When a sold slot starts (FR-038).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StartRule {
    /// After the queue of slots already sold, plus the lead (D34, D36).
    #[default]
    Queue,
    /// At the first free operator window.
    OperatorSlots,
}

impl StartRule {
    /// The stored and wire spelling.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::Queue => "queue",
            Self::OperatorSlots => "operator_slots",
        }
    }

    /// Parses the stored or wire spelling; `None` for anything else.
    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        [Self::Queue, Self::OperatorSlots]
            .into_iter()
            .find(|rule| rule.token() == token)
    }
}

/// One operator window, with what is already committed in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    /// When starts may begin.
    pub start_at: OffsetDateTime,
    /// When starts must have begun by (exclusive).
    pub end_at: OffsetDateTime,
    /// How many sales may start in it.
    pub capacity: i32,
    /// Sales committed to start in it.
    pub booked: i32,
    /// Live holds on it (checkouts and open rounds), not counting the caller's own.
    pub held: i32,
}

impl Window {
    /// What is still free.
    #[must_use]
    pub const fn free(&self) -> i32 {
        self.capacity - self.booked - self.held
    }
}

/// The start under the operator-slot rule (FR-039): the first instant `t ≥ earliest` inside a
/// window with free capacity, `t = max(earliest, window.start_at)`, `t < window.end_at`. Answers
/// the window's own start (its key) beside `t`; `None` when no window qualifies.
///
/// `windows` need not be sorted; the earliest qualifying window wins.
#[must_use]
pub fn first_start(
    windows: &[Window],
    earliest: OffsetDateTime,
) -> Option<(OffsetDateTime, OffsetDateTime)> {
    windows
        .iter()
        .filter(|window| window.free() > 0)
        .filter_map(|window| {
            let start = core::cmp::max(earliest, window.start_at);
            (start < window.end_at).then_some((window.start_at, start))
        })
        .min_by_key(|(window, start)| (*start, *window))
}

/// Who holds a unit of a window's capacity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holder<'a> {
    /// A buy-now checkout, by its bid's idempotency key — the same key the booking re-presents.
    Checkout(&'a str),
    /// An open auction round, by its id.
    Round(&'a str),
    /// A sold slot, by its id — the booking itself.
    Slot(&'a str),
    /// An approved trial application, by its id, until it is paid or runs out (spec 040).
    Trial(&'a str),
}

impl<'a> Holder<'a> {
    const fn class(self) -> &'static str {
        match self {
            Self::Checkout(_) => "checkout",
            Self::Round(_) => "round",
            Self::Slot(_) => "slot",
            Self::Trial(_) => "trial",
        }
    }

    const fn id(self) -> &'a str {
        match self {
            Self::Checkout(id) | Self::Round(id) | Self::Slot(id) | Self::Trial(id) => id,
        }
    }
}

/// The seller's windows overlapping `[from, from + HORIZON)`, each with its live holds counted
/// (`except` excluded — a caller's own hold is capacity it already has). With `lock`, the window
/// rows are locked for the rest of the transaction, which is what serialises capacity.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn windows(
    conn: &mut PgConnection,
    seller: &str,
    from: OffsetDateTime,
    lock: bool,
    except: Option<Holder<'_>>,
) -> Result<Vec<Window>> {
    // Two literals, chosen by a bool this module owns — nothing from a request reaches the SQL.
    // `held` is the window's own counter, so a locked read sees every hold committed before the
    // lock was granted. The caller's own hold is capacity it already has, so it is subtracted.
    let sql = if lock {
        "SELECT w.start_at, w.end_at, w.capacity, w.booked,
                w.held - (SELECT count(*) FROM p_auction.operator_hold h
                           WHERE h.seller = w.seller AND h.start_at = w.start_at
                             AND h.state = 'held' AND h.holder_kind = $4
                             AND h.holder_id = $5)::INT AS held
           FROM p_auction.operator_slot w
          WHERE w.seller = $1 AND w.end_at > $2 AND w.start_at < $3
          ORDER BY w.start_at
          FOR UPDATE OF w"
    } else {
        "SELECT w.start_at, w.end_at, w.capacity, w.booked,
                w.held - (SELECT count(*) FROM p_auction.operator_hold h
                           WHERE h.seller = w.seller AND h.start_at = w.start_at
                             AND h.state = 'held' AND h.holder_kind = $4
                             AND h.holder_id = $5)::INT AS held
           FROM p_auction.operator_slot w
          WHERE w.seller = $1 AND w.end_at > $2 AND w.start_at < $3
          ORDER BY w.start_at"
    };
    let (class, id) = except.map_or(("", ""), |holder| (holder.class(), holder.id()));
    let rows = sqlx::query(sql)
        .bind(seller)
        .bind(from)
        .bind(from + HORIZON)
        .bind(class)
        .bind(id)
        .fetch_all(&mut *conn)
        .await
        .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            Ok(Window {
                start_at: row.try_get("start_at").map_err(upstream)?,
                end_at: row.try_get("end_at").map_err(upstream)?,
                capacity: row.try_get("capacity").map_err(upstream)?,
                booked: row.try_get("booked").map_err(upstream)?,
                held: row.try_get("held").map_err(upstream)?,
            })
        })
        .collect()
}

/// The window a holder's live hold is on, if it has one.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn live_hold(
    conn: &mut PgConnection,
    seller: &str,
    holder: Holder<'_>,
) -> Result<Option<OffsetDateTime>> {
    sqlx::query_scalar(
        "SELECT start_at FROM p_auction.operator_hold
          WHERE seller = $1 AND holder_kind = $2 AND holder_id = $3 AND state = 'held'",
    )
    .bind(seller)
    .bind(holder.class())
    .bind(holder.id())
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)
}

/// Holds one unit of the window starting `window` for `holder`, and answers whether it did.
///
/// The unit is taken by ONE guarded `UPDATE` of the window row (`booked + held < capacity`), so two
/// concurrent holders serialise on that row and the second finds it full rather than both taking
/// the last unit (FR-040, SC-005). A holder already holding keeps the hold it has (`true`).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn hold(
    conn: &mut PgConnection,
    seller: &str,
    window: OffsetDateTime,
    holder: Holder<'_>,
    now: OffsetDateTime,
) -> Result<bool> {
    if live_hold(conn, seller, holder).await?.is_some() {
        return Ok(true);
    }
    let taken = sqlx::query(
        "UPDATE p_auction.operator_slot SET held = held + 1, updated_at = $3
          WHERE seller = $1 AND start_at = $2 AND booked + held < capacity",
    )
    .bind(seller)
    .bind(window)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?
    .rows_affected();
    if taken == 0 {
        return Ok(false);
    }
    sqlx::query(
        "INSERT INTO p_auction.operator_hold
             (id, seller, start_at, holder_kind, holder_id, state, created_at)
         VALUES ($1, $2, $3, $4, $5, 'held', $6)",
    )
    .bind(Ulid::new().to_string())
    .bind(seller)
    .bind(window)
    .bind(holder.class())
    .bind(holder.id())
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(true)
}

/// Holds the first free window at or after `earliest` for `holder`, trying the next one when a
/// concurrent holder took the last unit of a window first. Answers `(window, start)`, or `None`
/// when no window in the horizon has room.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn hold_first(
    conn: &mut PgConnection,
    seller: &str,
    earliest: OffsetDateTime,
    holder: Holder<'_>,
    now: OffsetDateTime,
) -> Result<Option<(OffsetDateTime, OffsetDateTime)>> {
    let mut candidates = windows(conn, seller, now, false, Some(holder)).await?;
    loop {
        let Some((window, start)) = first_start(&candidates, earliest) else {
            return Ok(None);
        };
        if hold(conn, seller, window, holder, now).await? {
            return Ok(Some((window, start)));
        }
        // Taken since the read: that window is full for this caller, the next one may not be.
        candidates.retain(|candidate| candidate.start_at != window);
    }
}

/// A start held for somebody, and how long its window stays open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeldStart {
    /// The start.
    pub start_at: OffsetDateTime,
    /// When the window it is in ends: no start in it is possible from then on.
    pub window_end: OffsetDateTime,
}

/// Holds the start at `wanted` for `holder`: the free window it falls in. `None` when no window
/// with room covers it, which a seller picking a start is told rather than given another.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn hold_at(
    conn: &mut PgConnection,
    seller: &str,
    wanted: OffsetDateTime,
    holder: Holder<'_>,
    now: OffsetDateTime,
) -> Result<Option<HeldStart>> {
    let covering: Vec<Window> = windows(conn, seller, now, true, Some(holder))
        .await?
        .into_iter()
        .filter(|window| window.start_at <= wanted)
        .collect();
    let Some((window, start_at)) = first_start(&covering, wanted) else {
        return Ok(None);
    };
    hold_locked(conn, seller, &covering, (window, start_at), holder, now).await
}

/// Holds the first start at or after `earliest` for `holder`, or `None` when no window in the
/// horizon has room. As [`hold_first`], with the window's end beside the start.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn hold_next(
    conn: &mut PgConnection,
    seller: &str,
    earliest: OffsetDateTime,
    holder: Holder<'_>,
    now: OffsetDateTime,
) -> Result<Option<HeldStart>> {
    let open = windows(conn, seller, now, true, Some(holder)).await?;
    let Some(chosen) = first_start(&open, earliest) else {
        return Ok(None);
    };
    hold_locked(conn, seller, &open, chosen, holder, now).await
}

/// Takes the unit of a window the caller read under its lock, so the capacity it saw is the
/// capacity there is.
async fn hold_locked(
    conn: &mut PgConnection,
    seller: &str,
    read: &[Window],
    (window, start_at): (OffsetDateTime, OffsetDateTime),
    holder: Holder<'_>,
    now: OffsetDateTime,
) -> Result<Option<HeldStart>> {
    if !hold(conn, seller, window, holder, now).await? {
        return Ok(None);
    }
    let window_end = read
        .iter()
        .find(|candidate| candidate.start_at == window)
        .map_or(start_at, |candidate| candidate.end_at);
    Ok(Some(HeldStart {
        start_at,
        window_end,
    }))
}

/// Releases a holder's live hold, if it has one (an intent expired or failed, a round lapsed).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn release(
    conn: &mut PgConnection,
    holder: Holder<'_>,
    now: OffsetDateTime,
) -> Result<bool> {
    let released = sqlx::query(
        "UPDATE p_auction.operator_hold SET state = 'released', settled_at = $3
          WHERE holder_kind = $1 AND holder_id = $2 AND state = 'held'
      RETURNING seller, start_at",
    )
    .bind(holder.class())
    .bind(holder.id())
    .bind(now)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    let Some(row) = released else {
        return Ok(false);
    };
    let seller: String = row.try_get("seller").map_err(upstream)?;
    let start_at: OffsetDateTime = row.try_get("start_at").map_err(upstream)?;
    // The window may have been removed by a push since (only an empty one is); then there is no
    // counter left to give the unit back to.
    sqlx::query(
        "UPDATE p_auction.operator_slot SET held = GREATEST(held - 1, 0), updated_at = $3
          WHERE seller = $1 AND start_at = $2",
    )
    .bind(&seller)
    .bind(start_at)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    settle(conn, &seller, start_at, now).await?;
    Ok(true)
}

/// Brings a window kept above what the seller pushed back toward it, now that a unit came back:
/// `capacity` never drops below what is still booked or held, and a withdrawn window (pushed `0`)
/// with nothing left in it is removed. Without this a window the seller took away would become
/// sellable again the moment its last hold released.
async fn settle(
    conn: &mut PgConnection,
    seller: &str,
    start_at: OffsetDateTime,
    now: OffsetDateTime,
) -> Result<()> {
    sqlx::query(
        "UPDATE p_auction.operator_slot
            SET capacity = GREATEST(pushed_capacity, booked + held, 1), updated_at = $3
          WHERE seller = $1 AND start_at = $2 AND capacity > pushed_capacity",
    )
    .bind(seller)
    .bind(start_at)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    sqlx::query(
        "DELETE FROM p_auction.operator_slot
          WHERE seller = $1 AND start_at = $2 AND pushed_capacity = 0 AND booked = 0 AND held = 0",
    )
    .bind(seller)
    .bind(start_at)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// Books the window starting `window` for the sold slot `slot_id`: the converting holder's hold (if
/// any) is settled, and the window's `booked` count moves by one. In the sale's transaction.
///
/// # Errors
/// [`EverNowError::Conflict`] when the window is already full — the caller's capacity check and this
/// write disagree, which the window lock makes impossible unless a caller skipped it;
/// [`EverNowError::Upstream`] on storage failure.
pub async fn book(
    conn: &mut PgConnection,
    seller: &str,
    window: OffsetDateTime,
    slot_id: &str,
    converting: Option<Holder<'_>>,
    now: OffsetDateTime,
) -> Result<()> {
    if let Some(holder) = converting {
        // Its unit comes back to its window first, so a hold converting in place books the unit
        // it was keeping.
        release(conn, holder, now).await?;
    }
    let moved = sqlx::query(
        "UPDATE p_auction.operator_slot SET booked = booked + 1, updated_at = $3
          WHERE seller = $1 AND start_at = $2 AND booked + held < capacity",
    )
    .bind(seller)
    .bind(window)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?
    .rows_affected();
    if moved == 0 {
        return Err(EverNowError::conflict(format!(
            "the operator window at {window} is full; the start must be recomputed"
        )));
    }
    sqlx::query(
        "INSERT INTO p_auction.operator_hold
             (id, seller, start_at, holder_kind, holder_id, state, created_at, settled_at)
         VALUES ($1, $2, $3, 'slot', $4, 'booked', $5, $5)",
    )
    .bind(Ulid::new().to_string())
    .bind(seller)
    .bind(window)
    .bind(slot_id)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// Releases a sold slot's booking — a cancellation before start (D74 2.10). A slot with no
/// booking (a `queue` sale) is a no-op.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn release_booking(
    conn: &mut PgConnection,
    slot_id: &str,
    now: OffsetDateTime,
) -> Result<bool> {
    let row = sqlx::query(
        "UPDATE p_auction.operator_hold SET state = 'released', settled_at = $2
          WHERE holder_kind = 'slot' AND holder_id = $1 AND state = 'booked'
      RETURNING seller, start_at",
    )
    .bind(slot_id)
    .bind(now)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    let Some(row) = row else {
        return Ok(false);
    };
    let seller: String = row.try_get("seller").map_err(upstream)?;
    let start_at: OffsetDateTime = row.try_get("start_at").map_err(upstream)?;
    sqlx::query(
        "UPDATE p_auction.operator_slot SET booked = GREATEST(booked - 1, 0), updated_at = $3
          WHERE seller = $1 AND start_at = $2",
    )
    .bind(&seller)
    .bind(start_at)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    settle(conn, &seller, start_at, now).await?;
    Ok(true)
}

/// One window as a seller pushes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PushedWindow {
    /// When starts may begin — aligned to the minute.
    pub start_at: OffsetDateTime,
    /// When starts must have begun by — aligned to the minute.
    pub end_at: OffsetDateTime,
    /// How many sales may start in it.
    pub capacity: i32,
}

/// A pushed window that could not be applied as pushed (FR-041).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Conflict {
    /// The window's start.
    #[serde(with = "time::serde::rfc3339")]
    pub start_at: OffsetDateTime,
    /// What was kept, in words.
    pub reason: String,
    /// The capacity now in force.
    pub capacity: i32,
    /// What is booked or held in it.
    pub committed: i32,
}

fn aligned(at: OffsetDateTime) -> bool {
    at.second() == 0 && at.nanosecond() == 0
}

/// Checks a push before anything is written: count, lengths, alignment, the horizon, overlaps.
///
/// # Errors
/// [`EverNowError::Invalid`] naming the first window that breaks a rule.
pub fn validate(pushed: &[PushedWindow], now: OffsetDateTime) -> Result<Vec<PushedWindow>> {
    if pushed.len() > MAX_WINDOWS {
        return Err(EverNowError::invalid(format!(
            "at most {MAX_WINDOWS} windows per push; this one has {}",
            pushed.len()
        )));
    }
    let mut sorted = pushed.to_vec();
    sorted.sort_by_key(|window| window.start_at);
    for window in &sorted {
        let length = window.end_at - window.start_at;
        if !aligned(window.start_at) || !aligned(window.end_at) {
            return Err(EverNowError::invalid(format!(
                "the window at {} is not aligned to the minute",
                window.start_at
            )));
        }
        if length < MIN_WINDOW || length > MAX_WINDOW {
            return Err(EverNowError::invalid(format!(
                "the window at {} lasts {length}; a window lasts 15 minutes to 24 hours",
                window.start_at
            )));
        }
        if window.capacity <= 0 {
            return Err(EverNowError::invalid(format!(
                "the window at {} has capacity {}; capacity is at least 1",
                window.start_at, window.capacity
            )));
        }
        if window.end_at <= now || window.start_at >= now + HORIZON {
            return Err(EverNowError::invalid(format!(
                "the window at {} is outside the next 14 days",
                window.start_at
            )));
        }
    }
    for pair in sorted.windows(2) {
        if pair[1].start_at < pair[0].end_at {
            return Err(EverNowError::invalid(format!(
                "the windows at {} and {} overlap",
                pair[0].start_at, pair[1].start_at
            )));
        }
    }
    Ok(sorted)
}

/// Replaces the seller's windows in `[now, now + HORIZON)` with `pushed`, keeping every booked or
/// held unit (FR-041): a window removed or shrunk below what it holds keeps that much and is
/// reported in the conflicts. In the caller's transaction.
///
/// # Errors
/// [`EverNowError::Invalid`] for a push [`validate`] refuses; [`EverNowError::Upstream`] on storage
/// failure.
pub async fn replace(
    conn: &mut PgConnection,
    seller: &str,
    pushed: &[PushedWindow],
    source: &str,
    now: OffsetDateTime,
) -> Result<Vec<Conflict>> {
    let pushed = validate(pushed, now)?;
    let existing = windows(conn, seller, now, true, None).await?;
    let mut conflicts = Vec::new();
    let mut kept: Vec<Window> = Vec::new();
    for window in &existing {
        let committed = window.booked + window.held;
        if committed == 0 {
            // Nothing in it: it goes, and comes back below only if this push names it.
            sqlx::query("DELETE FROM p_auction.operator_slot WHERE seller = $1 AND start_at = $2")
                .bind(seller)
                .bind(window.start_at)
                .execute(&mut *conn)
                .await
                .map_err(upstream)?;
            continue;
        }
        // Something is committed here: the window stays, at least as large as what it holds, and
        // remembers what was pushed so it settles back toward it as units return (`settle`).
        let replacement = pushed.iter().find(|p| p.start_at == window.start_at);
        let (end_at, pushed_capacity) = match replacement {
            Some(p) => (p.end_at, p.capacity),
            None => (window.end_at, 0),
        };
        let capacity = core::cmp::max(pushed_capacity, committed);
        if pushed_capacity < committed {
            conflicts.push(Conflict {
                start_at: window.start_at,
                reason: if replacement.is_none() {
                    "removed from the push, but booked or held: kept at what it holds until \
                     those are settled"
                        .to_owned()
                } else {
                    "pushed below what it holds: kept at what it holds until those are settled"
                        .to_owned()
                },
                capacity,
                committed,
            });
        }
        sqlx::query(
            "UPDATE p_auction.operator_slot SET end_at = $3, capacity = $4, pushed_capacity = $5,
                    source = $6, updated_at = $7
              WHERE seller = $1 AND start_at = $2",
        )
        .bind(seller)
        .bind(window.start_at)
        .bind(end_at)
        .bind(capacity)
        .bind(pushed_capacity)
        .bind(source)
        .bind(now)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
        kept.push(Window {
            end_at,
            capacity,
            ..*window
        });
    }
    insert_pushed(conn, seller, &pushed, &kept, source, now, &mut conflicts).await?;
    conflicts.sort_by_key(|conflict| conflict.start_at);
    Ok(conflicts)
}

/// Writes the pushed windows that no committed window already stands at, reporting the ones a
/// kept window blocks.
async fn insert_pushed(
    conn: &mut PgConnection,
    seller: &str,
    pushed: &[PushedWindow],
    kept: &[Window],
    source: &str,
    now: OffsetDateTime,
    conflicts: &mut Vec<Conflict>,
) -> Result<()> {
    for p in pushed {
        if kept.iter().any(|k| k.start_at == p.start_at) {
            continue;
        }
        // A pushed window that would overlap a kept, committed one cannot be added beside it.
        if let Some(blocking) = kept
            .iter()
            .find(|k| p.start_at < k.end_at && k.start_at < p.end_at)
        {
            conflicts.push(Conflict {
                start_at: p.start_at,
                reason: format!(
                    "overlaps the booked window at {}, which is kept",
                    blocking.start_at
                ),
                capacity: 0,
                committed: 0,
            });
            continue;
        }
        // `GREATEST` covers a past window under the same key that still carries commitments: it
        // keeps them rather than tripping the capacity CHECK.
        sqlx::query(
            "INSERT INTO p_auction.operator_slot
                 (seller, start_at, end_at, capacity, pushed_capacity, booked, held, source,
                  updated_at)
             VALUES ($1, $2, $3, $4, $4, 0, 0, $5, $6)
             ON CONFLICT (seller, start_at) DO UPDATE SET
                 end_at = EXCLUDED.end_at,
                 capacity = GREATEST(EXCLUDED.capacity,
                                     p_auction.operator_slot.booked + p_auction.operator_slot.held),
                 pushed_capacity = EXCLUDED.pushed_capacity,
                 source = EXCLUDED.source, updated_at = EXCLUDED.updated_at",
        )
        .bind(seller)
        .bind(p.start_at)
        .bind(p.end_at)
        .bind(p.capacity)
        .bind(source)
        .bind(now)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Window, first_start};
    use proptest::prelude::*;
    use time::{Duration, OffsetDateTime};

    fn at(minutes: i64) -> OffsetDateTime {
        OffsetDateTime::UNIX_EPOCH + Duration::minutes(minutes)
    }

    fn window(start: i64, end: i64, capacity: i32, booked: i32) -> Window {
        Window {
            start_at: at(start),
            end_at: at(end),
            capacity,
            booked,
            held: 0,
        }
    }

    #[test]
    fn the_first_free_window_after_the_earliest_instant_wins() {
        let windows = [window(60, 120, 1, 1), window(180, 240, 2, 0)];
        // The first window is full; the second is free and starts later than `earliest`.
        assert_eq!(first_start(&windows, at(30)), Some((at(180), at(180))));
        // Inside a free window, the start is the earliest instant itself.
        assert_eq!(first_start(&windows, at(200)), Some((at(180), at(200))));
        // The window's end is exclusive.
        assert_eq!(first_start(&windows, at(240)), None);
    }

    #[test]
    fn a_hold_counts_against_capacity() {
        let mut held = window(0, 60, 1, 0);
        held.held = 1;
        assert_eq!(first_start(&[held], at(0)), None);
        held.held = 0;
        assert_eq!(first_start(&[held], at(0)), Some((at(0), at(0))));
    }

    proptest! {
        /// Whatever the windows, a start is inside a free window, never before `earliest`, and no
        /// earlier qualifying instant exists in any window.
        #[test]
        fn a_start_is_the_earliest_free_instant(
            spans in proptest::collection::vec((0i64..2_000, 15i64..600, 1i32..4, 0i32..4), 0..12),
            earliest in 0i64..2_500,
        ) {
            // One window per start, as the table's primary key `(seller, start_at)` guarantees.
            let mut seen = std::collections::HashSet::new();
            let windows: Vec<Window> = spans
                .iter()
                .filter(|(start, ..)| seen.insert(*start))
                .map(|(start, length, capacity, booked)| {
                    window(*start, start + length, *capacity, (*booked).min(*capacity))
                })
                .collect();
            let found = first_start(&windows, at(earliest));
            let candidates: Vec<OffsetDateTime> = windows
                .iter()
                .filter(|w| w.free() > 0)
                .filter_map(|w| {
                    let start = core::cmp::max(at(earliest), w.start_at);
                    (start < w.end_at).then_some(start)
                })
                .collect();
            match found {
                None => prop_assert!(candidates.is_empty()),
                Some((key, start)) => {
                    prop_assert!(start >= at(earliest));
                    let owner = windows.iter().find(|w| w.start_at == key && w.free() > 0);
                    prop_assert!(owner.is_some_and(|w| w.start_at <= start && start < w.end_at));
                    prop_assert_eq!(Some(start), candidates.iter().min().copied());
                }
            }
        }
    }
}

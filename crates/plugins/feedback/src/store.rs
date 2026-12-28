// SPDX-License-Identifier: Apache-2.0
//! Persistence for the feedback pair, inside the caller's transaction.
//!
//! # Every statement that could return review content is in this file, and every one of them
//! carries the reveal predicate
//!
//! The blind is not a rule applied after reading. `p_feedback.is_revealed` is called inside the
//! `WHERE` clause of the only query that can reach the counterpart's row, so an unrevealed review
//! is **never fetched from Postgres**. There is nothing downstream to forget: no mapping layer
//! holds a hidden rating that a later `serde` derive, a debug log or a new field could expose.
//!
//! [`counterpart_review`] takes the **author's** role and flips it internally, so no caller can
//! ask for "the other one" without going through the gate. Reading a row by an arbitrary role is
//! not offered at all — [`own_review`] exists for the author's own row, which they may always see.

use ever_now_core::{EverNowError, Result};
use sqlx::{PgConnection, Row};
use time::OffsetDateTime;

use crate::{Party, ReviewRow};

fn upstream(error: impl core::fmt::Display) -> EverNowError {
    EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}

/// One block as the domain reads it: the stored facts, plus how many reviews stand against it.
///
/// `submitted` travels with the row rather than being counted separately because every decision
/// this plugin makes — is the pair revealed, is this submission the one that completes it — reads
/// both together, and two round trips could see two different states.
#[derive(Debug, Clone)]
pub struct BlockRow {
    /// The sold slot's id.
    pub block_id: String,
    /// The seller, exactly as `p_auction.slot` holds them.
    pub seller: String,
    /// The buyer, exactly as `p_auction.slot` holds them.
    pub buyer: String,
    /// The slot's tag (D5). Empty until a sale carries one.
    pub tag: String,
    /// The slot's end: the window opens here.
    pub opens_at: OffsetDateTime,
    /// Auto-reveal, and the end of submission.
    pub closes_at: OffsetDateTime,
    /// Whether this pair carries review weight (D5/D57).
    pub counts: bool,
    /// Why it does not, when it does not (D57.2).
    pub no_weight_reason: Option<String>,
    /// When the reveal was announced. Bookkeeping; never a visibility input.
    pub announced_at: Option<OffsetDateTime>,
    /// How many of the two reviews exist.
    pub submitted: i64,
}

impl BlockRow {
    /// Which side of this block `party` is on, or `None` for anybody else.
    ///
    /// Judged against the STORED row, which is the point: the first submission fixes the parties,
    /// and a later call presenting different facts for the same block is measured against what was
    /// stored rather than against what it claims.
    #[must_use]
    pub fn role_of(&self, party: &str) -> Option<Party> {
        if party == self.seller {
            Some(Party::Seller)
        } else if party == self.buyer {
            Some(Party::Buyer)
        } else {
            None
        }
    }

    /// Who the given side is reviewing.
    #[must_use]
    pub fn subject_of(&self, role: Party) -> &str {
        match role {
            Party::Seller => &self.buyer,
            Party::Buyer => &self.seller,
        }
    }

    /// Whether the pair is revealed at `now` — the same rule as `p_feedback.is_revealed`, in Rust.
    ///
    /// **Deliberately duplicated, and deliberately tested against the SQL.** The database is the
    /// enforcement point; this is what the domain uses to decide whether a submission is still
    /// open and whether an announcement is owed, on a row it already holds. A test evaluates both
    /// on the same inputs so the pair cannot drift, which is the only thing that makes a second
    /// copy safe.
    #[must_use]
    pub fn revealed_at(&self, now: OffsetDateTime) -> bool {
        self.submitted >= 2 || now >= self.closes_at
    }
}

/// The database's own clock — `clock_timestamp()`, not the transaction's start — read by the
/// deadline job after its lock, because the queue handed the job out by this clock.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn db_clock(conn: &mut PgConnection) -> Result<OffsetDateTime> {
    sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&mut *conn)
        .await
        .map_err(upstream)
}

/// One block by id, with its review count — the locked and unlocked reads differ only in `$tail`.
///
/// A macro rather than a `const &str` interpolated at runtime, because `sqlx::query` in 0.9 takes
/// `&'static str` on purpose: a formatted query is a dynamic SQL string and the type system
/// refuses it. `concat!` does the joining at compile time, so the two readers still share one
/// definition of what a block is and neither can drift from the other.
macro_rules! block_by_id {
    ($tail:literal) => {
        concat!(
            "SELECT b.block_id, b.seller, b.buyer, b.tag, b.opens_at, b.closes_at,
                    b.counts, b.no_weight_reason, b.announced_at,
                    (SELECT COUNT(*) FROM p_feedback.review r WHERE r.block_id = b.block_id)::bigint
                        AS submitted
             FROM p_feedback.block b
             WHERE b.block_id = $1 ",
            $tail
        )
    };
}

/// THE REVEAL GATE as it appears in a `WHERE` clause, against the block aliased `b`.
///
/// One definition, three call sites — the counterpart read, the public list and the totals. `$at`
/// is the bind position of the instant being asked about, which differs per query and is the only
/// thing that does. Written as a macro for the same compile-time reason as [`block_by_id`], and
/// kept as one for a better one: three hand-copied predicates would be three chances for a later
/// edit to loosen exactly one of them, and the one it loosened would be the one nobody tested.
macro_rules! revealed_gate {
    ($at:literal) => {
        concat!(
            "p_feedback.is_revealed(
                 (SELECT COUNT(*) FROM p_feedback.review x WHERE x.block_id = b.block_id),
                 b.closes_at,
                 ",
            $at,
            ")"
        )
    };
}

/// The review columns every reader selects, so a row means the same thing wherever it came from.
macro_rules! review_columns {
    () => {
        "r.author, r.subject, r.rating, r.comment, r.submitted_at, b.tag"
    };
}

fn block_from(row: &sqlx::postgres::PgRow) -> Result<BlockRow> {
    Ok(BlockRow {
        block_id: row.try_get("block_id").map_err(upstream)?,
        seller: row.try_get("seller").map_err(upstream)?,
        buyer: row.try_get("buyer").map_err(upstream)?,
        tag: row.try_get("tag").map_err(upstream)?,
        opens_at: row.try_get("opens_at").map_err(upstream)?,
        closes_at: row.try_get("closes_at").map_err(upstream)?,
        counts: row.try_get("counts").map_err(upstream)?,
        no_weight_reason: row.try_get("no_weight_reason").map_err(upstream)?,
        announced_at: row.try_get("announced_at").map_err(upstream)?,
        submitted: row.try_get("submitted").map_err(upstream)?,
    })
}

/// Creates the block if it does not exist yet. Returns whether this call created it.
///
/// `ON CONFLICT DO NOTHING` rather than an upsert: **the first submission fixes the parties, the
/// window and the weight verdict, and nothing may rewrite them.** An upsert here would let a
/// second caller supplying different facts for the same slot move the block's parties out from
/// under a review that has already been written against them.
///
/// Postgres waits on a conflicting transaction rather than failing, so by the time this returns
/// `false` the other creator has COMMITTED and the [`lock_block`] that follows sees its row. That
/// rests on `READ COMMITTED` — Postgres's default, which nothing in `crates/db` or `crates/api`
/// changes. Under `REPEATABLE READ` the follow-up read reuses the snapshot that could not see the
/// row, and this pair of statements is what would have to change with it.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure, including the `CHECK`s the table states.
pub async fn insert_block(
    conn: &mut PgConnection,
    facts: &crate::BlockFacts,
    closes_at: OffsetDateTime,
) -> Result<bool> {
    let created = sqlx::query(
        "INSERT INTO p_feedback.block
             (block_id, seller, buyer, tag, opens_at, closes_at, counts, no_weight_reason)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         ON CONFLICT (block_id) DO NOTHING
         RETURNING block_id",
    )
    .bind(&facts.block_id)
    .bind(&facts.seller)
    .bind(&facts.buyer)
    .bind(&facts.tag)
    .bind(facts.ended_at)
    .bind(closes_at)
    .bind(facts.counts)
    .bind(facts.no_weight_reason.as_deref())
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(created.is_some())
}

/// Locks a block for the rest of the transaction and reads it with its review count.
///
/// **This is the concurrency story.** Both parties submitting at the same instant meet here: the
/// row lock serialises them, so the second one to arrive counts the first one's review and knows
/// it is the submission that completes the pair. Without it both would count zero, both would
/// think the pair still open, and the reveal announcement would be published twice or not at all.
///
/// `FOR UPDATE OF b` names the block: the correlated subquery counts `p_feedback.review`, and an
/// unqualified `FOR UPDATE` would try to lock those rows too.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn lock_block(conn: &mut PgConnection, block_id: &str) -> Result<Option<BlockRow>> {
    let row = sqlx::query(block_by_id!("FOR UPDATE OF b"))
        .bind(block_id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(upstream)?;
    row.as_ref().map(block_from).transpose()
}

/// Reads a block without locking it — the read surfaces' path.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn read_block(conn: &mut PgConnection, block_id: &str) -> Result<Option<BlockRow>> {
    let row = sqlx::query(block_by_id!(""))
        .bind(block_id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(upstream)?;
    row.as_ref().map(block_from).transpose()
}

/// Writes one review. Returns `false` when this side had already reviewed.
///
/// The conflict target is named rather than left bare: a violation of any OTHER constraint on this
/// table — a rating outside the scale, a role that is not one of the two — must still be an error
/// and not be swallowed as "somebody already reviewed".
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn insert_review(conn: &mut PgConnection, review: &NewReview<'_>) -> Result<bool> {
    let written = sqlx::query(
        "INSERT INTO p_feedback.review
             (block_id, role, author, subject, rating, comment, request_fingerprint, submitted_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         ON CONFLICT (block_id, role) DO NOTHING
         RETURNING role",
    )
    .bind(review.block_id)
    .bind(review.role.as_str())
    .bind(review.author)
    .bind(review.subject)
    .bind(review.rating)
    .bind(review.comment)
    .bind(review.fingerprint)
    .bind(review.at)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(written.is_some())
}

/// One review, as it is written.
#[derive(Debug, Clone, Copy)]
pub struct NewReview<'a> {
    /// The block being reviewed.
    pub block_id: &'a str,
    /// Which side wrote it.
    pub role: Party,
    /// The author, as the block stores that party.
    pub author: &'a str,
    /// The other party — derived from the stored block, never from the request.
    pub subject: &'a str,
    /// The score, already checked against the policy's scale.
    pub rating: i16,
    /// The free text, already length-checked.
    pub comment: &'a str,
    /// The canonical fingerprint of the submission that wrote this row.
    pub fingerprint: &'a str,
    /// When it was submitted, from the injected clock.
    pub at: OffsetDateTime,
}

fn review_from(row: &sqlx::postgres::PgRow) -> Result<ReviewRow> {
    Ok(ReviewRow {
        author: row.try_get("author").map_err(upstream)?,
        subject: row.try_get("subject").map_err(upstream)?,
        rating: row.try_get("rating").map_err(upstream)?,
        comment: row.try_get("comment").map_err(upstream)?,
        submitted_at: row.try_get("submitted_at").map_err(upstream)?,
        tag: row.try_get("tag").map_err(upstream)?,
    })
}

/// The author's OWN review, whatever the reveal state.
///
/// Never gated, and it does not need to be: a party may always see what they wrote. It takes the
/// author's own role and returns that row only, so it cannot be turned into a reader of the other
/// side's by passing a different argument.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn own_review(
    conn: &mut PgConnection,
    block_id: &str,
    author_role: Party,
) -> Result<Option<ReviewRow>> {
    let row = sqlx::query(concat!(
        "SELECT ",
        review_columns!(),
        " FROM p_feedback.review r
          JOIN p_feedback.block b ON b.block_id = r.block_id
          WHERE r.block_id = $1 AND r.role = $2"
    ))
    .bind(block_id)
    .bind(author_role.as_str())
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.as_ref().map(review_from).transpose()
}

/// The review written by the OTHER party — **only if the pair is revealed at `now`**.
///
/// The gate is `p_feedback.is_revealed` inside the `WHERE`, so an unrevealed row is not read. The
/// argument is the *author's* role and the flip happens in SQL, so there is no way to spell "give
/// me the other one" that skips the predicate.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn counterpart_review(
    conn: &mut PgConnection,
    block_id: &str,
    author_role: Party,
    now: OffsetDateTime,
) -> Result<Option<ReviewRow>> {
    let row = sqlx::query(concat!(
        "SELECT ",
        review_columns!(),
        " FROM p_feedback.review r
          JOIN p_feedback.block b ON b.block_id = r.block_id
          WHERE r.block_id = $1
            AND r.role <> $2
            AND ",
        revealed_gate!("$3")
    ))
    .bind(block_id)
    .bind(author_role.as_str())
    .bind(now)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.as_ref().map(review_from).transpose()
}

/// The stored fingerprint for one side's review, for the replay comparison.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn review_fingerprint(
    conn: &mut PgConnection,
    block_id: &str,
    role: Party,
) -> Result<Option<String>> {
    let row = sqlx::query(
        "SELECT request_fingerprint FROM p_feedback.review WHERE block_id = $1 AND role = $2",
    )
    .bind(block_id)
    .bind(role.as_str())
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.map(|row| row.try_get("request_fingerprint").map_err(upstream))
        .transpose()
}

/// Revealed reviews about one subject, newest first — the public list.
///
/// Two filters, both load-bearing: `is_revealed` keeps the blind, and `b.counts` keeps D5's "a
/// linked-account sale earns no review weight". A non-counting pair is absent here entirely, which
/// is the same treatment D57 gives the board columns.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn revealed_about(
    conn: &mut PgConnection,
    subject: &str,
    now: OffsetDateTime,
    limit: i64,
) -> Result<Vec<ReviewRow>> {
    let rows = sqlx::query(concat!(
        "SELECT ",
        review_columns!(),
        " FROM p_feedback.review r
          JOIN p_feedback.block b ON b.block_id = r.block_id
          WHERE r.subject = $1
            AND b.counts
            AND ",
        revealed_gate!("$2"),
        " ORDER BY r.submitted_at DESC, r.block_id DESC
          LIMIT $3"
    ))
    .bind(subject)
    .bind(now)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter().map(review_from).collect()
}

/// The counted total about one subject: how many revealed reviews, and their rating sum.
///
/// Sum and count rather than an average, because the average is arithmetic and arithmetic on a
/// displayed number belongs in one place with a test on it ([`crate::Summary::average_centi`]).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn totals_about(
    conn: &mut PgConnection,
    subject: &str,
    now: OffsetDateTime,
) -> Result<(i64, i64)> {
    let row = sqlx::query(concat!(
        "SELECT COUNT(*)::bigint AS n, COALESCE(SUM(r.rating), 0)::bigint AS total
         FROM p_feedback.review r
         JOIN p_feedback.block b ON b.block_id = r.block_id
         WHERE r.subject = $1
           AND b.counts
           AND ",
        revealed_gate!("$2")
    ))
    .bind(subject)
    .bind(now)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok((
        row.try_get("n").map_err(upstream)?,
        row.try_get("total").map_err(upstream)?,
    ))
}

/// Claims the right to announce this block's reveal. `true` for the one caller that wins.
///
/// The `WHERE announced_at IS NULL` is the whole mechanism: the announcement is at-most-once
/// because the UPDATE either matches a row or does not, and the block is already locked by the
/// caller. It says nothing about visibility — a block whose announcement never happened is still
/// revealed to every reader the moment its rule says so.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn claim_announcement(
    conn: &mut PgConnection,
    block_id: &str,
    now: OffsetDateTime,
) -> Result<bool> {
    let claimed = sqlx::query(
        "UPDATE p_feedback.block SET announced_at = $2
         WHERE block_id = $1 AND announced_at IS NULL
         RETURNING block_id",
    )
    .bind(block_id)
    .bind(now)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(claimed.is_some())
}

/// Evaluates the database's own reveal rule directly, for the test that pins it against
/// [`BlockRow::revealed_at`].
///
/// Exported because the two copies of that rule are only safe while something proves they agree,
/// and the proof has to reach the SQL definition rather than a Rust re-statement of it.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn is_revealed_in_sql(
    conn: &mut PgConnection,
    submitted: i64,
    closes_at: OffsetDateTime,
    at: OffsetDateTime,
) -> Result<bool> {
    sqlx::query("SELECT p_feedback.is_revealed($1, $2, $3) AS revealed")
        .bind(submitted)
        .bind(closes_at)
        .bind(at)
        .fetch_one(&mut *conn)
        .await
        .map_err(upstream)?
        .try_get("revealed")
        .map_err(upstream)
}

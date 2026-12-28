// SPDX-License-Identifier: Apache-2.0
//! Two-sided double-blind feedback (spec 008, ruling **D5** with its **D50** amendment).
//!
//! After a purchased block ends, both parties may review each other, and **neither sees the
//! other's review until both have submitted or the window closes**. The reveal rule is not a
//! feature of this plugin; it is the plugin. Feedback visible before both sides have committed is
//! not feedback — the first mover's review becomes a threat and the second's becomes a reply,
//! which is exactly what D5 chose the double-blind model to remove.
//!
//! # Where the blind is enforced
//!
//! In SQL, in `p_feedback.is_revealed`, inside the `WHERE` clause of the one query that can reach
//! the counterpart's row ([`store::counterpart_review`]). An unrevealed review is never fetched,
//! so there is no hidden value held in memory for a later `Serialize` derive, a debug log or a new
//! response field to leak. [`BlockRow::revealed_at`] restates the same rule in Rust for decisions
//! taken on a row already in hand, and a test evaluates both on the same inputs so the two copies
//! cannot drift.
//!
//! # This plugin moves no money, and the manifest is the proof
//!
//! [`MANIFEST`] does not declare [`Capability::MoneyPropose`]. A money effect from here would be
//! refused by the host before anything was applied (`Effects::check_permitted`), so "it moves no
//! money" is a property of the registration rather than a claim in a comment.
//!
//! # What it learns, and from whom
//!
//! Plugins never depend on each other, so this one cannot read `p_auction.slot`. The composition
//! root — the only tier that sees both — proves the caller is a party to a real, ended slot and
//! passes the block's facts down as [`BlockFacts`]. From there this plugin trusts nothing further:
//! the **stored** block decides who may review, because the first submission fixes the parties and
//! a later call presenting different facts for the same block is judged against what was stored.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

pub mod store;

use ever_now_core::{
    EverNowError, JobSpec, PendingEvent, ReplayConflict, RequestFingerprint, Result, check_replay,
};
use ever_now_plugin_api::{
    Capability, Effects, Migration, MigrationSet, Plugin, PluginContext, PluginManifest,
    PluginResult, Registrar, Registration,
};
use serde_json::json;
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};

pub use store::BlockRow;

/// This plugin's compile-time identity.
///
/// **Notice what is absent.** No [`Capability::MoneyPropose`]: feedback is the one trust surface
/// that must never be able to move a cent, and the host enforces that rather than this file
/// promising it. No [`Capability::PublicPage`] either — the profile page that will render reviews
/// does not exist yet, and a capability declared before its use is a permission nobody is
/// checking.
pub static MANIFEST: PluginManifest = PluginManifest {
    id: ever_now_plugin_api::PluginId::new("feedback"),
    name: "Feedback",
    version: "0.1.0",
    description: "Two-sided double-blind post-block feedback (spec 008, ruling D5).",
    capabilities: &[Capability::DbOwnSchema, Capability::JobsEnqueue],
};

/// The migration set this plugin owns (D70).
pub const MIGRATIONS: &[Migration] = &[Migration {
    version: 20_260_831_120_000,
    name: "feedback_schema",
    sql: include_str!("../migrations/20260831120000_feedback_schema.sql"),
}];

/// The event published when a pair reveals.
pub const FEEDBACK_REVEALED: &str = "feedback.revealed";
/// The `schema_version` [`FEEDBACK_REVEALED`] carries (spec 033 FR-002): version 2 adds `slot_id`
/// and keeps every earlier field with its meaning.
pub const REVEALED_SCHEMA_VERSION: u32 = 2;

/// The job kind that announces a reveal reached by deadline rather than by both parties.
pub const REVEAL_JOB: &str = "feedback.reveal";

/// The version of the field set a review's fingerprint covers.
///
/// Bump it ONLY together with a migration that decides what happens to reviews fingerprinted under
/// the old set — every one of them stops replaying the moment this number moves, and starts being
/// refused as an edit (`ever_now_core::idempotency`).
const REVIEW_FINGERPRINT_VERSION: u16 = 1;

/// The feedback lane's parameters. Configuration in shape, like every other policy here.
///
/// **Every number in this struct is an engineering default, not a ruling** (spec 008, *Open*). D5
/// names the double-blind model and says nothing about a window length, a rating scale or a text
/// limit. They live here rather than as literals so that whatever is decided is one value, in one
/// place, with the tests already written around it.
#[derive(Debug, Clone, Copy)]
pub struct FeedbackPolicy {
    /// How long after the block ends before the pair auto-reveals — **and** how long submission
    /// stays open. One value, because they are one rule.
    pub window: Duration,
    /// The top of the rating scale; the bottom is always 1.
    pub rating_max: i16,
    /// The largest review text accepted, in bytes.
    pub max_comment_bytes: usize,
}

impl FeedbackPolicy {
    /// Launch defaults: a 14-day window, a 1–5 scale, 2000 bytes of text.
    ///
    /// 14 days is a common window for two-sided marketplace reviews — a convention rather than a
    /// ruling, and flagged as such in the spec. The scale matches the `CHECK` in the
    /// migration; changing one without the other is a migration, and the two are named in each
    /// other's comments so it cannot be done by halves.
    #[must_use]
    pub const fn defaults() -> Self {
        Self {
            window: Duration::days(14),
            rating_max: 5,
            max_comment_bytes: 2_000,
        }
    }

    /// Whether a submission is well-formed — its **shape**, never its standing.
    ///
    /// Public because the HTTP layer needs the same answer to choose a status code: a rating
    /// outside the scale is a malformed request (`422`), while everything else [`submit`] can
    /// refuse — the window, the parties, a second differing review — is a conflict with the state
    /// of the world (`409`). Sharing the function rather than the numbers is what stops the two
    /// layers disagreeing about what the scale is.
    ///
    /// [`submit`] calls it too. The duplication is deliberate: an HTTP pre-check is a convenience
    /// for the caller, and the plugin must not depend on a caller having performed it.
    ///
    /// # Errors
    /// [`EverNowError::Invalid`] naming the bound that was broken.
    pub fn check_submission(&self, submission: &Submission) -> Result<()> {
        if submission.rating < 1 || submission.rating > self.rating_max {
            return Err(EverNowError::invalid(format!(
                "a rating runs from 1 to {}",
                self.rating_max
            )));
        }
        if submission.comment.len() > self.max_comment_bytes {
            return Err(EverNowError::invalid(format!(
                "a review's text is at most {} bytes",
                self.max_comment_bytes
            )));
        }
        Ok(())
    }
}

/// Which side of a block a party is on.
///
/// The variant names who WROTE a review, never who it is about: `Seller` is the seller reviewing
/// their buyer. Reading it the other way round silently swaps every subject in the system, so the
/// two accessors below are the only supported way to get from one to the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Party {
    /// The seller, reviewing their buyer.
    Seller,
    /// The buyer, reviewing their seller.
    Buyer,
}

impl Party {
    /// The stored value — matches the `CHECK` on `p_feedback.review.role`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Seller => "seller",
            Self::Buyer => "buyer",
        }
    }
}

/// What the composition root proved about the block before calling in.
///
/// **This is the trust seam, and it is deliberately narrow.** Only `crates/api` can see both
/// `p_auction.slot` and this plugin, so only it can establish that these two parties really did
/// trade this block and that it really has ended. Everything downstream of that proof — who may
/// review, when, how often, and who may read the result — is enforced here against the STORED
/// block, so a second caller with a different story cannot rewrite an existing pair.
#[derive(Debug, Clone)]
pub struct BlockFacts {
    /// The sold slot's id: the billing block's identity (D50).
    pub block_id: String,
    /// The seller, exactly as the slot record holds them.
    pub seller: String,
    /// The buyer, exactly as the slot record holds them.
    pub buyer: String,
    /// The slot's tag, displayed beside the review (D5). Empty until a sale carries one.
    pub tag: String,
    /// When the block ended. The window opens here.
    pub ended_at: OffsetDateTime,
    /// Whether this pair carries review weight (D5/D57). `false` is a linked-account sale.
    pub counts: bool,
    /// Why it carries none. Required when `counts` is false — D57.2: the seller is told, at the
    /// time, why. A silent exclusion looks like a bug; a stated one is a rule.
    pub no_weight_reason: Option<String>,
}

/// One party's review, as submitted.
#[derive(Debug, Clone)]
pub struct Submission {
    /// Who is reviewing. Must be one of the stored block's two parties.
    pub author: String,
    /// The score, 1..=[`FeedbackPolicy::rating_max`].
    pub rating: i16,
    /// Free text. May be empty; a rating with no words is still a review.
    pub comment: String,
}

/// One stored review, as a reader receives it.
///
/// It is only ever constructed by [`store`], and every statement there that can produce one about
/// the *other* party carries the reveal predicate. There is no path from a hidden row to this
/// type.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ReviewRow {
    /// The reviewer, displayed with the review (D5).
    pub author: String,
    /// Who the review is about.
    pub subject: String,
    /// The score.
    pub rating: i16,
    /// The words.
    pub comment: String,
    /// When it was written.
    #[serde(with = "time::serde::rfc3339")]
    pub submitted_at: OffsetDateTime,
    /// The block's tag, displayed with the review (D5). Empty until sales carry one.
    pub tag: String,
}

/// The pair as one of its two parties sees it.
///
/// # What this deliberately does and does not hide
///
/// `theirs` is `None` until the pair reveals — that is the guarantee, and it covers the rating and
/// the words. It does **not** claim to hide the bare fact that the counterpart has submitted: once
/// you have reviewed, `revealed` and your own row together imply whether they have.
///
/// The case that matters is the other one, and it holds exactly: **before you submit, this view is
/// identical whether or not they have.** `yours` is `None`, `theirs` is `None`, and `revealed` is
/// false while the window is open regardless of their side — so nothing you can read before
/// committing tells you what you are answering. A test pins that by comparing the two views.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct PairView {
    /// The block.
    pub block_id: String,
    /// The seller.
    pub seller: String,
    /// The buyer.
    pub buyer: String,
    /// The block's tag (D5).
    pub tag: String,
    /// When the window opened — the block's end.
    #[serde(with = "time::serde::rfc3339")]
    pub opens_at: OffsetDateTime,
    /// When it closes: auto-reveal, and the last instant a review may be written.
    #[serde(with = "time::serde::rfc3339")]
    pub closes_at: OffsetDateTime,
    /// Whether a review may still be submitted at the instant this was read.
    pub window_open: bool,
    /// Whether the pair has revealed.
    pub revealed: bool,
    /// Whether this pair carries review weight (D5/D57).
    pub counts: bool,
    /// Why it does not (D57.2). `None` whenever it does.
    pub no_weight_reason: Option<String>,
    /// The viewer's own review, always visible to them.
    pub yours: Option<ReviewRow>,
    /// The other party's — **only once the pair has revealed**.
    pub theirs: Option<ReviewRow>,
}

/// What a subject's public reviews add up to.
///
/// Sum and count, not an average: the average is arithmetic, and arithmetic on a number the
/// product displays belongs in one place with a test on it. It is also the shape the live event
/// carries, so the page patches integers rather than re-deriving a rounded value from a rounded
/// one.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Summary {
    /// Who the reviews are about.
    pub subject: String,
    /// How many revealed, counting reviews there are.
    pub count: i64,
    /// Their ratings, summed.
    pub rating_sum: i64,
}

impl Summary {
    /// The average rating in **hundredths**, or `None` when there are no reviews.
    ///
    /// Integer arithmetic, half-up, no float anywhere: a rating average is a displayed number, and
    /// this codebase's rule about floats is not really about money — it is about numbers people
    /// compare. Ratings are 1..=5 so both operands are non-negative and the rounding needs no sign
    /// handling; the intermediate is `i128` so the multiplication cannot overflow before it is
    /// divided back down.
    #[must_use]
    pub fn average_centi(&self) -> Option<i64> {
        if self.count <= 0 {
            return None;
        }
        let sum = i128::from(self.rating_sum);
        let count = i128::from(self.count);
        i64::try_from((sum * 100 + count / 2) / count).ok()
    }
}

/// What a submission produced.
#[derive(Debug, Clone)]
pub struct Submitted {
    /// Effects for the host to apply in the same transaction. Never money — see [`MANIFEST`].
    pub effects: Effects,
    /// The pair as the submitting party now sees it.
    pub view: PairView,
}

/// What an announcement pass produced.
#[derive(Debug, Clone)]
pub struct Announced {
    /// Effects for the host to apply in the same transaction.
    pub effects: Effects,
    /// The block announced.
    pub block_id: String,
}

fn internal_missing_block() -> EverNowError {
    EverNowError::internal(
        "the feedback block was created or found in this transaction and then vanished — nothing \
         deletes from p_feedback.block, so this means the table's contract has changed",
    )
}

/// The canonical fingerprint of a review: the row it claims, and everything it would write there.
///
/// The natural key `(block_id, role)` is covered even though it is also the primary key. It costs
/// nothing and it means the comparison can never be reached with a fingerprint that belonged to a
/// different row — the failure mode a fingerprint exists to make impossible.
fn review_fingerprint(block_id: &str, role: Party, submission: &Submission) -> String {
    RequestFingerprint::new("feedback.review", REVIEW_FINGERPRINT_VERSION)
        .field(block_id)
        .field(role.as_str())
        .field(&submission.author)
        .field(&submission.rating.to_string())
        .field(&submission.comment)
        .finish()
}

/// The refusal for a party trying to change a review they already wrote.
///
/// **A review is not editable, and that is a property of the blind rather than a storage
/// convenience.** Once the pair reveals, an editable review could be rewritten in the light of the
/// other side's — the retaliation D5 removes, arriving through the back door. Before the reveal it
/// would be harmless, but a rule that holds only sometimes is a rule nobody can rely on.
///
/// Unlike the money plugins' equivalent, this names the block outright: the block id is the slot
/// id the caller just sent in the URL, not caller-chosen opaque data, so there is nothing here to
/// avoid reflecting.
fn conflicting_review(block_id: &str, conflict: &ReplayConflict) -> EverNowError {
    EverNowError::invalid(format!(
        "you have already reviewed block `{block_id}` and this submission differs from it: \
         {conflict}. A review cannot be edited: once the pair reveals, an editable review could \
         be rewritten in the light of the other side's, which is the retaliation the double-blind \
         exists to prevent. Nothing was changed."
    ))
}

/// Validates what the caller supplied, before anything is written.
///
/// The block facts are checked as well as the submission: `counts = false` without a reason is
/// refused here rather than left to the `CHECK`, so the caller is answered by the domain in words
/// they can act on instead of by Postgres naming a constraint.
fn check_request(
    facts: &BlockFacts,
    submission: &Submission,
    policy: &FeedbackPolicy,
) -> Result<()> {
    if facts.block_id.is_empty() {
        return Err(EverNowError::invalid("a review must name its block"));
    }
    if facts.seller.is_empty() || facts.buyer.is_empty() {
        return Err(EverNowError::invalid("a block must name both parties"));
    }
    if facts.seller == facts.buyer {
        return Err(EverNowError::invalid(
            "a block's two parties are the same account, and \"both parties review each other\" has \
             no meaning with one person",
        ));
    }
    if !facts.counts && facts.no_weight_reason.as_ref().is_none_or(String::is_empty) {
        // D57.2. A silent exclusion looks like a bug and generates a support ticket; a stated one
        // is a rule. The database says the same thing behind this, and should never be reached.
        return Err(EverNowError::invalid(
            "a block that earns no review weight must carry the reason why (D57.2)",
        ));
    }
    policy.check_submission(submission)
}

/// Submits one party's review of the other.
///
/// Creates the block on first use, refuses everything the stored block forbids, writes exactly one
/// review per side, and — when this submission completes the pair — claims the announcement and
/// publishes it. Returns the pair as the submitting party now sees it, which after a completing
/// submission includes the counterpart's review, because the pair is revealed in that instant.
///
/// # Errors
/// [`EverNowError::Invalid`] for a malformed submission, a caller who is not a party, a window that
/// has not opened or has closed, or a second differing review from the same side;
/// [`EverNowError::Internal`] if the block vanished mid-transaction; [`EverNowError::Upstream`] on
/// storage failure.
pub async fn submit(
    conn: &mut PgConnection,
    facts: &BlockFacts,
    submission: &Submission,
    now: OffsetDateTime,
    policy: &FeedbackPolicy,
) -> Result<Submitted> {
    check_request(facts, submission, policy)?;
    let closes_at = facts.ended_at.checked_add(policy.window).ok_or_else(|| {
        EverNowError::invalid("the feedback window overflows the representable range")
    })?;

    // Create-if-absent, then LOCK. The insert cannot be an upsert: the first submission fixes the
    // parties, the window and the weight verdict, and a second caller with a different story must
    // not be able to move them under a review already written against them.
    store::insert_block(conn, facts, closes_at).await?;
    let Some(block) = store::lock_block(conn, &facts.block_id).await? else {
        return Err(internal_missing_block());
    };

    // Judged against the STORED block, not against `facts` — that is what makes the paragraph
    // above worth anything.
    let Some(role) = block.role_of(&submission.author) else {
        return Err(EverNowError::invalid(
            "only the two parties to the block may review it",
        ));
    };
    let fingerprint = review_fingerprint(&block.block_id, role, submission);

    // The replay check runs BEFORE the window checks, deliberately. A retry of a submission that
    // already succeeded is entitled to its answer however long the network took and whatever the
    // clock has since done; refusing it as "the window closed" would turn a delivered review into
    // an error the caller cannot distinguish from a lost one.
    if let Some(stored) = store::review_fingerprint(conn, &block.block_id, role).await? {
        check_replay(&stored, &fingerprint)
            .map_err(|conflict| conflicting_review(&block.block_id, &conflict))?;
        let view = view_for(conn, &block, role, now).await?;
        return Ok(Submitted {
            effects: Effects::none(),
            view,
        });
    }

    if now < block.opens_at {
        return Err(EverNowError::invalid(
            "the block has not ended yet, so there is nothing to review until it has",
        ));
    }
    // THE WINDOW BOUNDARY, and it closes submission as well as opening the reveal. Past this
    // instant the other party's review is readable, so a review accepted now would be written by
    // someone who has already read what they are answering.
    if now >= block.closes_at {
        return Err(EverNowError::invalid(
            "the feedback window has closed. The other party's review is already readable, and a \
             review written after reading theirs is the retaliation the double-blind prevents",
        ));
    }

    let subject = block.subject_of(role).to_owned();
    let written = store::insert_review(
        conn,
        &store::NewReview {
            block_id: &block.block_id,
            role,
            author: &submission.author,
            subject: &subject,
            rating: submission.rating,
            comment: &submission.comment,
            fingerprint: &fingerprint,
            at: now,
        },
    )
    .await?;

    if !written {
        // The write-path half of the replay guard. The block row lock above serialises every
        // submission on one block, so reaching here means this side's review was committed by a
        // transaction that finished before ours took the lock — the read above simply ran on an
        // older snapshot. Resolved the same way, so a caller cannot tell which half caught them.
        let Some(stored) = store::review_fingerprint(conn, &block.block_id, role).await? else {
            return Err(EverNowError::internal(
                "this side's review was rejected as already present and is already gone — nothing \
                 deletes from p_feedback.review, so this means the table's contract has changed",
            ));
        };
        check_replay(&stored, &fingerprint)
            .map_err(|conflict| conflicting_review(&block.block_id, &conflict))?;
        let view = view_for(conn, &block, role, now).await?;
        return Ok(Submitted {
            effects: Effects::none(),
            view,
        });
    }

    let mut effects = Effects::none();
    if block.submitted == 0 {
        // The first review on this block schedules the deadline announcement. It is announcement
        // only: the pair reveals at `closes_at` whether or not a worker ever runs this.
        effects = effects.job(JobSpec::at(
            REVEAL_JOB,
            json!({ "block": block.block_id }),
            block.closes_at,
        ));
    }
    if block.submitted + 1 >= 2 {
        // This submission completed the pair, so the reveal is now. The claim is what makes the
        // announcement at-most-once; the deadline job will find it taken and do nothing.
        effects = effects.with_announcement(announce(conn, &block, now).await?);
    }

    // Read back through the same view every other surface uses, so a completing submission's
    // response cannot be assembled from values this function happens to be holding.
    let view = view_for(conn, &block, role, now).await?;
    Ok(Submitted { effects, view })
}

/// A private extension so [`submit`] can fold an optional announcement in without an `if let`
/// dance that would make the money-free path harder to read than it deserves.
trait WithAnnouncement {
    fn with_announcement(self, announcement: Option<PendingEvent>) -> Self;
}

impl WithAnnouncement for Effects {
    fn with_announcement(self, announcement: Option<PendingEvent>) -> Self {
        match announcement {
            Some(event) => self.event(event),
            None => self,
        }
    }
}

/// Claims the right to announce this block's reveal and builds the event, if one is owed.
///
/// `None` means nothing is published, for one of two reasons that are both correct:
///
/// - another caller already claimed the announcement, or
/// - **the pair carries no review weight** (D5/D57). No public number moved, so there is nothing
///   for a page to patch — and an event on the seller's topic saying "a review landed" while the
///   counters stand still would tell that seller's watchers a sale of theirs had been excluded.
///   The claim is still taken, so the deadline job does not retry it for ever.
async fn announce(
    conn: &mut PgConnection,
    block: &BlockRow,
    now: OffsetDateTime,
) -> Result<Option<PendingEvent>> {
    if !store::claim_announcement(conn, &block.block_id, now).await? {
        return Ok(None);
    }
    if !block.counts {
        return Ok(None);
    }
    let (count, sum) = store::totals_about(conn, &block.seller, now).await?;
    Ok(Some(PendingEvent::new(
        format!("seller/{}", block.seller),
        FEEDBACK_REVEALED,
        // The committed row carries the whole fact, because the outbox is what a notification
        // plugin and any future webhook read. What reaches the PUBLIC hub is the
        // `PublicProjection` allowlist — `seller` and the two counters, never `block` or `buyer`.
        // The block id IS a slot id and `GET /v1/slots/{id}` is unauthenticated and names the
        // buyer, so a public block id is a join key to an account (D74 §2.14); it is the same
        // reason the escrow events publish nothing at all.
        json!({
            "schema_version": REVEALED_SCHEMA_VERSION,
            "block": block.block_id,
            // The block IS the sold slot, under the name every version 2 sale event uses (spec 033
            // FR-011). Private for the same reason `block` is.
            "slot_id": block.block_id,
            "seller": block.seller,
            "buyer": block.buyer,
            "tag": block.tag,
            "seller_rating_count": count,
            "seller_rating_sum": sum,
        }),
    )))
}

/// Announces a reveal that arrived by deadline rather than by both parties — the `feedback.reveal`
/// job. Safe to call at any time: already-announced is [`Reveal::Never`], and not-yet-revealed is
/// [`Reveal::Later`] at the deadline, so the job is put back rather than completed unannounced.
///
/// **It changes nothing a reader can see.** By the time this runs the pair is already revealed to
/// every surface, because visibility is derived. A worker that never runs costs a live patch, not
/// a hidden review — which is the whole reason `announced_at` is bookkeeping rather than a flag.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn announce_due(conn: &mut PgConnection, block_id: &str) -> Result<Reveal> {
    let Some(block) = store::lock_block(conn, block_id).await? else {
        return Ok(Reveal::Never);
    };
    if block.announced_at.is_some() {
        return Ok(Reveal::Never);
    }
    // The database's clock alone, read after the lock — the clock the queue claimed this job by
    // (spec 033). A worker whose clock ran behind it read "not revealed
    // yet", completed the job and never announced the pair; one whose clock ran ahead would
    // announce a pair before its deadline had passed.
    let now = store::db_clock(conn).await?;
    if !block.revealed_at(now) {
        return Ok(Reveal::Later(block.closes_at));
    }
    if block.submitted == 0 {
        // Unreachable today — a block is created by a submission, so it always holds at least one.
        // Kept because "reveal" with nothing to reveal must be a no-op rather than an event, and a
        // future creator of blocks would otherwise turn every un-reviewed sale into one.
        return Ok(Reveal::Never);
    }
    let event = announce(conn, &block, now).await?;
    Ok(Reveal::Due(Announced {
        effects: Effects::none().with_announcement(event),
        block_id: block.block_id,
    }))
}

/// What the deadline job decided about one block.
#[derive(Debug, Clone)]
pub enum Reveal {
    /// Announce now.
    Due(Announced),
    /// The deadline has not come by the database's clock: run the job again then, rather than
    /// completing it and losing the announcement.
    Later(OffsetDateTime),
    /// Already announced, or nothing to announce.
    Never,
}

impl Reveal {
    /// The announcement, when due.
    #[must_use]
    pub fn into_announced(self) -> Option<Announced> {
        match self {
            Self::Due(announced) => Some(announced),
            Self::Later(_) | Self::Never => None,
        }
    }
}

/// Builds the view for one party of a block already in hand.
async fn view_for(
    conn: &mut PgConnection,
    block: &BlockRow,
    role: Party,
    now: OffsetDateTime,
) -> Result<PairView> {
    // Re-read rather than reuse `block.submitted`: this runs after a write in the same
    // transaction, and the count the lock returned is one statement out of date.
    let Some(fresh) = store::read_block(conn, &block.block_id).await? else {
        return Err(internal_missing_block());
    };
    let yours = store::own_review(conn, &fresh.block_id, role).await?;
    let theirs = store::counterpart_review(conn, &fresh.block_id, role, now).await?;
    Ok(PairView {
        window_open: now >= fresh.opens_at && now < fresh.closes_at,
        revealed: fresh.revealed_at(now),
        block_id: fresh.block_id,
        seller: fresh.seller,
        buyer: fresh.buyer,
        tag: fresh.tag,
        opens_at: fresh.opens_at,
        closes_at: fresh.closes_at,
        counts: fresh.counts,
        no_weight_reason: fresh.no_weight_reason,
        yours,
        theirs,
    })
}

/// The pair as `viewer` may see it, or `None` when there is no such block **or the viewer is not
/// one of its two parties**.
///
/// The two cases answer identically on purpose, and the API turns both into `404`. A distinct
/// "you are not a party to this" would confirm that a block exists — which is itself a fact about
/// who bought whose time, on an id a stranger can guess at no more than a slot id but can
/// certainly try.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn pair_view(
    conn: &mut PgConnection,
    block_id: &str,
    viewer: &str,
    now: OffsetDateTime,
) -> Result<Option<PairView>> {
    let Some(block) = store::read_block(conn, block_id).await? else {
        return Ok(None);
    };
    let Some(role) = block.role_of(viewer) else {
        return Ok(None);
    };
    view_for(conn, &block, role, now).await.map(Some)
}

/// Revealed, counting reviews **about** one party — the public list a profile renders.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn reviews_for(
    conn: &mut PgConnection,
    subject: &str,
    now: OffsetDateTime,
    limit: i64,
) -> Result<Vec<ReviewRow>> {
    store::revealed_about(conn, subject, now, limit).await
}

/// What those reviews add up to — the number beside the rate.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn summary_for(
    conn: &mut PgConnection,
    subject: &str,
    now: OffsetDateTime,
) -> Result<Summary> {
    let (count, rating_sum) = store::totals_about(conn, subject, now).await?;
    Ok(Summary {
        subject: subject.to_owned(),
        count,
        rating_sum,
    })
}

/// The feedback plugin.
#[derive(Debug, Default)]
pub struct FeedbackPlugin;

impl FeedbackPlugin {
    /// Builds the plugin.
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

#[async_trait::async_trait]
impl Plugin for FeedbackPlugin {
    fn manifest(&self) -> &'static PluginManifest {
        &MANIFEST
    }

    fn migrations(&self) -> Option<MigrationSet> {
        Some(MigrationSet {
            schema: "p_feedback",
            migrations: MIGRATIONS,
        })
    }

    async fn init(&self, _cx: &PluginContext) -> PluginResult<()> {
        Ok(())
    }

    fn register(&self, _registrar: &mut Registrar<'_>) -> PluginResult<Vec<Registration>> {
        // No page yet: `/{handle}` does not exist, so there is nowhere to render a review list.
        // The read API is shaped for it (`reviews_for` + `summary_for`).
        Ok(vec![])
    }
}

#[cfg(test)]
mod tests {
    use super::{Capability, FeedbackPolicy, MANIFEST, Party, Summary};

    /// The one capability check that matters here: this plugin cannot propose a money movement,
    /// and the host is what enforces it.
    #[test]
    fn feedback_cannot_move_money() {
        assert!(
            !MANIFEST.grants(Capability::MoneyPropose),
            "feedback must never be able to move money — D5 is a trust surface, not a money one"
        );
        assert!(!MANIFEST.grants(Capability::MoneyExecute));
        assert!(!MANIFEST.grants(Capability::MoneyRead));
        assert_eq!(
            MANIFEST.privileged().count(),
            0,
            "no privileged capability at all"
        );
        // The control: the manifest does grant something, so the assertions above are about what
        // is absent rather than about an empty list.
        assert!(MANIFEST.grants(Capability::DbOwnSchema));
        assert!(MANIFEST.grants(Capability::JobsEnqueue));
    }

    #[test]
    fn a_role_is_who_wrote_the_review() {
        assert_eq!(Party::Seller.as_str(), "seller");
        assert_eq!(Party::Buyer.as_str(), "buyer");
    }

    #[test]
    fn the_defaults_are_the_flagged_engineering_numbers() {
        let policy = FeedbackPolicy::defaults();
        assert_eq!(
            policy.window,
            time::Duration::days(14),
            "spec 008 Open §1: a conventional window, not ruled by D5"
        );
        assert_eq!(
            policy.rating_max, 5,
            "spec 008 Open §2 — and the migration's CHECK says the same"
        );
    }

    fn summary(count: i64, rating_sum: i64) -> Summary {
        Summary {
            subject: "maria".to_owned(),
            count,
            rating_sum,
        }
    }

    #[test]
    fn an_average_is_integer_arithmetic_in_hundredths() {
        assert_eq!(
            summary(0, 0).average_centi(),
            None,
            "no reviews, no average"
        );
        assert_eq!(summary(1, 5).average_centi(), Some(500));
        assert_eq!(summary(2, 9).average_centi(), Some(450));
        // 14 / 3 = 4.666… → 467 hundredths, rounded half-up. A float would land on 466 or 467
        // depending on the platform's last bit, which is precisely why this is integer work.
        assert_eq!(summary(3, 14).average_centi(), Some(467));
        // The exact half: 4.5 stars over two reviews is 450, and 3.5 over two is 350 — both land
        // on a boundary, and both must round the same way.
        assert_eq!(summary(2, 7).average_centi(), Some(350));
        // A rounding that is genuinely half-way in hundredths: 10/3 = 333.33 → 333.
        assert_eq!(summary(3, 10).average_centi(), Some(333));
    }
}

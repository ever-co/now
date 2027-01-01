// SPDX-License-Identifier: Apache-2.0
//! The moderation record, inside the caller's transaction.
//!
//! Same contract as every other store here: each function takes `&mut PgConnection`, so the screen
//! record and the domain write it authorises commit together or not at all. That is not a style
//! choice — a `published` submission whose profile row rolled back would be a decision about
//! content nobody can see, and a published profile row whose submission rolled back would be
//! unscreened content live on the site.
//!
//! 🛑 **The model call never happens in here.** It is made by the caller, before the transaction
//! opens, and only its [`Verdict`] crosses this boundary. A network call inside a domain
//! transaction holds row locks across an unbounded wait.

use ever_now_core::ports::PendingEvent;
use ever_now_core::{EverNowError, Result};
use ever_now_moderation_api::{Category, Surface, Verdict};
use ever_now_plugin_api::{Effect, Effects};
use sha2::{Digest as _, Sha256};
use sqlx::{PgConnection, Row};
use time::{Duration, OffsetDateTime};
use ulid::Ulid;

/// AUP §8.4 / D85 §c: manifestly illegal content is removed within 24 hours of a valid report.
pub const TIER_0_DEADLINE: Duration = Duration::hours(24);

/// AUP §8.4: *"everything else we act on as quickly as we can, typically within a few days"*.
/// Seven days is the internal deadline the queue orders by; it is deliberately **not** published as
/// a promise, because D85 §c softened everything outside the four categories on purpose.
pub const TIER_1_DEADLINE: Duration = Duration::days(7);

fn upstream(error: impl core::fmt::Display) -> EverNowError {
    EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}

/// The digest stored on a submission: SHA-256 of the exact bytes screened.
///
/// Over the content alone, deliberately. It is used to recognise *the same bytes submitted again*,
/// which is what makes a replay return the existing decision instead of paying for a second
/// opinion that might differ.
#[must_use]
pub fn digest_of(content: &str) -> String {
    format!("{:x}", Sha256::digest(content.as_bytes()))
}

/// One thing being submitted, already canonicalised by the owning feature.
#[derive(Debug, Clone)]
pub struct NewSubmission {
    /// Which screened surface.
    pub surface: Surface,
    /// What kind of object owns it.
    pub subject_kind: String,
    /// Which object.
    pub subject_id: String,
    /// **Who owns it** — the handle for a card's fields and links.
    ///
    /// Recorded so a human decision survives the subject row being re-created. A profile link is
    /// keyed on its own ULID (a staff approval has to publish that exact row), but that ULID is
    /// minted afresh when a seller removes a link and adds it back — so the exact-subject replay
    /// could never find the rejection a reviewer had just written. See [`prior_decision`] and the
    /// migration `20260903190000_submission_owner.sql`.
    pub subject_owner: Option<String>,
    /// The bytes.
    pub content: String,
}

impl NewSubmission {
    /// Builds one.
    #[must_use]
    pub fn new(
        surface: Surface,
        subject_kind: impl Into<String>,
        subject_id: impl Into<String>,
        content: impl Into<String>,
    ) -> Self {
        Self {
            surface,
            subject_kind: subject_kind.into(),
            subject_id: subject_id.into(),
            subject_owner: None,
            content: content.into(),
        }
    }

    /// Names the owner, enabling the owner-scoped replay fallback in [`prior_decision`].
    ///
    /// Opt-in rather than a required argument: a surface whose subject id is already stable (a
    /// bio lives at the handle) gains nothing from it, and a surface that needs it should have to
    /// say so at the call site somebody reads.
    #[must_use]
    pub fn owned_by(mut self, owner: impl Into<String>) -> Self {
        self.subject_owner = Some(owner.into());
        self
    }
}

/// What produced a verdict — stored so a decision is attributable to a policy and a model.
#[derive(Debug, Clone)]
pub struct ScreenMeta {
    /// The model the gateway says answered.
    pub model: String,
    /// The upstream provider, when the gateway says.
    pub provider: Option<String>,
    /// The digest of the rendered policy prefix.
    pub policy_version: String,
    /// Wall-clock time for the call.
    pub latency_ms: Option<i32>,
}

impl ScreenMeta {
    /// The metadata for a verdict no model produced — no gateway, no policy, or a call that never
    /// got that far. `model` says so in as many words rather than naming a model that did not run.
    #[must_use]
    pub fn unscreened(policy_version: &str) -> Self {
        Self {
            model: "(none)".to_owned(),
            provider: None,
            policy_version: policy_version.to_owned(),
            latency_ms: None,
        }
    }
}

/// The record that was written, and what the caller must do about it.
#[derive(Debug, Clone)]
pub struct Recorded {
    /// The submission's id.
    pub submission_id: String,
    /// **Whether the owning feature may publish.** Comes from
    /// [`ever_now_moderation_api::Verdict::publishes`] and from nowhere else.
    pub published: bool,
    /// The review tier, when held.
    pub priority: Option<i16>,
    /// The verdict as stored.
    pub verdict: String,
    /// The AUP codes.
    pub categories: Vec<String>,
    /// The failure class, when the screen could not answer.
    pub failure_class: Option<String>,
    /// The events to publish — `moderation.held` on every hold, plus
    /// `moderation.screen_unavailable` when the screen itself failed (D85 §3's alert).
    pub effects: Effects,
}

/// A decision a human already made about these exact bytes.
#[derive(Debug, Clone)]
pub struct PriorDecision {
    /// Which submission carried the decision.
    pub submission_id: String,
    /// `approved` or `rejected`.
    pub state: String,
    /// Why, on a rejection.
    pub reason: Option<String>,
}

impl PriorDecision {
    /// Whether the earlier decision permits publication.
    #[must_use]
    pub fn publishes(&self) -> bool {
        self.state == "approved"
    }
}

/// A row of the review queue.
#[derive(Debug, Clone)]
pub struct QueueRow {
    /// The submission.
    pub submission_id: String,
    /// Which surface.
    pub surface: String,
    /// What kind of object.
    pub subject_kind: String,
    /// Which object.
    pub subject_id: String,
    /// The content awaiting a decision. A reviewer cannot decide without seeing it.
    pub content: String,
    /// The verdict that held it.
    pub verdict: String,
    /// The AUP codes.
    pub categories: Vec<String>,
    /// The failure class, when it was held by an outage rather than by a category.
    pub failure_class: Option<String>,
    /// The tier.
    pub priority: i16,
    /// The deadline.
    pub due_at: OffsetDateTime,
    /// When it was submitted.
    pub created_at: OffsetDateTime,
}

/// A held version, as its own submitter sees it.
#[derive(Debug, Clone)]
pub struct HeldVersion {
    /// The submission.
    pub submission_id: String,
    /// Which surface.
    pub surface: String,
    /// What is waiting.
    pub content: String,
    /// When it was submitted.
    pub created_at: OffsetDateTime,
}

/// The content a decision is about, taken under a lock.
#[derive(Debug, Clone)]
pub struct PendingVersion {
    /// The submission.
    pub submission_id: String,
    /// Which surface — the caller matches on it to reach the feature that owns publication.
    pub surface: Surface,
    /// Which object.
    pub subject_id: String,
    /// What kind of object.
    pub subject_kind: String,
    /// The exact bytes to publish on approval. **Not** whatever the live row holds now.
    pub content: String,
}

/// Stamps any open version of this surface+subject `superseded`, with its review row.
///
/// Called **before** the insert, and the order is not incidental: `submission_one_open` is a unique
/// partial index on `(surface, subject_id) WHERE state = 'held'`, so an insert that ran first would
/// be refused by the database rather than replacing anything.
async fn supersede_open(
    conn: &mut PgConnection,
    submission: &NewSubmission,
    now: OffsetDateTime,
) -> Result<()> {
    supersede(conn, submission.surface, &submission.subject_id, now)
        .await
        .map(|_| ())
}

/// Withdraws whatever is open for this surface+subject, returning how many rows moved.
///
/// # Why a deletion is a submission event
///
/// A held revision stays decidable until something supersedes it, and only a NEW version did.
/// So a submitter who filed a bio, saw it held, and then CLEARED the field left the held bytes
/// sitting in the queue — and a later approval republished the very content the submitter had
/// withdrawn, onto a public page, without them touching it. Withdrawal is the fastest remedy a
/// seller has for content they regret; it cannot be the one path that leaves it live.
///
/// Idempotent: nothing open means nothing to do, and `0` is a fact rather than a failure.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn withdraw_open(
    conn: &mut PgConnection,
    surface: Surface,
    subject_id: &str,
    now: OffsetDateTime,
) -> Result<usize> {
    supersede(conn, surface, subject_id, now).await
}

/// The shared body: stamp every open version of this surface+subject `superseded`, with its
/// review row, and say how many there were.
async fn supersede(
    conn: &mut PgConnection,
    surface: Surface,
    subject_id: &str,
    now: OffsetDateTime,
) -> Result<usize> {
    let superseded = sqlx::query(
        "UPDATE p_moderation.submission
            SET state = 'superseded', settled_at = $3
          WHERE surface = $1 AND subject_id = $2 AND state = 'held'
          RETURNING id",
    )
    .bind(surface.as_str())
    .bind(subject_id)
    .bind(now)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    for row in &superseded {
        let old: String = row.try_get("id").map_err(upstream)?;
        sqlx::query(
            "UPDATE p_moderation.review SET state = 'superseded', decided_at = $2
              WHERE submission_id = $1 AND state = 'open'",
        )
        .bind(&old)
        .bind(now)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    }
    Ok(superseded.len())
}

/// The AUP codes a verdict names, as they are stored.
fn category_codes(verdict: &Verdict) -> Vec<String> {
    verdict
        .categories()
        .iter()
        .map(|category| Category::as_str(*category).to_owned())
        .collect()
}

/// How long a person has to decide a hold of this tier.
const fn deadline_of(tier: i16) -> Duration {
    if tier == 0 {
        TIER_0_DEADLINE
    } else {
        TIER_1_DEADLINE
    }
}

fn parse_surface(stored: &str) -> Result<Surface> {
    Surface::parse(stored).ok_or_else(|| {
        EverNowError::Internal(format!("stored surface `{stored}` is not a known surface"))
    })
}

/// The outbox events a hold owes.
///
/// **Neither payload carries the content**, and that is the point: an outbox row fans out to the
/// realtime hub, and held content is by definition content nobody has cleared for publication. The
/// submission id is the pointer for anyone entitled to read it.
///
/// `moderation.screen_unavailable` rides alongside `moderation.held` when the screen itself could
/// not answer. D85 §3: *"it must alert, because hold-everything looks exactly like a quiet day from
/// the outside."* A committed fact rather than only a log line, so an alerting consumer sees exactly
/// the failures that really held content.
fn hold_effects(
    submission_id: &str,
    surface: Surface,
    verdict: &Verdict,
    categories: &[String],
    failure_class: Option<&str>,
    tier: i16,
) -> Effects {
    let mut effects = Effects::none().event(PendingEvent::new(
        ever_now_moderation_api::TOPIC,
        ever_now_moderation_api::MODERATION_HELD,
        serde_json::json!({
            "submission_id": submission_id,
            "surface": surface.as_str(),
            "verdict": verdict.as_str(),
            "categories": categories,
            "priority": tier,
        }),
    ));
    if let Some(class) = failure_class {
        effects = effects.event(PendingEvent::new(
            ever_now_moderation_api::TOPIC,
            ever_now_moderation_api::MODERATION_SCREEN_UNAVAILABLE,
            serde_json::json!({
                "submission_id": submission_id,
                "surface": surface.as_str(),
                "failure_class": class,
            }),
        ));
    }
    effects
}

/// Records one screened submission, and returns whether the owning feature may publish.
///
/// # The compare-and-set
///
/// Any previously-held version of the same surface+subject is stamped `superseded` first, which is
/// what the unique partial index `submission_one_open` requires and what makes "the pending
/// revision" a single row. A superseded version can never be approved into publication afterwards
/// (see [`take_for_decision`]) — spec 019 US3 AC5.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn record(
    conn: &mut PgConnection,
    submission: &NewSubmission,
    verdict: &Verdict,
    meta: &ScreenMeta,
    now: OffsetDateTime,
) -> Result<Recorded> {
    let publishes = verdict.publishes();
    let id = Ulid::new().to_string();
    let digest = digest_of(&submission.content);
    let categories = category_codes(verdict);
    let failure_class = verdict.failure_class().map(|c| c.as_str().to_owned());

    supersede_open(&mut *conn, submission, now).await?;

    let state = if publishes { "published" } else { "held" };
    sqlx::query(
        "INSERT INTO p_moderation.submission
             (id, surface, subject_kind, subject_id, subject_owner, content, digest, state,
              created_at, settled_at)
         VALUES ($1, $2, $3, $4, $10, $5, $6, $7, $8, $9)",
    )
    .bind(&id)
    .bind(submission.surface.as_str())
    .bind(&submission.subject_kind)
    .bind(&submission.subject_id)
    .bind(&submission.content)
    .bind(&digest)
    .bind(state)
    .bind(now)
    .bind(if publishes { Some(now) } else { None })
    .bind(submission.subject_owner.as_deref())
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;

    sqlx::query(
        "INSERT INTO p_moderation.screen
             (submission_id, verdict, categories, failure_class, model, provider, policy_version,
              latency_ms, at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(&id)
    .bind(verdict.as_str())
    .bind(&categories)
    .bind(failure_class.as_deref())
    .bind(&meta.model)
    .bind(meta.provider.as_deref())
    .bind(&meta.policy_version)
    .bind(meta.latency_ms)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;

    let mut effects = Effects::none();
    let mut priority = None;
    if !publishes {
        let tier = verdict.priority();
        let due_at = now + deadline_of(tier);
        sqlx::query(
            "INSERT INTO p_moderation.review
                 (submission_id, priority, due_at, state, created_at)
             VALUES ($1, $2, $3, 'open', $4)",
        )
        .bind(&id)
        .bind(tier)
        .bind(due_at)
        .bind(now)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
        priority = Some(tier);
        effects = hold_effects(
            &id,
            submission.surface,
            verdict,
            &categories,
            failure_class.as_deref(),
            tier,
        );
    }

    Ok(Recorded {
        submission_id: id,
        published: publishes,
        priority,
        verdict: verdict.as_str().to_owned(),
        categories,
        failure_class,
        effects,
    })
}

/// A human decision already made about these exact bytes on this exact subject.
///
/// Spec 019 US3 AC1: *"replay returns the existing decision"*. Without it, a seller whose bio was
/// approved by hand would be re-screened on the next save and could be held again by a model that
/// is not deterministic across versions — and a rejected submitter could resubmit until the model
/// blinked.
///
/// # Two keys, in that order
///
/// The **exact subject** first — `(surface, subject_id, digest)`, the bio surface's key. Then,
/// when the caller names an owner, `(surface, subject_owner, digest)`, which is what makes a
/// decision survive the subject row being re-created: a profile link's subject is its ULID, and
/// removing a link and adding it back mints a new one, so without the fallback a reviewer's
/// rejection would be undone by the submitter re-typing the same URL. That is
/// the exact relitigation this function exists to stop.
///
/// `ORDER BY (s.subject_id = $2) DESC` keeps the exact match winning when both exist: the owner
/// fallback is a wider net, not a replacement.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn prior_decision(
    conn: &mut PgConnection,
    surface: Surface,
    subject_id: &str,
    subject_owner: Option<&str>,
    content: &str,
) -> Result<Option<PriorDecision>> {
    let row = sqlx::query(
        "SELECT s.id, s.state, r.reason
           FROM p_moderation.submission s
           LEFT JOIN p_moderation.review r ON r.submission_id = s.id
          WHERE s.surface = $1 AND s.digest = $3
            AND (s.subject_id = $2
                 OR ($4::text IS NOT NULL AND s.subject_owner = $4))
            AND s.state IN ('approved', 'rejected')
          ORDER BY (s.subject_id = $2) DESC, s.created_at DESC
          LIMIT 1",
    )
    .bind(surface.as_str())
    .bind(subject_id)
    .bind(digest_of(content))
    .bind(subject_owner)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.map(|row| {
        Ok(PriorDecision {
            submission_id: row.try_get("id").map_err(upstream)?,
            state: row.try_get("state").map_err(upstream)?,
            reason: row.try_get("reason").map_err(upstream)?,
        })
    })
    .transpose()
}

/// An open review about some exact bytes, and what the screen said when it filed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenVersion {
    /// The submission.
    pub submission_id: String,
    /// `fail` or `unsure` (a model judged it) or `unavailable` (the screen could not answer).
    pub verdict: String,
}

impl OpenVersion {
    /// Whether a MODEL made this hold. An outage hold was never judged at all.
    #[must_use]
    pub fn judged(&self) -> bool {
        self.verdict != "unavailable"
    }
}

/// The open review, if any, that is already about these exact bytes on this exact subject.
///
/// A submitter who files the same bytes again while a person has yet to look at them is asking the
/// question a second time, and the answer is already in the queue. Filing it again supersedes the
/// open version with a copy of itself: a new submission, a new review row and a new deadline for
/// bytes nobody changed, on every retry. A caller that re-states what it holds (a workspace
/// integration's sync, the roster import's re-run) would do that for ever, and could also keep
/// asking until the model answered differently.
///
/// The verdict rides along because the two kinds of hold are not the same question: one a model
/// JUDGED is answered by its review and never asked again, while one filed because the screen
/// could not answer was never judged — the caller asks the screen again, and keeps this review
/// only while it still cannot ([`OpenVersion::judged`]).
///
/// Matched like [`prior_decision`]: the exact subject first, then the owner, so a link or a team
/// member whose row was re-created is still recognised. A caller that must not take one row's
/// review for another's passes no owner.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn open_version(
    conn: &mut PgConnection,
    surface: Surface,
    subject_id: &str,
    subject_owner: Option<&str>,
    content: &str,
) -> Result<Option<OpenVersion>> {
    let row = sqlx::query(
        "SELECT s.id, c.verdict
           FROM p_moderation.submission s
           JOIN p_moderation.screen c ON c.submission_id = s.id
          WHERE s.surface = $1 AND s.digest = $3
            AND (s.subject_id = $2
                 OR ($4::text IS NOT NULL AND s.subject_owner = $4))
            AND s.state = 'held'
          ORDER BY (s.subject_id = $2) DESC, s.created_at DESC
          LIMIT 1",
    )
    .bind(surface.as_str())
    .bind(subject_id)
    .bind(digest_of(content))
    .bind(subject_owner)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.map(|row| {
        Ok(OpenVersion {
            submission_id: row.try_get("id").map_err(upstream)?,
            verdict: row.try_get("verdict").map_err(upstream)?,
        })
    })
    .transpose()
}

/// Where one piece of an owner's content stands with the reviewers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
    /// The surface it was submitted on.
    pub surface: String,
    /// The SHA-256 of the bytes ([`digest_of`]).
    pub digest: String,
    /// `held` (a person has yet to decide), `approved` or `rejected`.
    pub state: String,
    /// What the screen said when it filed it: `pass`, `fail`, `unsure` or `unavailable`. A `held`
    /// row that is `unavailable` was never judged.
    pub verdict: String,
}

/// The latest standing of everything submitted about `owner` — as the subject itself (a handle, a
/// card's fields) or as the owner of the subject (a link, a team member) — one row per surface and
/// digest. What a caller that re-states content reads to say "these bytes are already waiting" or
/// "staff said no to these bytes" without filing anything.
///
/// Superseded and auto-published versions are not standing: only what a person has decided, or has
/// yet to.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn standing_for(conn: &mut PgConnection, owner: &str) -> Result<Vec<Standing>> {
    let rows = sqlx::query(
        "SELECT DISTINCT ON (s.surface, s.digest) s.surface, s.digest, s.state, c.verdict
           FROM p_moderation.submission s
           JOIN p_moderation.screen c ON c.submission_id = s.id
          WHERE (s.subject_id = $1 OR s.subject_owner = $1)
            AND s.state IN ('held', 'approved', 'rejected')
          ORDER BY s.surface, s.digest, s.created_at DESC, s.id DESC",
    )
    .bind(owner)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            Ok(Standing {
                surface: row.try_get("surface").map_err(upstream)?,
                digest: row.try_get("digest").map_err(upstream)?,
                state: row.try_get("state").map_err(upstream)?,
                verdict: row.try_get("verdict").map_err(upstream)?,
            })
        })
        .collect()
}

/// One submission about an owner's content that a person has yet to decide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenItem {
    /// The submission.
    pub submission_id: String,
    /// The surface it was submitted on.
    pub surface: String,
    /// What kind of object it is about (`handle`, `link`, `link.label`, …).
    pub subject_kind: String,
    /// Who the submission names as the subject's owner, when it names one.
    pub subject_owner: Option<String>,
    /// The SHA-256 of the bytes ([`digest_of`]).
    pub digest: String,
    /// What the screen said: `fail` (it matched a prohibited category), `unsure` (it would not
    /// commit) or `unavailable` (it could not answer).
    pub verdict: String,
    /// The policy sections the screen named, if it named any. An `unsure` that names one is a
    /// judgement about the content; an `unsure` that names none is the model declining to say.
    pub categories: Vec<String>,
    /// Whether the screen ever answered `fail` for these same bytes on this surface about this
    /// subject or this owner — in this submission or any earlier one, whatever became of it. A
    /// rejection by the screen does not stop being one because a later submission of the same
    /// bytes, made while the screen was down, superseded it.
    pub failed_before: bool,
}

/// Whether the screen ever answered `fail` for the bytes of `s`, as SQL ([`OpenItem::failed_before`]).
macro_rules! failed_before {
    () => {
        "EXISTS (
            SELECT 1
              FROM p_moderation.submission e
              JOIN p_moderation.screen ec ON ec.submission_id = e.id
             WHERE e.surface = s.surface AND e.digest = s.digest
               AND (e.subject_id = s.subject_id
                    OR (s.subject_owner IS NOT NULL AND e.subject_owner = s.subject_owner))
               AND ec.verdict = 'fail'
         )"
    };
}

/// Every open submission about `owner` — as the subject or as the subject's owner — oldest first,
/// each with the screen's verdict on it. What a staff act that decides a whole owner's queue reads
/// (the roster import's `--staff-approve`), so it can tell "the screen could not say" from "the
/// screen said no".
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn open_for(conn: &mut PgConnection, owner: &str) -> Result<Vec<OpenItem>> {
    let rows = sqlx::query(concat!(
        "SELECT s.id, s.surface, s.subject_kind, s.subject_owner, s.digest, c.verdict,
                c.categories, ",
        failed_before!(),
        " AS failed_before
           FROM p_moderation.submission s
           JOIN p_moderation.screen c ON c.submission_id = s.id
          WHERE (s.subject_id = $1 OR s.subject_owner = $1) AND s.state = 'held'
          ORDER BY s.created_at, s.id",
    ))
    .bind(owner)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            Ok(OpenItem {
                submission_id: row.try_get("id").map_err(upstream)?,
                surface: row.try_get("surface").map_err(upstream)?,
                subject_kind: row.try_get("subject_kind").map_err(upstream)?,
                subject_owner: row.try_get("subject_owner").map_err(upstream)?,
                digest: row.try_get("digest").map_err(upstream)?,
                verdict: row.try_get("verdict").map_err(upstream)?,
                categories: row.try_get("categories").map_err(upstream)?,
                failed_before: row.try_get("failed_before").map_err(upstream)?,
            })
        })
        .collect()
}

/// Whether a person's last word on the bytes of `s`, for this subject or this owner, was no: as SQL,
/// what [`prior_decision`] finds.
macro_rules! refused_before {
    () => {
        "COALESCE((
            SELECT e.state = 'rejected'
              FROM p_moderation.submission e
             WHERE e.surface = s.surface AND e.digest = s.digest
               AND (e.subject_id = s.subject_id
                    OR (s.subject_owner IS NOT NULL AND e.subject_owner = s.subject_owner))
               AND e.state IN ('approved', 'rejected')
             ORDER BY (e.subject_id = s.subject_id) DESC, e.created_at DESC
             LIMIT 1), false)"
    };
}

/// An open review nobody has judged: the screen could not answer when the text was filed.
#[derive(Debug, Clone)]
pub struct UnjudgedHold {
    /// The submission waiting.
    pub submission_id: String,
    /// What was submitted, to ask the screen about again.
    pub submission: NewSubmission,
}

/// The next unjudged hold after the one named, oldest first and round again from the start; an
/// empty `after` starts at the oldest. Going round is what keeps one text the screen cannot read
/// from standing in front of every other.
///
/// Bytes the screen ever answered `fail` for are not offered ([`OpenItem::failed_before`]), nor are
/// bytes a person refused this owner elsewhere: they were judged, and stay with a person.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn next_unjudged(conn: &mut PgConnection, after: &str) -> Result<Option<UnjudgedHold>> {
    let row = sqlx::query(concat!(
        "SELECT s.id, s.surface, s.subject_kind, s.subject_id, s.subject_owner, s.content
           FROM p_moderation.submission s
           JOIN p_moderation.screen c ON c.submission_id = s.id
          WHERE s.state = 'held' AND c.verdict = 'unavailable' AND NOT ",
        failed_before!(),
        " AND NOT ",
        refused_before!(),
        " ORDER BY (s.id > $1) DESC, s.id LIMIT 1",
    ))
    .bind(after)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.map(|row| {
        let surface: String = row.try_get("surface").map_err(upstream)?;
        Ok(UnjudgedHold {
            submission_id: row.try_get("id").map_err(upstream)?,
            submission: NewSubmission {
                surface: parse_surface(&surface)?,
                subject_kind: row.try_get("subject_kind").map_err(upstream)?,
                subject_id: row.try_get("subject_id").map_err(upstream)?,
                subject_owner: row.try_get("subject_owner").map_err(upstream)?,
                content: row.try_get("content").map_err(upstream)?,
            },
        })
    })
    .transpose()
}

/// Replaces "the screen could not answer" with the answer it gave later, and re-files the open
/// review under it: a judged hold takes its own tier and never a later deadline than it had.
/// Returns the events that owes, or `None` when the review was judged meanwhile, which must win.
///
/// Call it with the submission locked ([`take_for_decision`]), in the transaction that acts on the
/// answer.
///
/// # Errors
/// [`EverNowError::Invalid`] for a verdict that is itself no answer; [`EverNowError::Upstream`] on
/// storage failure.
pub async fn judge(
    conn: &mut PgConnection,
    pending: &PendingVersion,
    verdict: &Verdict,
    meta: &ScreenMeta,
    now: OffsetDateTime,
) -> Result<Option<Effects>> {
    if verdict.failure_class().is_some() {
        return Err(EverNowError::invalid(
            "the screen did not answer, so there is nothing to record",
        ));
    }
    let categories = category_codes(verdict);
    let written = sqlx::query(
        "UPDATE p_moderation.screen
            SET verdict = $2, categories = $3, failure_class = NULL, model = $4, provider = $5,
                policy_version = $6, latency_ms = $7, at = $8
          WHERE submission_id = $1 AND verdict = 'unavailable'",
    )
    .bind(&pending.submission_id)
    .bind(verdict.as_str())
    .bind(&categories)
    .bind(&meta.model)
    .bind(meta.provider.as_deref())
    .bind(&meta.policy_version)
    .bind(meta.latency_ms)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    if written.rows_affected() == 0 {
        return Ok(None);
    }
    if verdict.publishes() {
        return Ok(Some(Effects::none()));
    }
    let tier = verdict.priority();
    sqlx::query(
        "UPDATE p_moderation.review SET priority = $2, due_at = LEAST(due_at, $3)
          WHERE submission_id = $1 AND state = 'open'",
    )
    .bind(&pending.submission_id)
    .bind(tier)
    .bind(now + deadline_of(tier))
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(Some(hold_effects(
        &pending.submission_id,
        pending.surface,
        verdict,
        &categories,
        None,
        tier,
    )))
}

/// The open queue, in the deterministic order FR-023 requires: tier, then deadline, then arrival,
/// then id — so two reviewers looking at the same moment see the same list.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn queue(conn: &mut PgConnection, limit: i64) -> Result<Vec<QueueRow>> {
    let rows = sqlx::query(
        "SELECT s.id, s.surface, s.subject_kind, s.subject_id, s.content, s.created_at,
                c.verdict, c.categories, c.failure_class,
                r.priority, r.due_at
           FROM p_moderation.review r
           JOIN p_moderation.submission s ON s.id = r.submission_id
           JOIN p_moderation.screen c ON c.submission_id = r.submission_id
          WHERE r.state = 'open'
          ORDER BY r.priority ASC, r.due_at ASC, r.created_at ASC, r.submission_id ASC
          LIMIT $1",
    )
    .bind(limit)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            Ok(QueueRow {
                submission_id: row.try_get("id").map_err(upstream)?,
                surface: row.try_get("surface").map_err(upstream)?,
                subject_kind: row.try_get("subject_kind").map_err(upstream)?,
                subject_id: row.try_get("subject_id").map_err(upstream)?,
                content: row.try_get("content").map_err(upstream)?,
                verdict: row.try_get("verdict").map_err(upstream)?,
                categories: row.try_get("categories").map_err(upstream)?,
                failure_class: row.try_get("failure_class").map_err(upstream)?,
                priority: row.try_get("priority").map_err(upstream)?,
                due_at: row.try_get("due_at").map_err(upstream)?,
                created_at: row.try_get("created_at").map_err(upstream)?,
            })
        })
        .collect()
}

/// How many submissions are waiting, and how many are past their deadline.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn open_counts(conn: &mut PgConnection, now: OffsetDateTime) -> Result<(i64, i64)> {
    let row = sqlx::query(
        "SELECT count(*) AS open,
                count(*) FILTER (WHERE due_at < $1) AS overdue
           FROM p_moderation.review WHERE state = 'open'",
    )
    .bind(now)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok((
        row.try_get("open").map_err(upstream)?,
        row.try_get("overdue").map_err(upstream)?,
    ))
}

/// When the screen last actually answered.
///
/// The number the admin desk renders beside the queue. D85 §3's whole point: *"a silent
/// hold-everything is indistinguishable from a quiet day"* — an empty queue with a screen that
/// last answered nine hours ago is not the same system as an empty queue with a live screen.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn screen_last_answered_at(conn: &mut PgConnection) -> Result<Option<OffsetDateTime>> {
    let row =
        sqlx::query("SELECT max(at) AS at FROM p_moderation.screen WHERE verdict <> 'unavailable'")
            .fetch_one(&mut *conn)
            .await
            .map_err(upstream)?;
    row.try_get("at").map_err(upstream)
}

/// The version still waiting on this surface+subject, if any — the submitter's own status read.
///
/// AUP §8.1 and spec 019 US3 AC4: the submitter is told their content is held and nothing more. No
/// model rationale, no category codes, no queue position; those are private (FR-026).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn held_version(
    conn: &mut PgConnection,
    surface: Surface,
    subject_id: &str,
) -> Result<Option<HeldVersion>> {
    let row = sqlx::query(
        "SELECT id, surface, content, created_at FROM p_moderation.submission
          WHERE surface = $1 AND subject_id = $2 AND state = 'held'",
    )
    .bind(surface.as_str())
    .bind(subject_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.map(|row| {
        Ok(HeldVersion {
            submission_id: row.try_get("id").map_err(upstream)?,
            surface: row.try_get("surface").map_err(upstream)?,
            content: row.try_get("content").map_err(upstream)?,
            created_at: row.try_get("created_at").map_err(upstream)?,
        })
    })
    .transpose()
}

/// Every version still waiting for one subject across all surfaces — what the dashboard shows a
/// seller about their own card.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn held_versions_for(
    conn: &mut PgConnection,
    subject_id: &str,
) -> Result<Vec<HeldVersion>> {
    let rows = sqlx::query(
        "SELECT id, surface, content, created_at FROM p_moderation.submission
          WHERE subject_id = $1 AND state = 'held' ORDER BY created_at",
    )
    .bind(subject_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            Ok(HeldVersion {
                submission_id: row.try_get("id").map_err(upstream)?,
                surface: row.try_get("surface").map_err(upstream)?,
                content: row.try_get("content").map_err(upstream)?,
                created_at: row.try_get("created_at").map_err(upstream)?,
            })
        })
        .collect()
}

/// Takes the pending version under a row lock, ready for a decision.
///
/// **This is the compare-and-set.** It refuses anything that is not still `held`, which is exactly
/// the case spec 019 US3 AC5 rules on: file bio A (held), file bio B (held — A is now `superseded`),
/// then approve A. A must be refused, or A's decision would publish B's bytes.
///
/// # Errors
/// [`EverNowError::NotFound`] for an unknown submission; [`EverNowError::Conflict`] when it is no longer
/// the pending version — with a message that names which state it is in, because "superseded" and
/// "already decided" are different things to a reviewer.
pub async fn take_for_decision(
    conn: &mut PgConnection,
    submission_id: &str,
) -> Result<PendingVersion> {
    let row = sqlx::query(
        "SELECT surface, subject_kind, subject_id, content, state
           FROM p_moderation.submission WHERE id = $1 FOR UPDATE",
    )
    .bind(submission_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?
    .ok_or_else(|| EverNowError::NotFound(format!("no submission `{submission_id}`")))?;

    let state: String = row.try_get("state").map_err(upstream)?;
    if state != "held" {
        return Err(EverNowError::Conflict(format!(
            "this version is `{state}`, not awaiting review. A superseded version cannot be \
             published, because its submitter has since replaced it"
        )));
    }
    let surface: String = row.try_get("surface").map_err(upstream)?;
    let surface = parse_surface(&surface)?;
    Ok(PendingVersion {
        submission_id: submission_id.to_owned(),
        surface,
        subject_id: row.try_get("subject_id").map_err(upstream)?,
        subject_kind: row.try_get("subject_kind").map_err(upstream)?,
        content: row.try_get("content").map_err(upstream)?,
    })
}

/// Stamps the decision. Call it in the same transaction as the publication it authorises.
///
/// # Errors
/// [`EverNowError::Invalid`] when a rejection carries no reason — the submitter is shown it, and a
/// refusal they cannot act on is one they will simply retry. (It cites no AUP section for an
/// appeal: the published policy has eight sections and no ninth, and deliberately promises no
/// appeal.)
/// [`EverNowError::Upstream`] on storage failure.
pub async fn settle(
    conn: &mut PgConnection,
    submission_id: &str,
    approved: bool,
    decided_by: &str,
    reason: Option<&str>,
    now: OffsetDateTime,
) -> Result<()> {
    let reason = reason.map(str::trim).filter(|r| !r.is_empty());
    if !approved && reason.is_none() {
        return Err(EverNowError::invalid(
            "a rejection must carry a reason. The submitter is shown it, and a refusal they \n             cannot act on is one they will simply retry",
        ));
    }
    let state = if approved { "approved" } else { "rejected" };
    close(conn, submission_id, state, state, decided_by, reason, now).await
}

/// Closes a review the screen itself cleared on a later try, where [`settle`] closes one a person
/// decided.
///
/// Text that `went_live` is stored as any pass is, so the same bytes saved again are screened
/// again. Text that did not, a handle its submitter still has to claim, is stored as approved:
/// that is what [`prior_decision`] finds, so claiming it does not need a second answer.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn settle_cleared(
    conn: &mut PgConnection,
    submission_id: &str,
    went_live: bool,
    decided_by: &str,
    reason: &str,
    now: OffsetDateTime,
) -> Result<()> {
    let state = if went_live { "published" } else { "approved" };
    close(
        conn,
        submission_id,
        state,
        "approved",
        decided_by,
        Some(reason),
        now,
    )
    .await
}

async fn close(
    conn: &mut PgConnection,
    submission_id: &str,
    submission_state: &str,
    review_state: &str,
    decided_by: &str,
    reason: Option<&str>,
    now: OffsetDateTime,
) -> Result<()> {
    sqlx::query("UPDATE p_moderation.submission SET state = $2, settled_at = $3 WHERE id = $1")
        .bind(submission_id)
        .bind(submission_state)
        .bind(now)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    sqlx::query(
        "UPDATE p_moderation.review
            SET state = $2, decided_by = $3, decided_at = $4, reason = $5
          WHERE submission_id = $1",
    )
    .bind(submission_id)
    .bind(review_state)
    .bind(decided_by)
    .bind(now)
    .bind(reason)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// The effects a decision publishes: nothing on the outbox today.
///
/// Named rather than absent so the seam is visible. A decision notification belongs to the mail
/// side, and inventing an event here that nothing consumes would look like the feature exists.
#[must_use]
pub fn decision_effects() -> Effects {
    Effects::none()
}

/// Whether a set of effects contains the unavailability alert — used by the tests that assert
/// D85 §3's alarm actually fires.
#[must_use]
pub fn contains_unavailable_alert(effects: &Effects) -> bool {
    effects.as_slice().iter().any(|effect| match effect {
        Effect::Event(event) => {
            event.event_type == ever_now_moderation_api::MODERATION_SCREEN_UNAVAILABLE
        }
        _ => false,
    })
}

/// Whether a set of effects contains the hold event.
#[must_use]
pub fn contains_held_event(effects: &Effects) -> bool {
    effects.as_slice().iter().any(|effect| match effect {
        Effect::Event(event) => event.event_type == ever_now_moderation_api::MODERATION_HELD,
        _ => false,
    })
}

/// One submission in full: what was submitted, what the screen said, and what a human did.
///
/// The queue's [`QueueRow`] deliberately carries only what a *list* needs; this is what the detail
/// page needs, including the fields that only exist after a decision. Separate types rather than
/// one with a dozen `Option`s, because the list is read far more often and a row that carried the
/// rationale would put held content in every response that merely counts the queue.
#[derive(Debug, Clone)]
pub struct SubmissionDetail {
    /// The submission.
    pub submission_id: String,
    /// Which surface.
    pub surface: String,
    /// What kind of object.
    pub subject_kind: String,
    /// Which object.
    pub subject_id: String,
    /// The exact bytes submitted.
    pub content: String,
    /// `published` · `held` · `approved` · `rejected` · `superseded`.
    pub state: String,
    /// When it was submitted.
    pub created_at: OffsetDateTime,
    /// When it left `held`, if it has.
    pub settled_at: Option<OffsetDateTime>,
    /// The verdict as stored.
    pub verdict: String,
    /// The AUP codes.
    pub categories: Vec<String>,
    /// The failure class, when an outage held it.
    pub failure_class: Option<String>,
    /// The model that actually answered — not the one that was asked for.
    pub model: String,
    /// The upstream provider, when the gateway said.
    pub provider: Option<String>,
    /// The digest of the rendered policy this was screened against.
    pub policy_version: String,
    /// How long the call took.
    pub latency_ms: Option<i32>,
    /// When the screen answered.
    pub screened_at: OffsetDateTime,
    /// The review tier, when one was opened.
    pub priority: Option<i16>,
    /// The deadline, when one was opened.
    pub due_at: Option<OffsetDateTime>,
    /// The review's own state.
    pub review_state: Option<String>,
    /// Who decided.
    pub decided_by: Option<String>,
    /// When.
    pub decided_at: Option<OffsetDateTime>,
    /// The reason a rejection carried.
    pub reason: Option<String>,
}

/// Reads one submission with its screen and (if any) its review.
///
/// Deliberately readable in **every** state, not just `held`: a reviewer arriving from an audit row
/// needs to see what was decided as much as what is waiting, and a detail page that 404'd on
/// everything already settled would make the audit unfollowable.
///
/// # Errors
/// [`EverNowError::NotFound`] for an unknown id; [`EverNowError::Upstream`] on storage failure.
pub async fn detail(conn: &mut PgConnection, submission_id: &str) -> Result<SubmissionDetail> {
    let row = sqlx::query(
        "SELECT s.id, s.surface, s.subject_kind, s.subject_id, s.content, s.state, s.created_at,
                s.settled_at,
                c.verdict, c.categories, c.failure_class, c.model, c.provider, c.policy_version,
                c.latency_ms, c.at AS screened_at,
                r.priority, r.due_at, r.state AS review_state, r.decided_by, r.decided_at, r.reason
           FROM p_moderation.submission s
           JOIN p_moderation.screen c ON c.submission_id = s.id
           LEFT JOIN p_moderation.review r ON r.submission_id = s.id
          WHERE s.id = $1",
    )
    .bind(submission_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?
    .ok_or_else(|| EverNowError::not_found("no such submission"))?;

    Ok(SubmissionDetail {
        submission_id: row.try_get("id").map_err(upstream)?,
        surface: row.try_get("surface").map_err(upstream)?,
        subject_kind: row.try_get("subject_kind").map_err(upstream)?,
        subject_id: row.try_get("subject_id").map_err(upstream)?,
        content: row.try_get("content").map_err(upstream)?,
        state: row.try_get("state").map_err(upstream)?,
        created_at: row.try_get("created_at").map_err(upstream)?,
        settled_at: row.try_get("settled_at").map_err(upstream)?,
        verdict: row.try_get("verdict").map_err(upstream)?,
        categories: row.try_get("categories").map_err(upstream)?,
        failure_class: row.try_get("failure_class").map_err(upstream)?,
        model: row.try_get("model").map_err(upstream)?,
        provider: row.try_get("provider").map_err(upstream)?,
        policy_version: row.try_get("policy_version").map_err(upstream)?,
        latency_ms: row.try_get("latency_ms").map_err(upstream)?,
        screened_at: row.try_get("screened_at").map_err(upstream)?,
        priority: row.try_get("priority").map_err(upstream)?,
        due_at: row.try_get("due_at").map_err(upstream)?,
        review_state: row.try_get("review_state").map_err(upstream)?,
        decided_by: row.try_get("decided_by").map_err(upstream)?,
        decided_at: row.try_get("decided_at").map_err(upstream)?,
        reason: row.try_get("reason").map_err(upstream)?,
    })
}

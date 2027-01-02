// SPDX-License-Identifier: Apache-2.0
//! The screening seam every submitting surface goes through (D85, AUP §8.1).
//!
//! # The shape, and the one rule that makes it safe
//!
//! ```text
//! submit ──▶ canonicalise (the owning feature's existing rules)
//!         │
//!         ├──▶ [OUTSIDE any transaction]  decide(...)
//!         │       replay a human decision on these exact bytes, if there is one
//!         │       otherwise: policy prefix (cached) + the content, as separate turns
//!         │       ▼  Verdict ∈ { Pass, Fail, Unsure, Unavailable }
//!         │
//!         └──▶ [ONE transaction]
//!                if verdict.publishes():  the domain write proceeds
//!                else:                    the domain write does NOT, and
//!                                         store::record writes submission + screen + review
//!                                         and returns the outbox effects (moderation.held,
//!                                         and moderation.screen_unavailable on an outage)
//!              COMMIT
//! ```
//!
//! **The model call is outside the transaction, always.** A network call inside a domain
//! transaction holds row locks across an unbounded wait, and the wait here is a third party's.
//!
//! # The two things this module deliberately does not do
//!
//! It never decides publication itself: every branch reads
//! [`ever_now_moderation_api::Verdict::publishes`]. And it never turns a screening failure into an
//! HTTP error — a `503` would leave the caller free to retry into a publish, which is the exact
//! shape of the bug D85 §3 rules against.

use axum::Json;
use axum::http::StatusCode;
use ever_now_moderation_api::{FailureClass, ScreenRequest, Surface, Verdict, screen_or_hold};
use ever_now_plugin_moderation_ai::store::{self, NewSubmission, ScreenMeta};
use sqlx::PgConnection;
use time::OffsetDateTime;

use crate::AppState;

/// What the screen (or a replay of an earlier human decision) concluded.
#[derive(Debug, Clone)]
pub struct Decision {
    /// The verdict to record. On a replay this is the verdict the human decision implies.
    pub verdict: Verdict,
    /// What produced it.
    pub meta: ScreenMeta,
    /// The submission a replay is answering with, when this is one.
    pub replay_of: Option<String>,
    /// Why it was refused, when a replayed rejection carried a reason.
    pub reason: Option<String>,
    /// Whether this answers with a review that is still OPEN: the same bytes are already waiting
    /// for a person ([`decide_once`]). Held, like every answer that is not a pass, and nothing new
    /// is filed for it.
    pub waiting: bool,
    /// What the screen gave this time, when it was asked again about an open hold it could not
    /// answer and still could not ([`decide_once`]). The open review keeps the class it was filed
    /// with; this is the one the call just got. See [`Decision::failure_class`].
    pub asked_again: Option<FailureClass>,
}

impl Decision {
    /// 🔒 The single question every calling surface asks. Delegates to
    /// [`ever_now_moderation_api::Verdict::publishes`] and adds nothing.
    #[must_use]
    pub const fn publishes(&self) -> bool {
        self.verdict.publishes()
    }

    /// Whether this answer came from a record that already exists — a human decision, or an open
    /// review of the same bytes — rather than from the model. A replay files nothing.
    #[must_use]
    pub const fn is_replay(&self) -> bool {
        self.replay_of.is_some()
    }

    /// Whether a person already said no to these exact bytes.
    #[must_use]
    pub const fn is_replayed_rejection(&self) -> bool {
        self.replay_of.is_some() && !self.waiting && !self.verdict.publishes()
    }

    /// Why the screen could not answer on THIS call, when it was asked and could not: the
    /// verdict's own class, or, when an outage hold was asked again and the answer is its open
    /// review, what the screen gave this time ([`Decision::asked_again`]). `None` when the screen
    /// answered, and when nothing asked it (a replay of a person's decision or of a judged hold).
    #[must_use]
    pub const fn failure_class(&self) -> Option<FailureClass> {
        match self.asked_again {
            Some(class) => Some(class),
            None => self.verdict.failure_class(),
        }
    }
}

/// The policy version to stamp when no model ran — a missing gateway, a missing policy, or a
/// replay. Named rather than `""` so a screen row is never silently versionless.
const NO_POLICY: &str = "(unconfigured)";

/// Screens one submission, **outside any transaction**.
///
/// Replay comes first (spec 019 US3 AC1: *"replay returns the existing decision"*). Without it a
/// seller whose bio a human approved would be re-screened on their next save and could be held by a
/// model that answers differently across versions — and a rejected submitter could resubmit until
/// the model blinked.
///
/// # Errors
/// `503` only when the database itself is unreachable for the replay lookup. A screening failure is
/// never an error here; it is a held verdict.
pub async fn decide(
    state: &AppState,
    conn: &mut PgConnection,
    submission: &NewSubmission,
) -> Result<Decision, (StatusCode, String)> {
    decide_inner(state, conn, submission, Replay::Decisions).await
}

/// [`decide`] for a caller that RE-STATES what it holds: a workspace integration putting the same
/// card again, the roster import's re-run.
///
/// One more replay, after the human one: when these exact bytes are already waiting in an open
/// review, the answer is that review, and nothing is filed — the same bytes sent a hundred times
/// are one queue item with its first deadline. What "already waiting" means depends on why:
///
/// - a hold a MODEL made (`fail`, `unsure`) is answered by its review and the model is never
///   asked again: asking until it says something else is how a held line gets past a screen;
/// - a hold made because the screen could NOT answer (`unavailable`) was never judged, so the
///   screen IS asked again, and that is how it gets judged once the screen is back. While it still
///   cannot answer, the existing review stands and nothing is filed: an outage must not turn every
///   retry into a superseded copy of the same question.
///
/// The console's own save keeps [`decide`]: a person pressing save again is a new act, and its
/// behaviour is unchanged.
///
/// # Errors
/// As [`decide`].
pub async fn decide_once(
    state: &AppState,
    conn: &mut PgConnection,
    submission: &NewSubmission,
) -> Result<Decision, (StatusCode, String)> {
    decide_inner(state, conn, submission, Replay::OpenOfSubmission).await
}

/// [`decide_once`] for content whose review is about one ROW that the submission cannot name yet.
///
/// A link is screened before the save knows which row will carry it, so its submission names the
/// card's handle as its subject. An open review found that way — by owner and bytes — may be about
/// ANOTHER row with the same bytes, and a row that takes another row's review for its own ends up
/// with no review at all once that other row is gone. `row_subject` is the subject the open
/// review must be about (the surviving row's id, or its label's subject), matched exactly. A
/// person's earlier decision is still found as [`decide`] finds it, by the submission's own
/// subject and owner: re-typing a rejected URL does not undo the no.
///
/// # Errors
/// As [`decide`].
pub async fn decide_once_for_row(
    state: &AppState,
    conn: &mut PgConnection,
    submission: &NewSubmission,
    row_subject: &str,
) -> Result<Decision, (StatusCode, String)> {
    decide_inner(state, conn, submission, Replay::OpenOfRow(row_subject)).await
}

/// Which existing records answer a submission before the model is asked.
#[derive(Debug, Clone, Copy)]
enum Replay<'a> {
    /// A person's decision on these bytes. What every submitter gets.
    Decisions,
    /// That, and an open review of these bytes about the submission's own subject or owner.
    OpenOfSubmission,
    /// That, and an open review of these bytes about exactly this subject.
    OpenOfRow(&'a str),
}

async fn decide_inner(
    state: &AppState,
    conn: &mut PgConnection,
    submission: &NewSubmission,
    replay: Replay<'_>,
) -> Result<Decision, (StatusCode, String)> {
    if let Some(prior) = store::prior_decision(
        &mut *conn,
        submission.surface,
        &submission.subject_id,
        submission.subject_owner.as_deref(),
        &submission.content,
    )
    .await
    .map_err(|error| (StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?
    {
        let verdict = if prior.publishes() {
            Verdict::Pass
        } else {
            // A human said no to these exact bytes on this exact subject. Re-asking the model would
            // be spending money to overturn a decision a person made, which is backwards.
            Verdict::Fail {
                categories: Vec::new(),
            }
        };
        return Ok(Decision {
            verdict,
            meta: ScreenMeta::unscreened(NO_POLICY),
            replay_of: Some(prior.submission_id),
            reason: prior.reason,
            waiting: false,
            asked_again: None,
        });
    }
    let open_about = match replay {
        Replay::Decisions => None,
        Replay::OpenOfSubmission => Some((
            submission.subject_id.as_str(),
            submission.subject_owner.as_deref(),
        )),
        Replay::OpenOfRow(subject) => Some((subject, None)),
    };
    let open = match open_about {
        Some((subject, owner)) => store::open_version(
            &mut *conn,
            submission.surface,
            subject,
            owner,
            &submission.content,
        )
        .await
        .map_err(|error| (StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?,
        None => None,
    };
    // The open review as an answer: not a pass, so it holds, and which of the holding verdicts is
    // beside the point, because a replay records nothing — the review keeps the verdict it has.
    let waiting = |open: store::OpenVersion, asked_again: Option<FailureClass>| Decision {
        verdict: Verdict::Unsure {
            categories: Vec::new(),
        },
        meta: ScreenMeta::unscreened(NO_POLICY),
        replay_of: Some(open.submission_id),
        reason: None,
        waiting: true,
        asked_again,
    };
    if let Some(judged) = open.clone().filter(store::OpenVersion::judged) {
        return Ok(waiting(judged, None));
    }

    let (verdict, meta) = ask(state, submission).await;
    // An outage hold, asked again, and the screen still cannot answer: the review that is open is
    // the review. A second `unavailable` filed over the first would be the same question with a
    // new deadline, once per retry, for as long as the outage lasts.
    if let Some(unjudged) = open
        && let Verdict::Unavailable { class } = verdict
    {
        return Ok(waiting(unjudged, Some(class)));
    }
    Ok(Decision {
        verdict,
        meta,
        replay_of: None,
        reason: None,
        waiting: false,
        asked_again: None,
    })
}

/// Asks the screen about one submission, **outside any transaction**: its verdict, and what
/// produced it.
pub(crate) async fn ask(state: &AppState, submission: &NewSubmission) -> (Verdict, ScreenMeta) {
    let screened = screen_or_hold(state.screen.as_deref(), &screen_request(submission)).await;
    let meta = ScreenMeta {
        model: screened
            .model
            .unwrap_or(ever_now_plugin_moderation_ai::MODEL)
            .to_owned(),
        provider: None,
        policy_version: state
            .policy_version
            .clone()
            .unwrap_or_else(|| NO_POLICY.to_owned()),
        latency_ms: None,
    };
    (screened.verdict, meta)
}

fn screen_request(submission: &NewSubmission) -> ScreenRequest {
    ScreenRequest::new(
        submission.surface,
        submission.subject_kind.clone(),
        submission.subject_id.clone(),
        submission.content.clone(),
    )
}

/// Records a decision **inside the caller's transaction** and applies its outbox effects.
///
/// A replay writes nothing: the record already exists, and minting a second submission for bytes a
/// human already ruled on would put a duplicate in the queue every time somebody pressed save. What
/// it does do is withdraw the version it replaces ([`withdraw_replaced`]).
///
/// # Errors
/// `503` on a storage failure, or when the effects cannot be applied — and the caller's transaction
/// must then roll back, so a hold that could not be recorded never becomes a silent publish.
pub async fn record(
    state: &AppState,
    tx: &mut PgConnection,
    submission: &NewSubmission,
    decision: &Decision,
    now: OffsetDateTime,
) -> Result<Option<store::Recorded>, (StatusCode, String)> {
    if decision.is_replay() {
        withdraw_replaced(tx, submission, decision, now).await?;
        return Ok(None);
    }
    let recorded = store::record(&mut *tx, submission, &decision.verdict, &decision.meta, now)
        .await
        .map_err(|error| (StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?;
    ever_now_plugin_host::apply(
        &mut *tx,
        ever_now_plugin_moderation_ai::MANIFEST.id,
        ever_now_plugin_moderation_ai::MANIFEST.capabilities,
        &state.money_scope,
        &recorded.effects,
    )
    .await
    .map_err(|error| (StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?;
    Ok(Some(recorded))
}

/// Withdraws the version a replay of a person's decision leaves behind, and says how many there were.
///
/// A new version supersedes the one waiting, and a replay files none: a submitter who goes back to
/// words a person already decided would leave the newer words open, to be published over them. Words
/// that are themselves what is waiting stay.
///
/// # Errors
/// As [`withdraw`].
pub async fn withdraw_replaced(
    tx: &mut PgConnection,
    submission: &NewSubmission,
    decision: &Decision,
    now: OffsetDateTime,
) -> Result<usize, (StatusCode, String)> {
    if decision.waiting || !decision.is_replay() {
        return Ok(0);
    }
    withdraw(tx, submission.surface, &submission.subject_id, now).await
}

/// Withdraws whatever is still open for a surface+subject, **inside the caller's transaction**.
///
/// A submitter who clears a field they had filed is withdrawing it, and a withdrawal has to
/// leave the queue: a held revision stays decidable until something supersedes it, and only a
/// NEW version ever did. Without this, clearing a held bio left the held bytes sitting in the
/// queue, and a later approval republished the content its own author had deleted.
///
/// # Errors
/// `503` on a storage failure, so the caller's transaction rolls back rather than committing a
/// deletion whose withdrawal was lost.
pub async fn withdraw(
    tx: &mut PgConnection,
    surface: Surface,
    subject_id: &str,
    now: OffsetDateTime,
) -> Result<usize, (StatusCode, String)> {
    store::withdraw_open(&mut *tx, surface, subject_id, now)
        .await
        .map_err(|error| (StatusCode::SERVICE_UNAVAILABLE, error.to_string()))
}

/// The refusal a submitter reads when their content is held.
///
/// Coarse and non-oracular, per spec 019 US3 AC4 and FR-026: no category codes, no model rationale,
/// no queue position. A held seller learns that a person will look at it, and nothing that would let
/// them iterate against the classifier.
#[must_use]
pub fn held_message(surface: Surface) -> String {
    let what = match surface {
        Surface::ProfileDisplayName => "That display name",
        Surface::ProfileBio => "That bio",
        Surface::ProfileTagline => "That tagline",
        Surface::ProfileIntake => "That line about what a buyer needs to bring",
        Surface::Handle => "That handle",
        Surface::TagName => "That tag",
        Surface::ExternalLink => "That link",
        Surface::FeedbackText => "That feedback",
        Surface::TeamMember => "That team member",
        Surface::ProfileModelInfo => "That model line",
        Surface::ProfileSkills => "That list of skills",
        Surface::ProfileExperienceSummary => "That experience summary",
        Surface::ProfileTrackRecord => "That track record",
    };
    // A held handle is not claimed (`crate::auth::claim`), and nothing tells the person when it has
    // been approved, so the message says what is left for them to do.
    let next = match surface {
        Surface::Handle => " It is not yours yet: once it is approved, claim it again here.",
        _ => "",
    };
    format!(
        "{what} is waiting on a review before it goes public. We look at everything that does not \
         clear the automatic screen, and the manifestly serious cases within 24 hours.{next}"
    )
}

/// GET `/v1/policy/prohibited` — the published prohibited-category list, as the model is given it.
///
/// # Why this route exists
///
/// `ever_now_moderation_api::Category` names every category *for the AUP section that defines it*,
/// and its own docstring says why: **"a verdict must be traceable to published policy rather than
/// to a model's free text, both because a person is entitled to know which rule they broke and
/// because a category the policy does not contain is a category we cannot defend."**
///
/// This route is what makes that traceability real: without it the section numbers and the prose
/// would live only in a Rust enum that builds a prompt — and a refused seller would be told they
/// broke rule 3.5 and could not read rule 3.5.
///
/// # Why the page reads it rather than restating it
///
/// `/aup` renders its prohibited sections from this answer. The alternative — typing the same
/// fourteen lines into a `.tsx` file — is two copies of a policy that a moderation decision cites
/// by number, and the first edit to either makes a stored verdict point at text that no longer
/// says what it said. One list, rendered twice.
///
/// Public and credential-free, like the boards: this is the rulebook, and a rulebook nobody can
/// read without signing in is not published.
pub async fn prohibited_categories() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "categories": ever_now_moderation_api::Category::ALL
            .iter()
            .map(|category| serde_json::json!({
                "section": category.as_str(),
                "describes": category.describes(),
            }))
            .collect::<Vec<_>>(),
    }))
}

#[cfg(test)]
mod tests {
    use super::{NO_POLICY, held_message};
    use ever_now_moderation_api::Surface;

    /// The refusal must not leak the classifier's reasoning back to the person being classified —
    /// that is how somebody iterates a bio past a screen.
    #[test]
    fn the_held_message_names_no_category_and_no_model() {
        for surface in Surface::ALL {
            let message = held_message(surface);
            assert!(message.contains("waiting on a review"));
            for leak in [
                "3.1",
                "3.5",
                "gpt",
                "luna",
                "unsure",
                "unavailable",
                "openrouter",
            ] {
                assert!(
                    !message.to_lowercase().contains(leak),
                    "`{leak}` leaked into the held message for {}",
                    surface.as_str()
                );
            }
        }
        // The control: the message is not empty, so the absence assertions above are about what it
        // says rather than about a function that returns nothing.
        assert!(held_message(Surface::ProfileBio).len() > 40);
    }

    #[test]
    fn an_unscreened_row_is_versioned_as_such_rather_than_left_blank() {
        assert_eq!(NO_POLICY, "(unconfigured)");
        assert!(!NO_POLICY.is_empty());
    }
}

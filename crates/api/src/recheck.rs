// SPDX-License-Identifier: Apache-2.0
//! Asks the screen again about text it could not judge (D85 §3).
//!
//! An outage of the model holds everything filed while it lasts, and until now nothing looked at
//! those holds again but a person, or a submitter who sent the same bytes once more. They were never
//! judged, so once the model answers it can judge them, one at a time and at the normal rate (D85
//! §4). What it may do with the answer is unchanged: only a pass publishes, and a fail or an unsure
//! stays with a person, under the verdict it now has.
//!
//! # What is never asked again
//!
//! Text a model has judged, in this submission or an earlier one of the same bytes: asking until it
//! says something else is how a held line gets past a screen ([`crate::moderation::decide_once`]).
//! Nor text a person refused the same owner elsewhere.
//!
//! # Several processes
//!
//! Each API process runs this loop, so two can ask about one text at once. The first to lock the
//! submission writes its answer, and the other finds it judged and drops its own.

use std::time::Duration;

use axum::http::StatusCode;
use ever_now_core::EverNowError;
use ever_now_moderation_api::FailureClass;
use ever_now_plugin_moderation_ai::store::{self, NewSubmission, PendingVersion, UnjudgedHold};
use sqlx::{Acquire as _, PgConnection};
use time::OffsetDateTime;
use tokio_util::sync::CancellationToken;

use crate::AppState;

/// The review's `decided_by` when the screen cleared the text itself.
pub const ACTOR: &str = "automatic-screen";

/// The review's reason, for the person who reads the record later.
const NOTE: &str = "The automatic check could not answer when this was filed. It answered on a \
                    later try, and the text passed.";

/// What asking again came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rechecked {
    /// The text passed. `published` is false for a handle, which its submitter claims again.
    Cleared {
        /// Whether it is live now.
        published: bool,
    },
    /// The screen judged it, and it waits for a person under that verdict: it did not pass, or it
    /// passed and has nowhere to go any more.
    HeldForAPerson,
    /// The screen still cannot answer. Nothing changed.
    StillNoAnswer(FailureClass),
    /// While the screen was being asked, the text was replaced, decided or judged elsewhere.
    Overtaken,
}

/// Asks the screen about one unjudged hold, and acts on the answer.
///
/// # Errors
/// `503` on a storage failure, and whatever publishing the text refuses. Nothing is written then:
/// the hold stays unjudged and is asked about again.
pub async fn recheck(
    state: &AppState,
    hold: &UnjudgedHold,
) -> Result<Rechecked, (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Err(unavailable("no database"));
    };
    let (verdict, meta) = crate::moderation::ask(state, &hold.submission).await;
    if let Some(class) = verdict.failure_class() {
        return Ok(Rechecked::StillNoAnswer(class));
    }

    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(unavailable)?;
    let mut tx = conn.begin().await.map_err(unavailable)?;
    let pending = match store::take_for_decision(&mut tx, &hold.submission_id).await {
        Ok(pending) => pending,
        Err(EverNowError::Conflict(_)) => return Ok(Rechecked::Overtaken),
        Err(error) => return Err(unavailable(error)),
    };
    if refused_meanwhile(&mut tx, &hold.submission).await? {
        return Ok(Rechecked::Overtaken);
    }
    let judged = store::judge(&mut tx, &pending, &verdict, &meta, now)
        .await
        .map_err(unavailable)?;
    let Some(effects) = judged else {
        return Ok(Rechecked::Overtaken);
    };
    ever_now_plugin_host::apply(
        &mut tx,
        ever_now_plugin_moderation_ai::MANIFEST.id,
        ever_now_plugin_moderation_ai::MANIFEST.capabilities,
        &state.money_scope,
        &effects,
    )
    .await
    .map_err(unavailable)?;

    let outcome = if verdict.publishes() {
        clear(&mut tx, &pending, now).await?
    } else {
        Rechecked::HeldForAPerson
    };
    tx.commit().await.map_err(unavailable)?;
    Ok(outcome)
}

/// Whether a person refused these words to this owner while the screen was being asked.
async fn refused_meanwhile(
    tx: &mut PgConnection,
    submission: &NewSubmission,
) -> Result<bool, (StatusCode, String)> {
    let prior = store::prior_decision(
        tx,
        submission.surface,
        &submission.subject_id,
        submission.subject_owner.as_deref(),
        &submission.content,
    )
    .await
    .map_err(unavailable)?;
    Ok(prior.is_some_and(|prior| !prior.publishes()))
}

/// Publishes a text that passed. One that has nowhere to go any more, a page that is gone for
/// instance, is left to a person: asked about again, it would pass and fail here for ever.
async fn clear(
    tx: &mut PgConnection,
    pending: &PendingVersion,
    now: OffsetDateTime,
) -> Result<Rechecked, (StatusCode, String)> {
    let mut attempt = tx.begin().await.map_err(unavailable)?;
    let published = match crate::staff_moderation::publish_cleared(&mut attempt, pending, now).await
    {
        Ok(published) => published,
        Err((status, error)) if status.is_client_error() => {
            attempt.rollback().await.map_err(unavailable)?;
            tracing::warn!(
                target: "ever_now.moderation",
                submission_id = pending.submission_id.as_str(),
                %error,
                "a held text passed and could not be published"
            );
            return Ok(Rechecked::HeldForAPerson);
        }
        Err(error) => return Err(error),
    };
    store::settle_cleared(
        &mut attempt,
        &pending.submission_id,
        published,
        ACTOR,
        NOTE,
        now,
    )
    .await
    .map_err(unavailable)?;
    attempt.commit().await.map_err(unavailable)?;
    Ok(Rechecked::Cleared { published })
}

fn unavailable(error: impl std::fmt::Display) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

/// What one turn of the loop met, as far as the wait before the next one is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turn {
    /// No unjudged text is waiting.
    Nothing,
    /// The screen answered, or the text was overtaken: go straight on to the next.
    Answered,
    /// The screen could not answer, or its answer could not be stored.
    NoAnswer,
}

/// How long to wait before the next question.
///
/// While the screen gives no answer the wait doubles, so a long outage costs a few dozen calls a
/// day and an account with a small daily allowance keeps it for the people who are waiting. The
/// longest wait is also how soon the queue starts clearing once the screen is back.
#[derive(Debug)]
struct Pace {
    after_no_answer: Duration,
}

impl Pace {
    /// Between two looks at a queue with nothing to ask about.
    const IDLE: Duration = Duration::from_mins(1);
    /// Between two questions while the screen answers.
    const NEXT: Duration = Duration::from_secs(2);
    /// After the first question without an answer.
    const FIRST: Duration = Duration::from_mins(2);
    /// The longest wait an outage reaches.
    const LONGEST: Duration = Duration::from_mins(30);

    const fn new() -> Self {
        Self {
            after_no_answer: Self::FIRST,
        }
    }

    fn wait_after(&mut self, turn: Turn) -> Duration {
        match turn {
            Turn::Nothing => {
                self.after_no_answer = Self::FIRST;
                Self::IDLE
            }
            Turn::Answered => {
                self.after_no_answer = Self::FIRST;
                Self::NEXT
            }
            Turn::NoAnswer => {
                let wait = self.after_no_answer;
                self.after_no_answer = (wait * 2).min(Self::LONGEST);
                wait
            }
        }
    }
}

/// Runs until cancelled. Started only by a process that has a database and a real screen.
pub async fn run(state: AppState, cancel: CancellationToken) {
    let mut pace = Pace::new();
    let mut last_asked = String::new();
    let mut wait = Pace::IDLE;
    loop {
        tokio::select! {
            () = cancel.cancelled() => return,
            () = tokio::time::sleep(wait) => {}
        }
        wait = pace.wait_after(turn(&state, &mut last_asked).await);
    }
}

async fn turn(state: &AppState, last_asked: &mut String) -> Turn {
    let hold = match next(state, last_asked).await {
        Ok(Some(hold)) => hold,
        Ok(None) => return Turn::Nothing,
        Err((_, error)) => {
            tracing::warn!(target: "ever_now.moderation", %error, "the unjudged holds could not be read");
            return Turn::NoAnswer;
        }
    };
    last_asked.clone_from(&hold.submission_id);
    let submission_id = hold.submission_id.as_str();
    match recheck(state, &hold).await {
        Ok(Rechecked::StillNoAnswer(class)) => {
            tracing::info!(
                target: "ever_now.moderation",
                submission_id,
                class = class.as_str(),
                "the screen still cannot answer about a held text"
            );
            Turn::NoAnswer
        }
        Ok(outcome) => {
            tracing::info!(
                target: "ever_now.moderation",
                submission_id,
                ?outcome,
                "a held text was screened again"
            );
            Turn::Answered
        }
        Err((_, error)) => {
            tracing::warn!(
                target: "ever_now.moderation",
                submission_id,
                %error,
                "a held text was screened again, but the answer could not be stored"
            );
            Turn::NoAnswer
        }
    }
}

async fn next(
    state: &AppState,
    last_asked: &str,
) -> Result<Option<UnjudgedHold>, (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Ok(None);
    };
    let mut conn = pool.acquire().await.map_err(unavailable)?;
    store::next_unjudged(&mut conn, last_asked)
        .await
        .map_err(unavailable)
}

#[cfg(test)]
mod tests {
    use super::{Pace, Turn};

    #[test]
    fn an_outage_is_asked_about_less_and_less_up_to_the_longest_wait() {
        let mut pace = Pace::new();
        let waits: Vec<u64> = (0..6)
            .map(|_| pace.wait_after(Turn::NoAnswer).as_secs() / 60)
            .collect();
        assert_eq!(waits, [2, 4, 8, 16, 30, 30]);
    }

    #[test]
    fn an_answer_ends_the_outage_and_the_queue_clears_at_the_normal_rate() {
        let mut pace = Pace::new();
        for _ in 0..6 {
            pace.wait_after(Turn::NoAnswer);
        }
        assert_eq!(pace.wait_after(Turn::Answered), Pace::NEXT);
        assert_eq!(pace.wait_after(Turn::NoAnswer), Pace::FIRST);
    }

    #[test]
    fn an_empty_queue_is_looked_at_once_a_minute() {
        let mut pace = Pace::new();
        pace.wait_after(Turn::NoAnswer);
        assert_eq!(pace.wait_after(Turn::Nothing), Pace::IDLE);
        assert_eq!(pace.wait_after(Turn::NoAnswer), Pace::FIRST);
    }
}

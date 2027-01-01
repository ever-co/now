// SPDX-License-Identifier: Apache-2.0
//! The review desk: `GET`/`POST /v1/staff/moderation`, gated by `moderation.review` (D82, D85).
//!
//! Two routes and one rule. Every decision runs [`crate::staff::require_scope`], takes the pending
//! version **under a lock**, publishes or refuses, and spends its audit obligation **inside the same
//! transaction** — so the action and its record commit together or roll back together (spec 019 US7
//! AC4).
//!
//! # Approval publishes the submitted bytes, not the live row
//!
//! `p_moderation.submission` stores content by value, and
//! [`ever_now_plugin_moderation_ai::store::take_for_decision`] refuses anything that is no longer the
//! pending version. Together those close the case spec 019 US3 AC5 rules on: file bio A (held), file
//! bio B (A is now superseded), approve A — A is refused, because approving it would publish B's
//! bytes under A's decision.
//!
//! # Two surfaces approve into nothing, deliberately
//!
//! A handle and a tag name are **refused** at submission rather than held (see
//! `crate::auth::claim` and `crate::claims::place`), because a handle is an address and a tag board
//! is created by a payment. Approving one records the decision and unblocks a retry — the replay
//! path in `crate::moderation::decide` then publishes it without asking the model again. The
//! response says so rather than reporting a publication that did not happen.

use axum::{
    Json,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
};
use ever_now_auth::Scope;
use ever_now_moderation_api::Surface;
use ever_now_plugin_moderation_ai::store;
use serde::Deserialize;
use sqlx::{Acquire as _, PgConnection};
use time::OffsetDateTime;

use crate::{AppState, staff::require_scope};

fn service_unavailable<E: core::fmt::Display>(error: E) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

/// How much of the queue to render.
#[derive(Debug, Deserialize)]
pub struct QueueQuery {
    /// Rows to return; 50 by default, 200 at most.
    #[serde(default)]
    pub limit: Option<i64>,
}

fn rfc3339(at: OffsetDateTime) -> String {
    at.format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

/// GET `/v1/staff/moderation` — the held queue, in the deterministic order FR-023 requires.
///
/// The payload carries **`screen_last_answered_at`** beside the rows, and that is not decoration:
/// D85 §3's whole point is that *"a silent hold-everything is indistinguishable from a quiet day"*.
/// An empty queue with a screen that answered a minute ago and an empty queue with a screen that
/// last answered nine hours ago are different systems, and a desk that rendered them identically
/// would be the outage detector failing at the one job it has.
///
/// # Errors
/// `403` without `moderation.review`; `503` without a database.
pub async fn queue(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<QueueQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let authorised = require_scope(
        &state,
        &headers,
        Scope::ModerationReview,
        "moderation.queue",
        ("submission", "*"),
    )
    .await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    let now = OffsetDateTime::now_utc();

    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let rows = store::queue(&mut tx, limit)
        .await
        .map_err(service_unavailable)?;
    let (open, overdue) = store::open_counts(&mut tx, now)
        .await
        .map_err(service_unavailable)?;
    let last_answered = store::screen_last_answered_at(&mut tx)
        .await
        .map_err(service_unavailable)?;
    // Reading the queue is a scope-gated action and is audited like any other: FR-034 makes the
    // projection itself a privilege, so "who looked at the held content" is a fact worth keeping.
    authorised
        .audit(
            &mut tx,
            ("submission", "*"),
            serde_json::json!({ "returned": rows.len(), "open": open }),
        )
        .await?;
    tx.commit().await.map_err(service_unavailable)?;

    let rendered: Vec<serde_json::Value> = rows
        .iter()
        .map(|row| {
            serde_json::json!({
                "submission_id": row.submission_id,
                "surface": row.surface,
                "subject_kind": row.subject_kind,
                "subject_id": row.subject_id,
                "content": row.content,
                "verdict": row.verdict,
                "categories": row.categories,
                "failure_class": row.failure_class,
                "priority": row.priority,
                "tier": if row.priority == 0 { "24h" } else { "as soon as we can" },
                "due_at": rfc3339(row.due_at),
                "overdue": row.due_at < now,
                "created_at": rfc3339(row.created_at),
            })
        })
        .collect();

    Ok(Json(serde_json::json!({
        "rows": rendered,
        "open": open,
        "overdue": overdue,
        // D85 §3's dead-screen tell. `null` means the screen has never answered in this
        // deployment, which for a queue with rows in it means every one of them is an outage hold.
        "screen_last_answered_at": last_answered.map(rfc3339),
        "screening": state.screen.is_some(),
        "policy_version": state.policy_version,
    })))
}

/// A decision on one held submission.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionBody {
    /// Which submission.
    pub submission_id: String,
    /// `true` publishes it; `false` keeps it held with a reason.
    pub approve: bool,
    /// Required on a rejection. The submitter is shown it, and a refusal whose reason is a
    /// shrug is one they cannot act on or argue with.
    ///
    /// It cites no AUP section for an appeal, here or in the two strings below: the published
    /// policy has EIGHT sections and no ninth, and its enforcement section deliberately promises no
    /// appeal — a citation would point at nothing and promise what the product has not promised.
    /// Spec 019 FR-041 wants an appeal path, and building one is a product
    /// decision; until it is made, the honest statement is why the reason is required, not a
    /// reference to a right nobody published.
    #[serde(default)]
    pub reason: Option<String>,
}

/// POST `/v1/staff/moderation` — approve or reject one held submission.
///
/// # Errors
/// `403` without `moderation.review`; `404` for an unknown submission; `409` when it is no longer
/// the pending version; `422` for a rejection with no reason; `503` without a database.
pub async fn decide(
    State(state): State<AppState>,
    headers: HeaderMap,
    // Deferred, and then PEEKED rather than unwrapped — see `staff::change_scope` for the full
    // reasoning. The caller is judged first; the audit record still says what was attempted.
    body: crate::auth::DeferredJson<DecisionBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let claimed = body.as_ref().ok();
    let action = claimed.map_or("moderation.decide", |claim| {
        if claim.approve {
            "moderation.approve"
        } else {
            "moderation.reject"
        }
    });
    let authorised = require_scope(
        &state,
        &headers,
        Scope::ModerationReview,
        action,
        (
            "submission",
            claimed.map_or("-", |claim| claim.submission_id.as_str()),
        ),
    )
    .await?;
    let body = crate::auth::body_after_authority(body)?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let now = OffsetDateTime::now_utc();
    let actor = authorised.account().id.clone();

    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;

    let pending = match store::take_for_decision(&mut tx, &body.submission_id).await {
        Ok(pending) => pending,
        Err(error) => {
            // Nothing happened, so no `allowed` row is owed. The obligation is abandoned out loud
            // rather than dropped, which is the difference between a business refusal and a route
            // that forgot.
            authorised.abandon("the submission is not decidable");
            let status = match error {
                ever_now_core::EverNowError::NotFound(_) => StatusCode::NOT_FOUND,
                ever_now_core::EverNowError::Conflict(_) => StatusCode::CONFLICT,
                _ => StatusCode::SERVICE_UNAVAILABLE,
            };
            return Err((status, error.to_string()));
        }
    };

    if !body.approve
        && body
            .reason
            .as_deref()
            .is_none_or(|reason| reason.trim().is_empty())
    {
        authorised.abandon("a rejection needs a reason");
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "a rejection must carry a reason. The submitter is shown it, and a refusal they \n             cannot act on is one they will simply retry"
                .to_owned(),
        ));
    }

    let published = if body.approve {
        publish(&mut tx, &pending, now).await?
    } else {
        Published::No
    };

    store::settle(
        &mut tx,
        &body.submission_id,
        body.approve,
        &actor,
        body.reason.as_deref(),
        now,
    )
    .await
    .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;

    authorised
        .audit(
            &mut tx,
            ("submission", &body.submission_id),
            serde_json::json!({
                "approve": body.approve,
                "surface": pending.surface.as_str(),
                "subject_kind": pending.subject_kind,
                "subject_id": pending.subject_id,
                // The reason, but never the content: `staff_audit` is read far more widely than the
                // queue, and held content is content nobody has cleared for publication.
                "reason": body.reason,
                "published": matches!(published, Published::Yes),
            }),
        )
        .await?;
    tx.commit().await.map_err(service_unavailable)?;

    Ok(Json(serde_json::json!({
        "ok": true,
        "submission_id": body.submission_id,
        "approved": body.approve,
        "published": matches!(published, Published::Yes),
        "notice": match (body.approve, published) {
            (false, _) => "Kept held. The submitter is shown the reason you gave.",
            (true, Published::Yes) => "Published. It is live on every public surface now.",
            (true, Published::No) => {
                "Approved. A handle and a tag board are created by their submitter, so this does \
                 not publish anything by itself. The next attempt at these exact characters goes \
                 through without another screening call."
            }
        },
    })))
}

/// Who is on record for an approval a staff command makes (`import-roster --staff-approve`,
/// `rename-seller --staff-approve`), and, for the import, which file it approved from.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ImportApproval<'a> {
    /// The review's `decided_by`: the command, by name.
    pub actor: &'a str,
    /// The operator's `--approved-by`: who approved and why. The review's reason.
    pub note: &'a str,
    /// The workspace whose audit log carries the row.
    pub workspace_id: &'a str,
    /// The roster's name and the SHA-256 of the roster file the run was given; `None` for a
    /// command that approves no file.
    pub roster: Option<(&'a str, &'a str)>,
}

/// Whether a staff command may approve this open review with `--staff-approve`: the allow-list
/// both commands use, so a flag can only ever decide what nobody has judged.
///
/// Exactly two verdicts: `unavailable` (the screen could not answer: a timeout, a transport or
/// gateway error, an unconfigured gateway, and a gateway that refused the call, such as for
/// billing) and an `unsure` that names NO category (the model declined to say). Everything else is
/// a judgement about the content and stays with a person in the console: a `fail`, an `unsure`
/// that names a category, and any bytes the screen ever answered `fail` for, even when a later
/// submission made during an outage superseded that one.
pub(crate) fn approvable_by_command(item: &store::OpenItem) -> bool {
    let unjudged =
        item.verdict == "unavailable" || (item.verdict == "unsure" && item.categories.is_empty());
    unjudged && !item.failed_before
}

/// One staff approval made by the roster import (`import-roster --staff-approve`, spec 045
/// FR-018): the decision this module's route makes, by the same three steps in the same
/// transaction — take the held version under its lock, publish it through the feature that owns
/// it ([`publish`]), stamp the decision — so an item the import approves is published exactly as
/// one a reviewer approved in the console, and the next attempt at the same bytes is answered by
/// the same replay.
///
/// What differs is who is on record, because it is the truth: `actor` (the import) is the review's
/// `decided_by`, `note` (the operator's `--approved-by`: who approved the roster and why) is its
/// reason, and the audit row is written to the WORKSPACE's log with the console row's own action
/// and detail keys. `staff_audit` cannot hold it: its actor is an account, and a command line has
/// none.
///
/// Returns whether the approval put something live (a handle's does not: its account is created
/// by the import's next attempt).
///
/// # Errors
/// `404` / `409` when the submission is unknown or no longer the pending version; whatever
/// [`publish`] refuses; `503` on a storage failure. The caller's transaction must roll back.
pub(crate) async fn approve_for_import(
    tx: &mut PgConnection,
    submission_id: &str,
    by: &ImportApproval<'_>,
    now: OffsetDateTime,
) -> Result<bool, (StatusCode, String)> {
    let ImportApproval {
        actor,
        note,
        workspace_id,
        roster,
    } = *by;
    let pending = store::take_for_decision(&mut *tx, submission_id)
        .await
        .map_err(|error| {
            let status = match error {
                ever_now_core::EverNowError::NotFound(_) => StatusCode::NOT_FOUND,
                ever_now_core::EverNowError::Conflict(_) => StatusCode::CONFLICT,
                _ => StatusCode::SERVICE_UNAVAILABLE,
            };
            (status, error.to_string())
        })?;
    let published = matches!(publish(&mut *tx, &pending, now).await?, Published::Yes);
    store::settle(&mut *tx, submission_id, true, actor, Some(note), now)
        .await
        .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;
    ever_now_auth::workspace::audit(
        &mut *tx,
        workspace_id,
        ever_now_auth::workspace::ActorKind::Staff,
        actor,
        "moderation.approve",
        Some(submission_id),
        &serde_json::json!({
            "approve": true,
            "surface": pending.surface.as_str(),
            "subject_kind": pending.subject_kind,
            "subject_id": pending.subject_id,
            // The note, never the content — the rule the console's own audit row keeps.
            "reason": note,
            "published": published,
            // Which file staff read: the roster's name and the SHA-256 of the exact bytes the
            // run was given. "Approved by" means approved AS WRITTEN THERE, and a decision that
            // could not be traced to a file could not be checked against one.
            "roster": roster.map(|(name, _)| name),
            "roster_sha256": roster.map(|(_, sha256)| sha256),
        }),
        now,
    )
    .await
    .map_err(service_unavailable)?;
    Ok(published)
}

/// Publishes a version the screen has cleared, through the same features a reviewer's approval
/// goes through ([`publish`]). Returns whether that put something live: a handle's does not, its
/// submitter claims it again.
pub(crate) async fn publish_cleared(
    tx: &mut PgConnection,
    pending: &store::PendingVersion,
    now: OffsetDateTime,
) -> Result<bool, (StatusCode, String)> {
    Ok(matches!(publish(tx, pending, now).await?, Published::Yes))
}

/// Whether an approval actually put something live.
#[derive(Debug, Clone, Copy)]
enum Published {
    Yes,
    No,
}

/// The `subject_kind` that marks a link submission as its DISPLAY TEXT rather than its
/// destination. Written by `crates/api/src/profiles.rs`; read here and nowhere else.
const LINK_LABEL_KIND: &str = "link.label";

/// Routes an approval to the feature that owns the content.
///
/// The `match` is exhaustive by construction — `Surface` is deliberately not `#[non_exhaustive]`,
/// so a new screened surface breaks this function rather than falling into a wildcard that quietly
/// publishes nothing.
async fn publish(
    tx: &mut PgConnection,
    pending: &store::PendingVersion,
    now: OffsetDateTime,
) -> Result<Published, (StatusCode, String)> {
    let unprocessable =
        |error: ever_now_core::EverNowError| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string());
    // A provider page's name (spec 046) is screened as a display name and is not a card's: it is
    // written to the workspace that holds the page, never to a profile row — an approval routed to
    // the card would create a seller's card at a handle that is not a seller.
    if pending.surface == Surface::ProfileDisplayName
        && pending.subject_kind == crate::providers::PAGE_NAME_SUBJECT
    {
        ever_now_auth::workspace::publish_page_name(tx, &pending.subject_id, &pending.content)
            .await
            .map_err(unprocessable)?;
        return Ok(Published::Yes);
    }
    match pending.surface {
        Surface::ProfileDisplayName => {
            ever_now_plugin_profiles::store::publish_display_name(
                &mut *tx,
                &pending.subject_id,
                &pending.content,
                now,
            )
            .await
            .map_err(unprocessable)?;
            Ok(Published::Yes)
        }
        Surface::ProfileBio => {
            ever_now_plugin_profiles::store::publish_bio(
                &mut *tx,
                &pending.subject_id,
                &pending.content,
                now,
            )
            .await
            .map_err(unprocessable)?;
            Ok(Published::Yes)
        }
        Surface::ProfileTagline => {
            ever_now_plugin_profiles::store::publish_tagline(
                &mut *tx,
                &pending.subject_id,
                &pending.content,
                now,
            )
            .await
            .map_err(unprocessable)?;
            Ok(Published::Yes)
        }
        Surface::ProfileIntake => {
            ever_now_plugin_profiles::store::publish_intake(
                &mut *tx,
                &pending.subject_id,
                &pending.content,
                now,
            )
            .await
            .map_err(unprocessable)?;
            Ok(Published::Yes)
        }
        Surface::ExternalLink => {
            // One surface, two parts. `subject_kind` says which: a link's DESTINATION is
            // published by clearing it, its LABEL by writing the approved bytes onto the row.
            // They are separate submissions on separate subjects because
            // `p_moderation.submission` allows one open version per (surface, subject_id) and a
            // held label must not supersede a held destination.
            let changed = if pending.subject_kind == LINK_LABEL_KIND {
                ever_now_plugin_profiles::store::publish_link_label(
                    &mut *tx,
                    ever_now_plugin_profiles::store::link_id_of_label_subject(&pending.subject_id),
                    &pending.content,
                )
                .await
                .map_err(unprocessable)?
            } else {
                ever_now_plugin_profiles::store::publish_link(&mut *tx, &pending.subject_id, now)
                    .await
                    .map_err(unprocessable)?
            };
            // A link the seller has since removed leaves no row to publish. That is not an error:
            // the decision is still worth recording, and reporting a publication that did not
            // happen would be worse than reporting none.
            Ok(if changed {
                Published::Yes
            } else {
                Published::No
            })
        }
        Surface::TeamMember => {
            // Published only when the member at that position still carries the approved words:
            // a list is rewritten wholesale, so the position may since hold somebody else.
            //
            // A storage failure is a 503, not a 422: the likeliest one is a deadlock with a save of
            // the same team (Postgres aborts one side), and a reviewer told the approval was
            // malformed would not know to simply retry it.
            let changed = ever_now_plugin_profiles::members::publish_member(
                &mut *tx,
                &pending.subject_id,
                &pending.content,
                now,
            )
            .await
            .map_err(|error| (StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?;
            Ok(if changed {
                Published::Yes
            } else {
                Published::No
            })
        }
        // Spec 031's four fields: the APPROVED bytes land on the live card — a held value was never
        // written, so the reader has been seeing the previous one all along. The skills list and
        // the track record arrive as the JSON they were screened as, which the store parses and
        // re-validates. A card that has since gone leaves nothing to write, reported as such.
        Surface::ProfileModelInfo
        | Surface::ProfileSkills
        | Surface::ProfileExperienceSummary
        | Surface::ProfileTrackRecord => publish_operated_field(tx, pending, now).await,
        // Nothing to publish: all three are created by their submitter, and the approval only
        // unblocks the retry (see the module docs).
        //
        // 🔑 FEEDBACK BELONGS HERE. Its routes, mounted in `crates/api/src/lib.rs`, file these
        // submissions. The shape is exactly `Handle`'s: the review was refused
        // before it was written, so there is no stored row to republish — what an approval does is
        // let the reviewer's next attempt through, which `decide` implements by replaying the
        // approved decision. A `501` here would leave a human unable to release a false positive
        // on the one surface where the text is written ABOUT somebody else.
        Surface::Handle | Surface::TagName | Surface::FeedbackText => Ok(Published::No),
    }
}

/// The approval of one of spec 031's screened fields, routed to the profiles store's writer for it.
///
/// Its own function because [`publish`] is the total match and would otherwise pass clippy's line
/// budget; the four arms share one shape and one error mapping.
async fn publish_operated_field(
    tx: &mut PgConnection,
    pending: &store::PendingVersion,
    now: OffsetDateTime,
) -> Result<Published, (StatusCode, String)> {
    use ever_now_plugin_profiles::operated;
    let (handle, content) = (pending.subject_id.as_str(), pending.content.as_str());
    let written = match pending.surface {
        Surface::ProfileModelInfo => {
            operated::publish_model_info(&mut *tx, handle, content, now).await
        }
        Surface::ProfileSkills => operated::publish_skills(&mut *tx, handle, content, now).await,
        Surface::ProfileExperienceSummary => {
            operated::publish_experience_summary(&mut *tx, handle, content, now).await
        }
        Surface::ProfileTrackRecord => {
            operated::publish_track_record(&mut *tx, handle, content, now).await
        }
        other => {
            return Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("{} is not one of the operated fields", other.as_str()),
            ));
        }
    };
    match written {
        Ok(true) => Ok(Published::Yes),
        Ok(false) => Ok(Published::No),
        Err(error @ ever_now_core::EverNowError::Invalid(_)) => {
            Err((StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))
        }
        Err(error) => Err((StatusCode::SERVICE_UNAVAILABLE, error.to_string())),
    }
}

/// GET `/v1/staff/moderation/{id}` — one submission: the content, the verdict, the rationale.
///
/// Readable in every state, not only `held`. A reviewer who arrives from a `staff_audit` row is
/// asking what was decided, and a detail page that 404'd on everything already settled would make
/// the audit trail unfollowable — which is the one thing the audit exists to be.
///
/// The read is a scope-gated action and is audited like any other (FR-034 makes the projection
/// itself a privilege): held content is content nobody has cleared for publication, so *who looked
/// at it* is a fact worth keeping.
///
/// # Errors
/// `403` without `moderation.review`; `404` for an unknown submission; `503` without a database.
pub async fn detail(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let authorised = require_scope(
        &state,
        &headers,
        Scope::ModerationReview,
        "moderation.read",
        ("submission", &id),
    )
    .await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;

    let row = match store::detail(&mut tx, &id).await {
        Ok(row) => row,
        Err(error) => {
            authorised.abandon("no such submission");
            return Err((StatusCode::NOT_FOUND, error.to_string()));
        }
    };
    authorised
        .audit(
            &mut tx,
            ("submission", &id),
            // The state, never the content: `staff_audit` is read far more widely than this page.
            serde_json::json!({ "state": row.state, "surface": row.surface }),
        )
        .await?;
    tx.commit().await.map_err(service_unavailable)?;

    Ok(Json(serde_json::json!({
        "submission_id": row.submission_id,
        "surface": row.surface,
        "subject_kind": row.subject_kind,
        "subject_id": row.subject_id,
        "content": row.content,
        "state": row.state,
        "created_at": rfc3339(row.created_at),
        "settled_at": row.settled_at.map(rfc3339),
        "screen": {
            "verdict": row.verdict,
            "categories": row.categories,
            "failure_class": row.failure_class,
            // What ACTUALLY answered, which is not necessarily what was asked for — recording the
            // requested slug would make an unexpected route invisible.
            "model": row.model,
            "provider": row.provider,
            "policy_version": row.policy_version,
            "latency_ms": row.latency_ms,
            "at": rfc3339(row.screened_at),
        },
        "review": row.review_state.as_ref().map(|review_state| serde_json::json!({
            "state": review_state,
            "priority": row.priority,
            "tier": if row.priority == Some(0) { "24h" } else { "as soon as we can" },
            "due_at": row.due_at.map(rfc3339),
            "overdue": row.due_at.is_some_and(|due| due < now) && review_state == "open",
            "decided_by": row.decided_by,
            "decided_at": row.decided_at.map(rfc3339),
            "reason": row.reason,
        })),
        // Whether a decision is still possible here. The desk draws Approve/Reject only when it is,
        // so a button that would answer 409 is never rendered.
        "decidable": row.state == "held",
    })))
}

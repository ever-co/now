// SPDX-License-Identifier: Apache-2.0
//! Usage reports: the hours a workspace's accounts worked, which pay out its pools (spec 039).
//!
//! # What a report is worth
//!
//! A workspace reports its own hours, and an accepted report pays it. Nothing here checks that the work
//! happened: what bounds a report is the pool the buyer already paid for, and what answers for it is
//! the buyer's right to say the time was not given.
//!
//! # A refusal writes nothing
//!
//! Every rule is judged before the first write, and the body's own shape before the database is asked
//! anything, so a caller repeats a corrected report under the same key.

use axum::{
    Json,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
};
use ever_now_auth::workspace::{self, Scope};
use ever_now_core::RequestFingerprint;
use ever_now_plugin_auction::pool::{self, By, Finality, Report, Share, Unit};
use serde::{Deserialize, Serialize};
use sqlx::Acquire as _;
use time::{Date, OffsetDateTime};

use super::readback::{READBACK_MAX, SinceQuery};
use super::{
    Caller, Refusal, Refused, Who, refuse, refuse_over_rate, resolve, service_unavailable,
};
use crate::AppState;

/// How many reports one workspace may send in a minute (FR-012): one a day per engagement is the
/// ordinary rate, and this is a fleet of thousands catching up after an outage.
const REPORTS_PER_MINUTE: i64 = 600;
/// The audit log's name for a report, which is also what the rate is counted by.
const REPORT_ACTION: &str = "usage.report";
/// The longest `work_summary`, in characters.
const SUMMARY_CHARS: usize = 200;
/// The longest reference a caller may send, in bytes.
const REFERENCE_BYTES: usize = 128;
/// The most entries one list may carry.
const MAX_ENTRIES: usize = 200;
/// The field-set version of a report's fingerprint.
const FINGERPRINT_VERSION: u16 = 1;

/// Minutes one instance worked.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstanceMinutes {
    /// The caller's own name for the instance.
    pub instance_ref: String,
    /// How many.
    pub minutes: i32,
}

/// Minutes one member worked: named by handle, or by position when they have no account here.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemberMinutes {
    /// The member's handle.
    #[serde(default)]
    pub member_handle: Option<String>,
    /// The member's position in the team.
    #[serde(default)]
    pub position: Option<String>,
    /// How many.
    pub minutes: i32,
}

/// Minutes drawn from one sale.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DrawnMinutes {
    /// The sale (`time.slot_won`'s `slot_id`).
    pub slot_id: String,
    /// How many.
    pub minutes: i32,
}

/// One engagement's billable minutes for one billing day (FR-007).
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsageReportBody {
    /// The caller's key: the same key with the same body returns the first answer and moves nothing.
    pub idempotency_key: String,
    /// The workspace, as the caller knows it: refused when the credential is another's.
    pub workspace_id: String,
    /// The engagement, in the caller's own words.
    pub engagement_ref: String,
    /// The account that worked.
    pub profile_handle: String,
    /// The day, `YYYY-MM-DD`.
    pub billing_day: String,
    /// The IANA time zone that day is counted in.
    pub billing_tz: String,
    /// `provisional` (kept, never paid) or `final`.
    pub status: String,
    /// 1 for the day's first final version, then one more for each correction.
    pub version: i32,
    /// The minutes of the version before this one; 0 for the first.
    pub previous_minutes: i32,
    /// The day's minutes now.
    pub minutes: i32,
    /// `instance_minutes`, `team_minutes`, `member_minutes` or `human_minutes`.
    pub unit: String,
    /// Which instances worked them.
    #[serde(default)]
    pub by_instance: Vec<InstanceMinutes>,
    /// Which members worked them.
    #[serde(default)]
    pub by_member: Vec<MemberMinutes>,
    /// Which sales they are drawn from.
    #[serde(default)]
    pub drawn_from: Vec<DrawnMinutes>,
    /// Those of them that were a trial's.
    #[serde(default)]
    pub trial_minutes: i32,
    /// Those no sale had room for: written down, never paid.
    #[serde(default)]
    pub overage_minutes: i32,
    /// A line about the work, for the buyer and the seller alone.
    #[serde(default)]
    pub work_summary: Option<String>,
}

fn invalid(sentence: &str) -> Refusal {
    refuse(StatusCode::UNPROCESSABLE_ENTITY, "invalid_report", sentence)
}

/// A reference the caller names something by: something, and not a document.
fn reference(name: &str, value: &str) -> Result<String, Refusal> {
    let value = value.trim();
    if value.is_empty() || value.len() > REFERENCE_BYTES {
        return Err(invalid(&format!(
            "`{name}` must be 1 to {REFERENCE_BYTES} bytes"
        )));
    }
    Ok(value.to_owned())
}

impl UsageReportBody {
    /// The report the auction plugin judges, or the first thing about the body that cannot be read.
    fn read(&self) -> Result<Report, Refusal> {
        let finality = match self.status.as_str() {
            "provisional" => Finality::Provisional,
            "final" => Finality::Final,
            other => {
                return Err(invalid(&format!(
                    "`status` is `provisional` or `final`, not `{other}`"
                )));
            }
        };
        let unit = Unit::parse(&self.unit).ok_or_else(|| {
            invalid(
                "`unit` is `instance_minutes`, `team_minutes`, `member_minutes` or `human_minutes`",
            )
        })?;
        let day = time::format_description::well_known::Iso8601::DATE;
        let billing_day = Date::parse(&self.billing_day, &day)
            .map_err(|_| invalid("`billing_day` is a date such as 2027-01-31"))?;
        let entries = [
            &self.by_instance.len(),
            &self.by_member.len(),
            &self.drawn_from.len(),
        ];
        if entries.into_iter().any(|entries| *entries > MAX_ENTRIES) {
            return Err(invalid(&format!(
                "a list of a report carries at most {MAX_ENTRIES} entries"
            )));
        }
        Ok(Report {
            idempotency_key: reference("idempotency_key", &self.idempotency_key)?,
            fingerprint: self.fingerprint(),
            engagement_ref: reference("engagement_ref", &self.engagement_ref)?,
            profile_handle: reference("profile_handle", &self.profile_handle)?,
            billing_day,
            billing_tz: reference("billing_tz", &self.billing_tz)?,
            finality,
            version: self.version,
            previous_minutes: self.previous_minutes,
            minutes: self.minutes,
            unit,
            by_instance: self.instances()?,
            by_member: self.members()?,
            drawn_from: self.draws()?,
            trial_minutes: self.trial_minutes,
            overage_minutes: self.overage_minutes,
            work_summary: self.summary()?,
        })
    }

    fn instances(&self) -> Result<Vec<Share>, Refusal> {
        self.by_instance
            .iter()
            .map(|entry| {
                Ok(Share {
                    by: By::Instance,
                    name: reference("instance_ref", &entry.instance_ref)?,
                    minutes: entry.minutes,
                })
            })
            .collect()
    }

    fn members(&self) -> Result<Vec<Share>, Refusal> {
        self.by_member
            .iter()
            .map(|entry| {
                let (by, name) = match (&entry.member_handle, &entry.position) {
                    (Some(handle), None) => (By::Member, reference("member_handle", handle)?),
                    (None, Some(position)) => (By::Position, reference("position", position)?),
                    _ => {
                        return Err(invalid(
                            "each member is named by `member_handle` or by `position`, and by one \
                             of them",
                        ));
                    }
                };
                Ok(Share {
                    by,
                    name,
                    minutes: entry.minutes,
                })
            })
            .collect()
    }

    fn draws(&self) -> Result<Vec<Share>, Refusal> {
        self.drawn_from
            .iter()
            .map(|entry| {
                Ok(Share {
                    by: By::Sale,
                    name: reference("slot_id", &entry.slot_id)?,
                    minutes: entry.minutes,
                })
            })
            .collect()
    }

    fn summary(&self) -> Result<Option<String>, Refusal> {
        let summary = self.work_summary.as_deref().map(str::trim);
        let summary = summary.filter(|summary| !summary.is_empty());
        if summary.is_some_and(|summary| summary.chars().count() > SUMMARY_CHARS) {
            return Err(invalid(&format!(
                "`work_summary` is at most {SUMMARY_CHARS} characters"
            )));
        }
        Ok(summary.map(str::to_owned))
    }

    /// What a replay is compared by: every field as it was sent.
    fn fingerprint(&self) -> String {
        let sent = serde_json::to_string(self).unwrap_or_default();
        RequestFingerprint::new("usage.report", FINGERPRINT_VERSION)
            .field(&sent)
            .finish()
    }
}

/// The status a rule of the plugin is refused with (FR-008 to FR-010).
fn status_of(code: &str) -> StatusCode {
    match code {
        "unknown_profile" | "unknown_slot" => StatusCode::NOT_FOUND,
        "version_conflict" | "idempotency_mismatch" => StatusCode::CONFLICT,
        _ => StatusCode::UNPROCESSABLE_ENTITY,
    }
}

/// POST `/v1/seller-workspace/usage-reports` — one engagement's minutes for one day, drawn from the
/// pools they were worked on. A final version pays out the difference to the version before it.
///
/// # Errors
/// As [`resolve`]; `403 missing_scope` without `usage.write`; `404` for an account or a sale that is
/// not the workspace's; `409 version_conflict` or `idempotency_mismatch`; `422` for a report that does
/// not add up or that a pool has no room for; `429` over the rate.
pub async fn report(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: crate::auth::DeferredJson<UsageReportBody>,
) -> Result<(StatusCode, Json<serde_json::Value>), Refused> {
    let caller = resolve(&state, &headers).await?;
    caller.require_write(Scope::UsageWrite)?;
    let body = crate::auth::body_after_authority(body)?;
    if body.workspace_id != caller.workspace.id {
        return Err(refuse(
            StatusCode::NOT_FOUND,
            "unknown_workspace",
            "`workspace_id` is not the workspace you are signed in to",
        )
        .into());
    }
    let report = body.read()?;
    let Some(db) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()).into());
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = db.acquire().await.map_err(service_unavailable)?;
    refuse_over_rate(
        &mut conn,
        &caller.workspace.id,
        Some(REPORT_ACTION),
        REPORTS_PER_MINUTE,
        now,
    )
    .await?;
    let handles = workspace::account_handles(&mut conn, &caller.workspace.id)
        .await
        .map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let recorded = ever_now_checkout::usage::accept(
        &mut tx,
        &state.money_scope,
        &caller.workspace.id,
        &handles,
        &report,
    )
    .await
    .map_err(service_unavailable)?
    .map_err(|refusal| refuse(status_of(refusal.code), refusal.code, &refusal.sentence))?;
    audit(&mut tx, &caller, &report, &recorded, now).await?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok((StatusCode::ACCEPTED, Json(recorded.acknowledgement)))
}

/// GET `/v1/seller-workspace/usage-reports?since=` — every accepted version of the workspace's reports
/// in the order they were accepted, a page at a time (FR-024). For a caller that reports, or one that
/// reads the money the reports move.
///
/// # Errors
/// As [`resolve`]; `403 missing_scope` for a credential with neither `usage.write` nor `payouts.read`.
pub async fn accepted(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<SinceQuery>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let caller = resolve(&state, &headers).await?;
    if let Who::Credential { name, scopes, .. } = &caller.who
        && !scopes.contains(&Scope::UsageWrite)
        && !scopes.contains(&Scope::PayoutsRead)
    {
        return Err(refuse(
            StatusCode::FORBIDDEN,
            "missing_scope",
            &format!(
                "the credential `{name}` holds neither `{}` nor `{}`. The workspace owner mints a \
                 credential with one of them in the console.",
                Scope::UsageWrite.token(),
                Scope::PayoutsRead.token()
            ),
        ));
    }
    let Some(db) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = db.acquire().await.map_err(service_unavailable)?;
    let limit = query.limit.unwrap_or(100).clamp(1, READBACK_MAX);
    let since = query.since.unwrap_or_default();
    let (ids, reports): (Vec<String>, Vec<serde_json::Value>) =
        pool::reports_since(&mut conn, &caller.workspace.id, &since, limit)
            .await
            .map_err(service_unavailable)?
            .into_iter()
            .unzip();
    Ok(Json(serde_json::json!({
        "usage_reports": reports,
        "next_since": ids.last(),
        "limit": limit,
    })))
}

/// Writes down what a report said, once: a replay said nothing new.
async fn audit(
    tx: &mut sqlx::PgConnection,
    caller: &Caller,
    report: &Report,
    recorded: &pool::Recorded,
    now: OffsetDateTime,
) -> Result<(), Refused> {
    if recorded.replayed {
        return Ok(());
    }
    workspace::audit(
        tx,
        &caller.workspace.id,
        caller.actor_kind(),
        caller.actor_id(),
        REPORT_ACTION,
        recorded.acknowledgement["report_id"].as_str(),
        &serde_json::json!({
            "seller": report.profile_handle,
            "engagement_ref": report.engagement_ref,
            "billing_day": report.billing_day.to_string(),
            "status": report.finality.token(),
            "version": report.version,
            "minutes": report.minutes,
            "source": caller.source(),
        }),
        now,
    )
    .await
    .map(drop)
    .map_err(|error| service_unavailable(error).into())
}

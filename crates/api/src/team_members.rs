// SPDX-License-Identifier: Apache-2.0
//! A team's member list on the profile save and on the public read (spec 030, D116).
//!
//! The store half lives in the profiles plugin ([`ever_now_plugin_profiles::members`]); this is the
//! composition the plugin cannot do on its own: screening each member through the moderation
//! gateway, recording the verdicts inside the save's transaction, and deciding at read time whether
//! a member's handle links — which needs the core account tables the plugin does not own (T4).
//!
//! Every public surface reads one projection — `GET /v1/profiles/{handle}` — and MCP
//! `get_profile` is that same handler, so the member list cannot differ between them (FR-015).

use std::collections::HashSet;

use axum::http::StatusCode;
use ever_now_moderation_api::Surface;
use ever_now_plugin_moderation_ai::store::NewSubmission;
use ever_now_plugin_profiles::members::{self, MemberRate, MemberRow, NewMember};
use serde::Deserialize;
use time::OffsetDateTime;

use crate::AppState;
use crate::moderation::Decision;

/// The `subject_kind` a member's submission is filed under.
const SUBJECT_KIND: &str = "team_member";

/// One member as the editor (or the seller-workspace API) submits it.
///
/// `deny_unknown_fields` for the reason `ProfileBody` gives: a caller who sent a field this build
/// does not store is owed a refusal, not a silent drop.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemberBody {
    /// The member's own Ever Now handle, if any. Need not exist (FR-010).
    #[serde(default)]
    pub handle: Option<String>,
    /// The name shown on the team page.
    pub display_name: String,
    /// What they do on the team.
    #[serde(default)]
    pub role: Option<String>,
    /// `human` or `agent`.
    pub kind: String,
    /// For an agent: operated by a person (`true`) or automated (`false`).
    #[serde(default)]
    pub operated: Option<bool>,
    /// The person who answers for the team.
    #[serde(default)]
    pub is_lead: bool,
    /// The member's own hourly rate in minor units (spec 037 FR-019) — what "Billed per member"
    /// sums. Given with `currency`, or not at all.
    #[serde(default)]
    pub rate_minor: Option<i64>,
    /// The rate's ISO-4217 code — the team listing's currency (D72: nothing converts).
    #[serde(default)]
    pub currency: Option<String>,
}

/// The submitted list, trimmed and fail-closed (`published: false`) before anything screened it.
///
/// A handle is lowercased because a handle IS lowercase everywhere it is stored; an empty handle
/// or role is "none", the same rule every optional field on the card follows.
pub(crate) fn submitted(body: &[MemberBody]) -> Vec<NewMember> {
    let present = |value: Option<&String>| {
        value
            .map(|v| v.trim())
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
    };
    body.iter()
        .map(|member| NewMember {
            handle: present(member.handle.as_ref()).map(|h| h.to_lowercase()),
            display_name: member.display_name.trim().to_owned(),
            role: present(member.role.as_ref()),
            kind: member.kind.trim().to_owned(),
            operated: member.operated,
            is_lead: member.is_lead,
            published: false,
            rate: match (member.rate_minor, present(member.currency.as_ref())) {
                (Some(minor), Some(currency)) => Some(MemberRate {
                    minor,
                    currency: currency.to_uppercase(),
                }),
                _ => None,
            },
        })
        .collect()
}

/// A member's rate must come with its currency, and the currency must be the listing's when the
/// team lists time (spec 037 FR-019, FR-020; D72 §2: a rate is never converted). Judged on the
/// submitted body, before anything is written.
///
/// # Errors
/// `422` naming the first member whose rate cannot stand; `503` on storage failure.
pub(crate) async fn refuse_unusable_rates(
    conn: &mut sqlx::PgConnection,
    team: &str,
    body: Option<&[MemberBody]>,
) -> Result<(), (StatusCode, String)> {
    let Some(body) = body else {
        return Ok(());
    };
    let unprocessable = |message: String| (StatusCode::UNPROCESSABLE_ENTITY, message);
    let mut listing_currency: Option<Option<String>> = None;
    for member in body {
        let currency = member
            .currency
            .as_deref()
            .map(str::trim)
            .filter(|code| !code.is_empty());
        match (member.rate_minor, currency) {
            (None, None) => {}
            (Some(_), None) | (None, Some(_)) => {
                return Err(unprocessable(format!(
                    "{}'s rate needs both an amount and a currency, or neither",
                    member.display_name.trim()
                )));
            }
            (Some(minor), Some(code)) => {
                if minor <= 0 {
                    return Err(unprocessable(format!(
                        "{}'s rate must be a positive amount per hour",
                        member.display_name.trim()
                    )));
                }
                let code = ever_now_core::Currency::from_code(&code.to_uppercase())
                    .map_err(|error| unprocessable(error.to_string()))?
                    .code();
                if listing_currency.is_none() {
                    listing_currency = Some(
                        ever_now_plugin_auction::store::read_listing(&mut *conn, team)
                            .await
                            .map_err(|error| (StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?
                            .map(|listing| listing.floor.currency().code().to_owned()),
                    );
                }
                if let Some(Some(listed)) = &listing_currency
                    && listed != code
                {
                    return Err(unprocessable(format!(
                        "your listing is priced in {listed}, so a member's rate is in {listed} \
                         too. Nothing was changed"
                    )));
                }
            }
        }
    }
    Ok(())
}

/// The PUBLISHED members' rates of `team`, one entry per member and `None` for a member with no
/// rate — what a billing mode is judged against (spec 037 FR-020). Rates only: a member's kind is
/// not read, so it cannot become a reason (D50 §1).
///
/// # Errors
/// [`ever_now_core::EverNowError::Upstream`] on storage failure.
pub(crate) async fn member_rates(
    conn: &mut sqlx::PgConnection,
    team: &str,
) -> ever_now_core::Result<Vec<Option<ever_now_core::Money>>> {
    Ok(members::published_members(conn, team)
        .await?
        .iter()
        .map(|row| {
            row.rate.as_ref().and_then(|rate| {
                ever_now_core::Currency::from_code(&rate.currency)
                    .ok()
                    .map(|currency| ever_now_core::Money::from_minor(rate.minor, currency))
            })
        })
        .collect())
}

/// One member's screening verdict, kept until the transaction knows where the member landed.
pub(crate) struct MemberScreen {
    /// The member's index in the submitted list — its position once saved.
    index: usize,
    /// The bytes the verdict is about.
    text: String,
    /// What the screen said.
    decision: Decision,
}

/// Screens every submitted member whose words are not already live, marking each published or
/// held. Outside any transaction, like every other screening pass on the card.
///
/// A member whose name, role and handle match a member that is already PUBLISHED is not
/// re-screened (FR-013: "unchanged member text is not re-screened") — reordering a list or moving
/// the lead mark touches no screened bytes. Nor is a HELD member whose words are unchanged at the
/// same position: its open submission (`{team}:{position}`) still stands and is still the thing a
/// reviewer decides, so asking the model again would only spend a call to file a duplicate.
///
/// # Errors
/// Whatever the gateway call returns: an outage is an error, never a silent publish.
pub(crate) async fn screen(
    state: &AppState,
    conn: &mut sqlx::PgConnection,
    team: &str,
    submitted: &mut [NewMember],
    live: &[MemberRow],
) -> Result<Vec<MemberScreen>, (StatusCode, String)> {
    let mut screens = Vec::new();
    for (index, member) in submitted.iter_mut().enumerate() {
        let text = member.screened_text();
        if live
            .iter()
            .any(|row| row.is_published() && row.screened_text() == text)
        {
            member.published = true;
            continue;
        }
        if live.iter().any(|row| {
            !row.is_published()
                && usize::try_from(row.position).ok() == Some(index)
                && row.screened_text() == text
        }) {
            member.published = false;
            continue;
        }
        let submission = NewSubmission::new(
            Surface::TeamMember,
            SUBJECT_KIND,
            members::subject(team, position(index)?),
            &text,
        )
        .owned_by(team);
        let decision = crate::moderation::decide(state, conn, &submission).await?;
        member.published = decision.publishes();
        screens.push(MemberScreen {
            index,
            text,
            decision,
        });
    }
    Ok(screens)
}

fn position(index: usize) -> Result<i16, (StatusCode, String)> {
    i16::try_from(index).map_err(|_| {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            "too many members for a list position".to_owned(),
        )
    })
}

/// Applies a member pass inside the save's transaction: **withdrawals first, records second**, for
/// the reason `ScreenLog::settle` gives — a withdrawal run after the records would supersede the
/// revision this save just filed.
///
/// A held member whose position now holds different words (or nothing) has no submitter behind it
/// any more: the provider edited or removed it, and a reviewer must not publish it days later.
///
/// Returns how many held revisions were withdrawn, so a save that only withdrew is not a no-op.
///
/// # Errors
/// `503` on a storage failure, which must roll the whole save back.
pub(crate) async fn settle(
    state: &AppState,
    tx: &mut sqlx::PgConnection,
    team: &str,
    live: &[MemberRow],
    saved: &[MemberRow],
    screens: &[MemberScreen],
    now: OffsetDateTime,
) -> Result<usize, (StatusCode, String)> {
    let mut withdrew = 0;
    for row in live.iter().filter(|row| !row.is_published()) {
        let still_there = saved.iter().any(|kept| {
            kept.position == row.position && kept.screened_text() == row.screened_text()
        });
        if !still_there {
            withdrew += crate::moderation::withdraw(
                tx,
                Surface::TeamMember,
                &members::subject(team, row.position),
                now,
            )
            .await?;
        }
    }
    for screen in screens {
        let submission = NewSubmission::new(
            Surface::TeamMember,
            SUBJECT_KIND,
            members::subject(team, position(screen.index)?),
            screen.text.as_str(),
        )
        .owned_by(team);
        crate::moderation::record(state, tx, &submission, &screen.decision, now).await?;
    }
    Ok(withdrew)
}

/// Everything a profile save decides about the member list before its transaction opens.
///
/// `None` in `submitted` means the body did not mention members: the stored list is left alone,
/// exactly as an absent `concurrency` is. An editor that predates teams submits no `members`, and
/// a team saving its bio through it must not lose its list.
pub(crate) struct MemberPass {
    submitted: Option<Vec<NewMember>>,
    screens: Vec<MemberScreen>,
}

impl MemberPass {
    /// Validates and screens the submitted list against the RESOLVED kind (the stored declaration,
    /// not the body's), outside any transaction.
    ///
    /// # Errors
    /// `422` for a list that breaks the regime (members on a non-team included); `503` on storage
    /// or gateway failure.
    pub(crate) async fn prepare(
        state: &AppState,
        conn: &mut sqlx::PgConnection,
        team: &str,
        kind: &str,
        body: Option<&[MemberBody]>,
    ) -> Result<Self, (StatusCode, String)> {
        let Some(body) = body else {
            return Ok(Self {
                submitted: None,
                screens: Vec::new(),
            });
        };
        let mut list = submitted(body);
        members::validate_members(team, kind, &list)
            .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;
        let live = members::all_members(&mut *conn, team)
            .await
            .map_err(|error| (StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?;
        let screens = screen(state, conn, team, &mut list, &live).await?;
        Ok(Self {
            submitted: Some(list),
            screens,
        })
    }

    /// Writes the list and settles its verdicts inside the save's transaction. Answers whether
    /// this pass filed or withdrew anything — a save that did is never a no-op.
    ///
    /// # Errors
    /// `422` / `503` as the store and the moderation record return them.
    pub(crate) async fn apply(
        &self,
        state: &AppState,
        tx: &mut sqlx::PgConnection,
        team: &str,
        kind: &str,
        now: OffsetDateTime,
    ) -> Result<bool, (StatusCode, String)> {
        let Some(list) = self.submitted.as_deref() else {
            return Ok(false);
        };
        // Re-read INSIDE the transaction (the card row is already locked by `upsert_profile`): an
        // approval that landed between the screening pass and this write has published a member
        // this save would otherwise write back as held, and a held row another save wrote since
        // would escape the withdrawal below. Both directions fail closed without this; with it,
        // neither happens.
        let fresh = members::all_members(&mut *tx, team)
            .await
            .map_err(|error| (StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?;
        let list: Vec<NewMember> = list
            .iter()
            .map(|member| {
                let mut member = member.clone();
                if !member.published {
                    let text = member.screened_text();
                    member.published = fresh
                        .iter()
                        .any(|row| row.is_published() && row.screened_text() == text);
                }
                member
            })
            .collect();
        let saved = members::replace_members(&mut *tx, team, kind, &list, now)
            .await
            .map_err(|error| match error {
                ever_now_core::EverNowError::Invalid(_) => {
                    (StatusCode::UNPROCESSABLE_ENTITY, error.to_string())
                }
                other => (StatusCode::SERVICE_UNAVAILABLE, other.to_string()),
            })?;
        let withdrew = settle(state, tx, team, &fresh, &saved, &self.screens, now).await?;
        // A replayed human decision files nothing (`moderation::record`), so it is not a change:
        // the same rule `ScreenLog::filed` applies to a card's fields and links.
        Ok(withdrew > 0
            || self
                .screens
                .iter()
                .any(|screen| !screen.decision.is_replay()))
    }
}

/// The member handles that are, right now, a live seller page: claimed by an account that is
/// neither deactivated nor retired, and not a reserved word (FR-016).
///
/// One indexed read for the whole list. A handle nobody holds, a retired handle and a reserved
/// word all render inline — never a link to a `404` or a `410`.
async fn live_handles(
    conn: &mut sqlx::PgConnection,
    rows: &[MemberRow],
) -> ever_now_core::Result<HashSet<String>> {
    let handles: Vec<String> = rows
        .iter()
        .filter_map(|row| row.handle.clone())
        .filter(|handle| ever_now_core::is_claimable_handle(handle))
        .collect();
    if handles.is_empty() {
        return Ok(HashSet::new());
    }
    let live: Vec<String> = sqlx::query_scalar(
        "SELECT a.handle FROM account a
           LEFT JOIN handle_retirement r ON r.handle = a.handle
          WHERE a.handle = ANY($1) AND a.deactivated_at IS NULL AND r.handle IS NULL",
    )
    .bind(&handles)
    .fetch_all(&mut *conn)
    .await
    .map_err(|error| ever_now_core::EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    })?;
    Ok(live.into_iter().collect())
}

/// The member list as a card carries it, in stored order (FR-015). `owner` adds `held`, which a
/// public surface never carries — whether a stranger's member is awaiting review is not a
/// stranger's business, the same ruling the card applies to a held link.
///
/// # Errors
/// [`ever_now_core::EverNowError::Upstream`] when the account tables are unreachable.
pub(crate) async fn json(
    conn: &mut sqlx::PgConnection,
    rows: &[MemberRow],
    owner: bool,
) -> ever_now_core::Result<serde_json::Value> {
    let live = live_handles(conn, rows).await?;
    let list: Vec<serde_json::Value> = rows
        .iter()
        .map(|row| {
            let href = row
                .handle
                .as_ref()
                .filter(|handle| live.contains(*handle))
                .map(|handle| ever_now_core::profile_path(handle));
            let mut value = serde_json::json!({
                "handle": row.handle,
                "display_name": row.display_name,
                "kind": row.kind,
                "role": row.role,
                "is_lead": row.is_lead,
                "operated": row.operated,
                "href": href,
            });
            if owner {
                value["held"] = serde_json::json!(!row.is_published());
                // The member's own rate (spec 037 FR-019): the owner's to set and read. Public
                // surfaces show it only beside "Billed per member", which needs pool settlement.
                value["rate_minor"] = serde_json::json!(row.rate.as_ref().map(|rate| rate.minor));
                value["currency"] =
                    serde_json::json!(row.rate.as_ref().map(|rate| rate.currency.as_str()));
            }
            value
        })
        .collect();
    Ok(serde_json::Value::Array(list))
}

/// A team's PUBLISHED members as the board row card spells them (camelCase, like every key on that
/// card), or `None` for a card that is not a team's — `members: null` on the wire, because the row
/// card's contract names every key it carries.
///
/// # Errors
/// [`ever_now_core::EverNowError::Upstream`] on storage failure.
pub(crate) async fn row_card(
    conn: &mut sqlx::PgConnection,
    handle: &str,
    kind: &str,
) -> ever_now_core::Result<Option<Vec<serde_json::Value>>> {
    if kind != members::TEAM {
        return Ok(None);
    }
    let rows = members::published_members(&mut *conn, handle).await?;
    let live = live_handles(conn, &rows).await?;
    Ok(Some(
        rows.iter()
            .map(|row| {
                serde_json::json!({
                    "handle": row.handle,
                    "displayName": row.display_name,
                    "kind": row.kind,
                    "role": row.role,
                    "isLead": row.is_lead,
                    "operated": row.operated,
                    "href": row
                        .handle
                        .as_ref()
                        .filter(|handle| live.contains(*handle))
                        .map(|handle| ever_now_core::profile_path(handle)),
                })
            })
            .collect(),
    ))
}

/// Adds `members` to a card's JSON when, and only when, the card is a team's.
///
/// `public` picks the read: the published members for every public surface, every member (with
/// `held`) for the owner. A human or agent card carries no `members` key at all, on every surface
/// alike — present on one and absent from another would be the defect FR-015 names.
///
/// # Errors
/// [`ever_now_core::EverNowError::Upstream`] on storage failure.
pub(crate) async fn attach(
    conn: &mut sqlx::PgConnection,
    card: &mut serde_json::Value,
    handle: &str,
    kind: &str,
    public: bool,
) -> ever_now_core::Result<()> {
    if kind != members::TEAM {
        return Ok(());
    }
    let rows = if public {
        members::published_members(&mut *conn, handle).await?
    } else {
        members::all_members(&mut *conn, handle).await?
    };
    card["members"] = json(conn, &rows, !public).await?;
    Ok(())
}

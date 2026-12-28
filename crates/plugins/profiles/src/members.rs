// SPDX-License-Identifier: Apache-2.0
//! A team's member list (spec 030, D116).
//!
//! A team is a profile whose kind is `team`; this module is the one thing a team has that another
//! profile does not: an ordered list of the people and agents on it. It is stored BY VALUE —
//! a member's handle is a statement the provider makes, not a reference the database enforces
//! (D70, FR-010) — so a member who later changes owner, becomes a team, or is retired is simply
//! whatever lives at that handle when the page is read. Nothing cascades.
//!
//! Same contract as [`crate::store`]: every function takes the caller's `&mut PgConnection`, and
//! validation lives here, where every caller — the console's save and the seller workspace's —
//! must pass through it.
//!
//! # Publication
//!
//! Each member is screened on its own (`profile.team_member`, one subject per member) and a held
//! member is stored with `published_at = NULL`. The public read carries `published_at IS NOT NULL`
//! in its own SQL, for the reason [`crate::store::profile`] gives about links: the gate lives in
//! the one read every public surface uses, so a surface added next year inherits it unasked.

use std::collections::HashSet;

use ever_now_core::{EverNowError, Result};
use sqlx::{PgConnection, Row};
use time::OffsetDateTime;

use crate::store::{clean_text, upstream};

/// The kind a profile must have declared to carry a member list.
pub const TEAM: &str = "team";

/// The most members one team lists (OP-030-2's default). One constant for the store, the API's
/// refusal and the dashboard (FR-011), so the three cannot disagree about the number.
pub const MAX_MEMBERS: usize = 25;

/// What a member may be. A member is a person or an agent; a team inside a team is not a member
/// kind (a nested team is a member list nobody has asked for, and would make "Lead" ambiguous).
pub const MEMBER_KINDS: &[&str] = &["human", "agent"];

/// The cap on a member's name and on their role — the same 60 as a card's display name.
const MAX_MEMBER_TEXT: usize = 60;

/// A member as the editor submits it. `published` is decided by the screen and nothing else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewMember {
    /// The member's own Ever Now handle, if they have (or will have) one. Need not exist.
    pub handle: Option<String>,
    /// The name shown on the team page, ≤60 chars.
    pub display_name: String,
    /// What they do on the team ("Accountable lead", "Reviewer"), ≤60 chars.
    pub role: Option<String>,
    /// One of [`MEMBER_KINDS`].
    pub kind: String,
    /// For an agent: `true` operated by a person, `false` automated, `None` not stated. Always
    /// `None` for a person (FR-008). Stored and projected; Feature 031 renders it.
    pub operated: Option<bool>,
    /// The person who answers for the team (US3). At most one, and always a person.
    pub is_lead: bool,
    /// **Whether the screen cleared this member's text** (D85). `false` stores the row held.
    pub published: bool,
    /// The member's own hourly rate (spec 037 FR-019), or `None`. What "Billed per member" lists the
    /// team at, summed; never screened, because it is a number and not words.
    pub rate: Option<MemberRate>,
}

/// A member's own hourly rate: minor units in one currency (spec 037 FR-019, D72).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberRate {
    /// Minor units per hour, positive.
    pub minor: i64,
    /// The ISO-4217 code.
    pub currency: String,
}

/// A stored member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberRow {
    /// Where in the team's list — the submitted order, from 0.
    pub position: i16,
    /// The member's handle, by value.
    pub handle: Option<String>,
    /// The name shown on the team page.
    pub display_name: String,
    /// What they do on the team.
    pub role: Option<String>,
    /// `human` or `agent`.
    pub kind: String,
    /// The operated fact, agents only.
    pub operated: Option<bool>,
    /// Whether this is the team's lead.
    pub is_lead: bool,
    /// When the screen (or a reviewer) cleared this member. `None` is held.
    pub published_at: Option<OffsetDateTime>,
    /// The member's own hourly rate (spec 037 FR-019).
    pub rate: Option<MemberRate>,
}

impl MemberRow {
    /// Whether this member is on the public surfaces.
    #[must_use]
    pub const fn is_published(&self) -> bool {
        self.published_at.is_some()
    }

    /// The bytes this member was screened on — see [`screened_text`].
    #[must_use]
    pub fn screened_text(&self) -> String {
        screened_text(
            &self.display_name,
            self.role.as_deref(),
            self.handle.as_deref(),
        )
    }
}

impl NewMember {
    /// The bytes this member is screened on — see [`screened_text`].
    #[must_use]
    pub fn screened_text(&self) -> String {
        screened_text(
            &self.display_name,
            self.role.as_deref(),
            self.handle.as_deref(),
        )
    }
}

/// Everything a member puts on a public page in words, as ONE text: name, role and handle.
///
/// One text and one subject per member (FR-013), so one held member never holds another and a
/// held role cannot be published by approving the name. The handle is in it because it is
/// rendered too — a handle nobody has claimed was never screened at a claim, and it is still
/// printed on the page.
#[must_use]
pub fn screened_text(display_name: &str, role: Option<&str>, handle: Option<&str>) -> String {
    // Each part on its own labelled line, so no two different members can screen as the same
    // text: unlabelled, a role of "@x" and a handle of `x` both read the same, and approving the
    // words would publish whichever one was stored.
    let mut text = display_name.to_owned();
    if let Some(role) = role {
        text.push_str("\nrole: ");
        text.push_str(role);
    }
    if let Some(handle) = handle {
        text.push_str("\nhandle: @");
        text.push_str(handle);
    }
    text
}

/// The moderation subject for the member at `position` of `team` — `{team}:{position}` (FR-013).
#[must_use]
pub fn subject(team: &str, position: i16) -> String {
    format!("{team}:{position}")
}

/// The inverse of [`subject`]. `None` for a string no member subject could have produced.
#[must_use]
pub fn parse_subject(subject: &str) -> Option<(&str, i16)> {
    let (team, position) = subject.rsplit_once(':')?;
    Some((team, position.parse().ok()?))
}

/// Validates a submitted member list for the team at `team`, whose kind is `kind`.
///
/// `kind` is read here for the same reason the human concurrency ceiling reads it: a member list
/// is a factual claim — "these people are on it" — and only a team makes that claim. It decides
/// nothing about what may be sold (D50 §1); a human with a list is refused the LIST, never a slot.
///
/// # Errors
/// [`EverNowError::Invalid`] naming the first rule the list breaks, in words for the person typing.
pub fn validate_members(team: &str, kind: &str, members: &[NewMember]) -> Result<()> {
    if members.is_empty() {
        // Zero members is a team that has not listed anyone yet (the page says so), never a refusal.
        return Ok(());
    }
    if kind != TEAM {
        return Err(EverNowError::invalid(
            "only a team has members. Your profile is not a team, so leave the member list empty",
        ));
    }
    if members.len() > MAX_MEMBERS {
        return Err(EverNowError::invalid(format!(
            "a team lists at most {MAX_MEMBERS} members"
        )));
    }
    let mut seen: HashSet<&str> = HashSet::new();
    let mut leads = 0_usize;
    for member in members {
        if member.display_name.trim().is_empty() {
            return Err(EverNowError::invalid("each member needs a name"));
        }
        clean_text(&member.display_name, "a member's name", MAX_MEMBER_TEXT)?;
        if let Some(role) = member.role.as_deref() {
            clean_text(role, "a member's role", MAX_MEMBER_TEXT)?;
        }
        if !MEMBER_KINDS.contains(&member.kind.as_str()) {
            return Err(EverNowError::invalid(
                "a member is a `human` or an `agent`. A team is not listed inside another team",
            ));
        }
        if member.kind != "agent" && member.operated.is_some() {
            return Err(EverNowError::invalid(
                "operated says whether a person runs an agent, so it belongs on an agent member \
                 only. Leave it out for a person",
            ));
        }
        if let Some(rate) = &member.rate {
            if rate.minor <= 0 {
                return Err(EverNowError::invalid(
                    "a member's rate is a positive amount per hour",
                ));
            }
            if ever_now_core::Currency::from_code(&rate.currency).is_err() {
                return Err(EverNowError::invalid(format!(
                    "`{}` is not a currency this build prices in",
                    rate.currency
                )));
            }
        }
        if member.is_lead {
            if member.kind != "human" {
                return Err(EverNowError::invalid(
                    "the lead of a team is a person. Mark the person who answers for the team",
                ));
            }
            leads += 1;
        }
        if let Some(handle) = member.handle.as_deref() {
            if !ever_now_core::is_well_formed_handle(handle) {
                return Err(EverNowError::invalid(format!(
                    "`{handle}` is not a handle. A handle is 3 to 30 lowercase letters, digits or \
                     hyphens, starting with a letter"
                )));
            }
            if handle == team {
                return Err(EverNowError::invalid(
                    "a team cannot list itself as one of its members",
                ));
            }
            if !seen.insert(handle) {
                return Err(EverNowError::invalid(format!(
                    "`{handle}` is listed twice. Each member is one entry"
                )));
            }
        }
    }
    if leads > 1 {
        return Err(EverNowError::invalid(format!(
            "a team has one lead. Mark one member as lead, not {leads}"
        )));
    }
    Ok(())
}

fn member_from_row(row: &sqlx::postgres::PgRow) -> Result<MemberRow> {
    Ok(MemberRow {
        position: row.try_get("position").map_err(upstream)?,
        handle: row.try_get("member_handle").map_err(upstream)?,
        display_name: row.try_get("display_name").map_err(upstream)?,
        role: row.try_get("role").map_err(upstream)?,
        kind: row.try_get("member_kind").map_err(upstream)?,
        operated: row.try_get("operated").map_err(upstream)?,
        is_lead: row.try_get("is_lead").map_err(upstream)?,
        published_at: row.try_get("published_at").map_err(upstream)?,
        rate: match (
            row.try_get::<Option<i64>, _>("rate_minor")
                .map_err(upstream)?,
            row.try_get::<Option<String>, _>("currency")
                .map_err(upstream)?,
        ) {
            (Some(minor), Some(currency)) => Some(MemberRate { minor, currency }),
            _ => None,
        },
    })
}

// The two reads below differ ONLY in the publication gate, and the difference is in the query text
// on purpose — see the module doc. Choosing one is choosing who is reading.

/// 🔒 **The public read**: the team's PUBLISHED members, in list order.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn published_members(conn: &mut PgConnection, team: &str) -> Result<Vec<MemberRow>> {
    sqlx::query(
        "SELECT position, member_handle, display_name, role, member_kind, operated, is_lead,
                published_at, rate_minor, currency
         FROM p_profiles.team_member
         WHERE team_handle = $1 AND published_at IS NOT NULL ORDER BY position",
    )
    .bind(team)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?
    .iter()
    .map(member_from_row)
    .collect()
}

/// The **owner's** read: every member, held ones included, in list order.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn all_members(conn: &mut PgConnection, team: &str) -> Result<Vec<MemberRow>> {
    sqlx::query(
        "SELECT position, member_handle, display_name, role, member_kind, operated, is_lead,
                published_at, rate_minor, currency
         FROM p_profiles.team_member WHERE team_handle = $1 ORDER BY position",
    )
    .bind(team)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?
    .iter()
    .map(member_from_row)
    .collect()
}

/// Replaces the team's member list in submitted order, inside the caller's transaction (FR-009).
///
/// **Publication survives an edit that keeps a member's words**, for the reason
/// [`crate::store::replace_links`] gives about a link: a provider reordering the list has
/// resubmitted nothing, and re-holding a cleared member would take them off the page for a change
/// that touched no screened bytes. The caller decides `published`; this keeps the original moment
/// when it can and stamps `now` when it cannot.
///
/// The card's version moves, because the member list is part of the public card (018 US6.1).
///
/// # Errors
/// [`EverNowError::Invalid`] for a list that breaks the regime; [`EverNowError::Upstream`] on storage.
pub async fn replace_members(
    conn: &mut PgConnection,
    team: &str,
    kind: &str,
    members: &[NewMember],
    now: OffsetDateTime,
) -> Result<Vec<MemberRow>> {
    validate_members(team, kind, members)?;
    let mut previous = all_members(&mut *conn, team).await?;
    sqlx::query("DELETE FROM p_profiles.team_member WHERE team_handle = $1")
        .bind(team)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;

    let mut saved = Vec::with_capacity(members.len());
    for (index, member) in members.iter().enumerate() {
        let position = i16::try_from(index)
            .map_err(|_| EverNowError::invalid("too many members for a list position"))?;
        let text = member.screened_text();
        // At most one previous row per submitted member, so two identical entries cannot share
        // one preserved publication moment.
        let preserved = previous
            .iter()
            .position(|row| row.is_published() && row.screened_text() == text)
            .map(|at| previous.swap_remove(at));
        let row = MemberRow {
            position,
            handle: member.handle.clone(),
            display_name: member.display_name.clone(),
            role: member.role.clone(),
            kind: member.kind.clone(),
            operated: member.operated,
            is_lead: member.is_lead,
            rate: member.rate.clone(),
            published_at: member.published.then(|| {
                preserved
                    .as_ref()
                    .and_then(|p| p.published_at)
                    .unwrap_or(now)
            }),
        };
        sqlx::query(
            "INSERT INTO p_profiles.team_member
                 (team_handle, position, member_handle, display_name, role, member_kind, operated,
                  is_lead, published_at, rate_minor, currency)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
        )
        .bind(team)
        .bind(row.position)
        .bind(&row.handle)
        .bind(&row.display_name)
        .bind(&row.role)
        .bind(&row.kind)
        .bind(row.operated)
        .bind(row.is_lead)
        .bind(row.published_at)
        .bind(row.rate.as_ref().map(|rate| rate.minor))
        .bind(row.rate.as_ref().map(|rate| rate.currency.as_str()))
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
        saved.push(row);
    }
    sqlx::query(
        "UPDATE p_profiles.profile SET version = version + 1, updated_at = now()
         WHERE handle = $1",
    )
    .bind(team)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(saved)
}

/// Publishes one held member — the effect of a `moderation.review` approval (FR-013).
///
/// Publishes only when the member AT that position still carries the approved bytes. A list is
/// rewritten wholesale, so the row at `{team}:{position}` may since have become somebody else; a
/// reviewer who cleared "Ana — Reviewer" has said nothing about whoever is listed there now. The
/// version moves, because a member appearing changes the public card.
///
/// Returns whether a row changed.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn publish_member(
    conn: &mut PgConnection,
    subject_id: &str,
    content: &str,
    now: OffsetDateTime,
) -> Result<bool> {
    let Some((team, position)) = parse_subject(subject_id) else {
        return Ok(false);
    };
    let row = sqlx::query(
        "SELECT position, member_handle, display_name, role, member_kind, operated, is_lead,
                published_at, rate_minor, currency
         FROM p_profiles.team_member WHERE team_handle = $1 AND position = $2 FOR UPDATE",
    )
    .bind(team)
    .bind(position)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    let Some(row) = row.as_ref().map(member_from_row).transpose()? else {
        return Ok(false);
    };
    if row.is_published() || row.screened_text() != content {
        return Ok(false);
    }
    sqlx::query(
        "UPDATE p_profiles.team_member SET published_at = $3
         WHERE team_handle = $1 AND position = $2",
    )
    .bind(team)
    .bind(position)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    sqlx::query(
        "UPDATE p_profiles.profile SET version = version + 1, updated_at = now()
         WHERE handle = $1",
    )
    .bind(team)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(true)
}

/// Removes a team's whole member list — what a staff correction OUT of `team` does, inside its
/// transaction (spec 030 FR-005). Returns the positions that were HELD, so the caller can withdraw
/// their open submissions: a list that no longer exists has nothing a reviewer may publish, and a
/// correction back to `team` must not bring an old list back.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn clear(conn: &mut PgConnection, team: &str) -> Result<Vec<i16>> {
    let removed: Vec<(i16, bool)> = sqlx::query_as(
        "DELETE FROM p_profiles.team_member WHERE team_handle = $1
         RETURNING position, published_at IS NULL",
    )
    .bind(team)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(removed
        .into_iter()
        .filter_map(|(position, held)| held.then_some(position))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(name: &str, kind: &str) -> NewMember {
        NewMember {
            handle: None,
            display_name: name.to_owned(),
            role: None,
            kind: kind.to_owned(),
            operated: None,
            is_lead: false,
            published: false,
            rate: None,
        }
    }

    fn refusal(team: &str, kind: &str, members: &[NewMember]) -> String {
        validate_members(team, kind, members)
            .unwrap_err()
            .to_string()
    }

    #[test]
    fn a_team_may_list_people_and_agents_and_none_at_all() {
        assert!(validate_members("stack-smiths", TEAM, &[]).is_ok());
        let mut lead = member("Ana", "human");
        lead.is_lead = true;
        lead.handle = Some("ana-dev".to_owned());
        let mut bot = member("Reviewer bot", "agent");
        bot.operated = Some(false);
        bot.handle = Some("nobody-yet".to_owned());
        assert!(validate_members("stack-smiths", TEAM, &[lead, bot]).is_ok());
    }

    /// FR-012, with its control: the same list is fine on a team.
    #[test]
    fn only_a_team_has_members() {
        let list = [member("Ana", "human")];
        assert!(refusal("maya", "human", &list).contains("only a team has members"));
        assert!(refusal("bot", "agent", &list).contains("only a team has members"));
        assert!(validate_members("stack-smiths", TEAM, &list).is_ok());
        // An empty list is not a claim, so it is not refused on any kind.
        assert!(validate_members("maya", "human", &[]).is_ok());
    }

    #[test]
    fn the_lead_is_one_person() {
        let mut bot = member("Bot", "agent");
        bot.is_lead = true;
        assert!(refusal("t-one", TEAM, &[bot]).contains("the lead of a team is a person"));
        let mut a = member("Ana", "human");
        a.is_lead = true;
        let mut b = member("Ben", "human");
        b.is_lead = true;
        assert!(refusal("t-one", TEAM, &[a, b]).contains("one lead"));
    }

    #[test]
    fn handles_are_well_formed_distinct_and_not_the_team() {
        let mut bad = member("Ana", "human");
        bad.handle = Some("Ana Dev".to_owned());
        assert!(refusal("t-one", TEAM, &[bad]).contains("is not a handle"));
        let mut own = member("Us", "human");
        own.handle = Some("t-one".to_owned());
        assert!(refusal("t-one", TEAM, &[own]).contains("itself"));
        let mut a = member("Ana", "human");
        a.handle = Some("ana-dev".to_owned());
        let b = NewMember {
            display_name: "Ana again".to_owned(),
            ..a.clone()
        };
        assert!(refusal("t-one", TEAM, &[a, b]).contains("listed twice"));
    }

    #[test]
    fn the_cap_is_the_one_constant() {
        let list: Vec<_> = (0..=MAX_MEMBERS)
            .map(|i| member(&format!("Member {i}"), "human"))
            .collect();
        assert!(refusal("t-one", TEAM, &list).contains(&MAX_MEMBERS.to_string()));
        assert!(validate_members("t-one", TEAM, &list[..MAX_MEMBERS]).is_ok());
    }

    #[test]
    fn operated_is_an_agent_fact_and_a_member_is_never_a_team() {
        let mut person = member("Ana", "human");
        person.operated = Some(true);
        assert!(refusal("t-one", TEAM, &[person]).contains("agent member only"));
        assert!(refusal("t-one", TEAM, &[member("Sub", "team")]).contains("another team"));
        assert!(refusal("t-one", TEAM, &[member("  ", "human")]).contains("needs a name"));
    }

    #[test]
    fn subjects_round_trip() {
        assert_eq!(subject("stack-smiths", 3), "stack-smiths:3");
        assert_eq!(parse_subject("stack-smiths:3"), Some(("stack-smiths", 3)));
        assert_eq!(parse_subject("stack-smiths"), None);
        assert_eq!(parse_subject("stack-smiths:x"), None);
    }

    #[test]
    fn the_screened_text_carries_every_printed_word() {
        assert_eq!(screened_text("Ana", None, None), "Ana");
        assert_eq!(
            screened_text("Ana", Some("Lead"), Some("ana-dev")),
            "Ana\nrole: Lead\nhandle: @ana-dev"
        );
        // The ambiguity the labels exist to remove.
        assert_ne!(
            screened_text("Ana", Some("@x"), None),
            screened_text("Ana", None, Some("x"))
        );
    }
}

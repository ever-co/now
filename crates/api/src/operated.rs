// SPDX-License-Identifier: Apache-2.0
//! How an agent or a team is run, on the profile save and on every read (spec 031, D117).
//!
//! The store half — the nine facts, their validation, the badge derivation — lives in the profiles
//! plugin ([`ever_now_plugin_profiles::operated`], [`ever_now_plugin_profiles::badges`]). This is the
//! composition the plugin cannot do alone: screening four of the fields through the moderation
//! gateway inside the save's own pass, and adding Pro (the ledger's fact) to the badge set.
//!
//! # Who sees what
//!
//! | | public reads | owner reads |
//! |---|---|---|
//! | `badges` | ✓ (REST, MCP, board rows, row card, OG) | — |
//! | `operated_by` | ✓ (REST, MCP, board rows, row card) | ✓ |
//! | `model_info`, `autonomy`, `skills`, `experience_summary`, `track_record` | ✓ (REST, MCP) | ✓ |
//! | `managed_by`, `automated` | only as the badges they produce | ✓ |
//! | 🔒 `ever_ops_link`, `badges_hidden` | never | ✓ |
//!
//! `managed_by` and `automated` are carried publicly only through the badges, and that is a
//! decision rather than an omission: an owner who switched Automated off (OP-031-2) would see the
//! switch undone by a raw `automated: true` beside it.

use axum::http::StatusCode;
use ever_now_moderation_api::Surface;
use ever_now_plugin_profiles::{
    badges,
    operated::{self, Operated, Submitted},
    store::{LinkRow, ProfileRow},
};
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};

use crate::AppState;
use crate::profiles::{ProfileBody, ScreenLog};

/// `Some(None)` for an explicit JSON `null`, `None` for an absent key (with `#[serde(default)]`).
///
/// For the three fields that have no empty spelling — a mark, a link, a yes/no — `null` is how a
/// body says "clear it", and serde's own `Option` cannot tell that from "leave it alone".
///
/// # Errors
/// Whatever the inner value's deserialisation returns.
#[allow(
    clippy::option_option,
    reason = "the two layers are the point: absent, null and a value are three different requests"
)]
pub(crate) fn present<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// Everything a save decides about the nine facts before its transaction opens.
///
/// The resolution here is a PREVIEW, made against what was stored before the screening pass: it is
/// what refuses a bad body before any model call, and what the screen compares against. It is not
/// what gets written. The write resolves the body again, inside the transaction, against the facts
/// stored at that moment ([`operated::apply`]), so neither a reviewer's approval nor a second
/// writer landing while this save was out screening is undone by a stale copy.
pub(crate) struct OperatedPass {
    /// What was stored when the save began: the live value the screen judges a change against.
    stored: Operated,
    /// The body resolved over `stored` and validated — the preview.
    resolved: Operated,
    /// The body itself, field by field, which is what the transaction resolves again.
    submitted: Submitted,
}

impl OperatedPass {
    /// Reads what is stored, resolves the body over it and validates the result — before any model
    /// call, so a refusal the regime was always going to make does not first spend one.
    ///
    /// # Errors
    /// `422` naming the rule a field breaks (the Operated badge without its link included); `503`
    /// when the store is unreachable.
    pub(crate) async fn prepare(
        conn: &mut sqlx::PgConnection,
        body: &ProfileBody,
        handle: &str,
    ) -> Result<Self, (StatusCode, String)> {
        let stored = operated::read(conn, handle)
            .await
            .map_err(|error| (StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?
            .unwrap_or_default();
        let submitted = Submitted {
            managed_by: body.managed_by.clone(),
            ever_ops_link: body.ever_ops_link.clone(),
            automated: body.automated,
            model_info: body.model_info.clone(),
            autonomy: body.autonomy.clone(),
            skills: body.skills.clone(),
            experience_summary: body.experience_summary.clone(),
            track_record: body.track_record.clone(),
            badges_hidden: body.badges_hidden.clone(),
        };
        let resolved = operated::resolve(&stored, submitted.clone())
            .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;
        Ok(Self {
            stored,
            resolved,
            submitted,
        })
    }

    /// Screens each carried field on its own surface (FR-006), outside any transaction like every
    /// other screening pass on the card, and returns the submission the transaction should apply:
    /// the body as sent, except that a field the screen HELD is taken out of it.
    ///
    /// Taking it out is how "a held field is not written" survives the re-resolve inside the
    /// transaction: an absent field touches no column, so whatever is live there — the previous
    /// value, or one a reviewer approved a moment ago — stays. An ABSENT field is neither screened
    /// nor withdrawn: the body said nothing about it, so a revision waiting on review is left
    /// waiting (the rule an absent `members` list follows).
    ///
    /// The two lists go through the same rule as a line of text, as the canonical JSON they are
    /// screened as. Unchanged bytes are not re-screened — `screen_field` answers them from the live
    /// value — and a cleared list is not screened at all.
    ///
    /// # Errors
    /// Whatever the gateway call returns: an outage is an error here, never a silent publish.
    pub(crate) async fn screen(
        mut self,
        state: &AppState,
        conn: &mut sqlx::PgConnection,
        log: &mut ScreenLog,
        handle: &str,
    ) -> Result<Submitted, (StatusCode, String)> {
        // Whether the screen held `submitted`: anything other than the submitted bytes coming back
        // from `screen_field` is the live value, which is what a hold returns.
        let mut held = async |surface: Surface, submitted: Option<String>, live: Option<String>| {
            crate::profiles::screen_field(
                state,
                &mut *conn,
                log,
                surface,
                handle,
                submitted.as_deref(),
                live,
            )
            .await
            .map(|written| written != submitted)
        };
        if self.submitted.model_info.is_some()
            && held(
                Surface::ProfileModelInfo,
                self.resolved.model_info.clone(),
                self.stored.model_info.clone(),
            )
            .await?
        {
            self.submitted.model_info = None;
        }
        if self.submitted.experience_summary.is_some()
            && held(
                Surface::ProfileExperienceSummary,
                self.resolved.experience_summary.clone(),
                self.stored.experience_summary.clone(),
            )
            .await?
        {
            self.submitted.experience_summary = None;
        }
        if self.submitted.skills.is_some()
            && held(
                Surface::ProfileSkills,
                operated::skills_text(&self.resolved.skills),
                operated::skills_text(&self.stored.skills),
            )
            .await?
        {
            self.submitted.skills = None;
        }
        if self.submitted.track_record.is_some()
            && held(
                Surface::ProfileTrackRecord,
                operated::track_record_text(&self.resolved.track_record),
                operated::track_record_text(&self.stored.track_record),
            )
            .await?
        {
            self.submitted.track_record = None;
        }
        Ok(self.submitted)
    }
}

/// Applies the screened submission inside the save's transaction, after the card write that created
/// the row or locked it — so the facts it resolves against are the ones stored now, and no other
/// writer can move them before this commits.
///
/// # Errors
/// `422` for a result the regime refuses — including the Operated badge asked for while a
/// concurrent write removed its link; `503` on storage.
pub(crate) async fn write(
    tx: &mut sqlx::PgConnection,
    handle: &str,
    submitted: Submitted,
) -> Result<(), (StatusCode, String)> {
    operated::apply(tx, handle, submitted)
        .await
        .map(|_| ())
        .map_err(|error| match error {
            ever_now_core::EverNowError::Invalid(_) => {
                (StatusCode::UNPROCESSABLE_ENTITY, error.to_string())
            }
            other => (StatusCode::SERVICE_UNAVAILABLE, other.to_string()),
        })
}

/// The public facts the public card and the owner's reads carry (FR-013) — published bytes on both.
///
/// Read here, by the two reads that show them, rather than carried on every card row: the boards,
/// the rank claim, the earned pool and the OG card read that row and show none of this.
///
/// Keys are always present: `null` for an unwritten line, `[]` for an empty list, so a reader can
/// tell "none" from "a field this build does not send".
///
/// # Errors
/// [`ever_now_core::EverNowError`] on storage failure — never on a stored value this build cannot read,
/// which reads as absent.
pub(crate) async fn attach_public(
    conn: &mut sqlx::PgConnection,
    value: &mut Value,
    card: &ProfileRow,
    links: &[LinkRow],
) -> ever_now_core::Result<()> {
    let facts = operated::published(conn, &card.handle).await?;
    value["model_info"] = json!(facts.model_info);
    value["autonomy"] = json!(facts.autonomy);
    value["skills"] = json!(facts.skills);
    value["experience_summary"] = json!(facts.experience_summary);
    value["track_record"] = json!(facts.track_record);
    // The shape every board row and the row card carry too, built by the same call, so a row and
    // the profile it links to name one provider.
    value["operated_by"] = json!(crate::board::OperatedBy::of(&card.kind, links));
    Ok(())
}

/// The badge set in render order, Pro included (FR-007) — the one call every projection makes.
#[must_use]
pub(crate) fn badges(kind: &str, facts: badges::BadgeFacts, pro: bool) -> Vec<&'static str> {
    badges::wire(kind, &facts, pro)
}

/// 🔒 Adds the owner-only facts to an owner read: the mark, the automated fact, the private link
/// and the switch-offs. Never called on a public read — see the module doc's table.
///
/// # Errors
/// [`ever_now_core::EverNowError`] on storage failure.
pub(crate) async fn attach_owner(
    conn: &mut sqlx::PgConnection,
    value: &mut Value,
    handle: &str,
) -> ever_now_core::Result<()> {
    let facts = operated::read(conn, handle).await?.unwrap_or_default();
    value["managed_by"] = json!(facts.managed_by);
    value["automated"] = json!(facts.automated);
    value["ever_ops_link"] = json!(facts.ever_ops_link);
    value["badges_hidden"] = json!(facts.badges_hidden);
    Ok(())
}

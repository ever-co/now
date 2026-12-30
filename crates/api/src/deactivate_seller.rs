// SPDX-License-Identifier: Apache-2.0
//! `ever-now-admin deactivate-seller`: take one of a workspace's sellers off every public surface,
//! as staff.
//!
//! What the workspace's owner does with `PATCH /v1/seller-workspace/accounts/{id}` (spec 034 US9.2),
//! through the same function and the same audit row, for a workspace whose owner has not taken it
//! over yet: a roster import never removes a seller that has left its file, so without this a
//! seller who left stays listed.
//!
//! Nothing is deleted. The profile, market, search, sitemap, provider page and picture answer as
//! they do for a handle that lists nothing; the listing is paused; every sale already made stands.
//! `--reactivate` puts back what this took away. A seller the deactivation took off sale is not put
//! back on sale from here: that asks for a payee who can be paid, which the workspace route and
//! `import-roster --resume` check.

use ever_now_auth::workspace::ActorKind;
use sqlx::PgConnection;
use time::OffsetDateTime;

use crate::AppState;
use crate::seller_workspace::{DeactivationActor, apply_deactivation};

/// Who the audit row names for what this command does.
pub const STAFF_ACTOR: &str = "cli:deactivate-seller";

/// What a run found, and whether it wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// The seller's account.
    pub account_id: String,
    /// The workspace that owns it.
    pub workspace_id: String,
    /// `false` when the seller already stood where the run was to leave them: nothing written.
    pub changed: bool,
    /// `false` for a dry run: the transaction was rolled back.
    pub applied: bool,
    /// Whether people are bidding for an hour of this seller's right now.
    pub round_open: bool,
}

impl Outcome {
    /// The line an operator reads.
    #[must_use]
    pub fn render(&self, handle: &str, deactivated: bool) -> String {
        let state = if deactivated { "deactivated" } else { "active" };
        let subject = format!(
            "{handle} (account {}, workspace {})",
            self.account_id, self.workspace_id
        );
        if !self.changed {
            return format!("{subject}: already {state}; nothing written");
        }
        let mut line = if self.applied {
            format!("{subject}: now {state}")
        } else {
            format!("{subject}: would be {state}; dry run, nothing written")
        };
        if deactivated && self.round_open {
            line.push_str(
                ". A round is open: it still closes as its bidders were told, and its leader wins \
                 the hour",
            );
        }
        line
    }
}

/// Deactivates (or, with `deactivated: false`, reactivates) the seller holding `handle`, or says why
/// not. `apply: false` runs the same statements and rolls them back.
///
/// `reason` and `operator` go on the workspace's audit log, which its owner and admins read.
///
/// # Errors
/// A sentence saying why nothing was written: an empty reason, a handle nobody holds, a seller
/// outside any workspace, a workspace's own page, or a database failure.
pub async fn deactivate_seller(
    state: &AppState,
    handle: &str,
    deactivated: bool,
    reason: &str,
    operator: Option<&str>,
    apply: bool,
) -> Result<Outcome, String> {
    let reason = reason.trim();
    if reason.is_empty() {
        return Err("a reason is required: it goes on the workspace's audit log".to_owned());
    }
    let Some(pool) = state.pool.as_ref() else {
        return Err("no database".to_owned());
    };
    let now = OffsetDateTime::now_utc();
    let mut tx = pool.begin().await.map_err(text)?;
    let (account_id, workspace_id) = seller_account(&mut tx, handle).await?;
    let before = ever_now_plugin_auction::store::lock_listing(&mut tx, handle)
        .await
        .map_err(text)?;
    let operator = operator.map(str::trim).filter(|who| !who.is_empty());
    let actor = DeactivationActor {
        workspace_id: &workspace_id,
        kind: ActorKind::Staff,
        id: STAFF_ACTOR,
        detail: serde_json::json!({ "reason": reason, "operator": operator }),
    };
    let changed = apply_deactivation(&mut tx, &actor, &account_id, handle, deactivated, now)
        .await
        .map_err(text)?;
    let round = match before.as_ref() {
        Some(listing) => ever_now_plugin_auction::store::open_round(&mut tx, listing)
            .await
            .map_err(text)?,
        None => None,
    };
    if !deactivated && changed {
        ever_now_plugin_auction::store::set_paused(&mut tx, handle, true)
            .await
            .map_err(text)?;
    }
    crate::market::publish_listing_change(
        &mut tx,
        handle,
        before.as_ref(),
        ever_now_plugin_auction::listing::Source::Console,
    )
    .await
    .map_err(|(_, why)| why)?;
    if apply {
        tx.commit().await.map_err(text)?;
    } else {
        tx.rollback().await.map_err(text)?;
    }
    Ok(Outcome {
        account_id,
        workspace_id,
        changed,
        applied: apply,
        round_open: round.is_some(),
    })
}

/// The account and workspace of the seller holding `handle`.
async fn seller_account(conn: &mut PgConnection, handle: &str) -> Result<(String, String), String> {
    let held: Option<(String, Option<String>, bool)> = sqlx::query_as(
        "SELECT a.id, a.workspace_id,
                EXISTS (SELECT 1 FROM workspace w WHERE w.page_account_id = a.id)
           FROM account a WHERE a.handle = $1",
    )
    .bind(handle)
    .fetch_optional(&mut *conn)
    .await
    .map_err(text)?;
    let Some((account_id, workspace_id, is_page)) = held else {
        return Err(format!("nobody holds the handle `{handle}`"));
    };
    if is_page {
        return Err(format!(
            "`{handle}` is a workspace's page, not a seller; suspend the workspace instead"
        ));
    }
    let Some(workspace_id) = workspace_id else {
        return Err(format!(
            "`{handle}` belongs to no workspace; only a workspace's seller can be deactivated"
        ));
    };
    Ok((account_id, workspace_id))
}

fn text(error: impl core::fmt::Display) -> String {
    error.to_string()
}

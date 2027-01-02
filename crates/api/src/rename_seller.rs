// SPDX-License-Identifier: Apache-2.0
//! `ever-now-admin rename-seller` — give a seller a new handle, as staff, and retire the old one.
//!
//! There is no rename in the product: a handle is claimed once, and every plugin keys its rows on it
//! by value (D70). This is the operator's door for the one case that comes up: a seller whose
//! name has to change before they have sold anything, such as a roster seller listed under a
//! placeholder handle. It moves what such a seller has and refuses everything else.
//!
//! # What it moves
//!
//! The account's handle; the card with its links, click counts and team memberships (as a member,
//! and as a team); the listing with its block offers and lanes; the seller's tier (an identity
//! check it passed is the person's); the Gauzy worker mappings that name the seller; the
//! workspace's record of the account's creation. The picture stays in the object store under the
//! key the card already names, so it needs no copy. Everything else about the seller is keyed on
//! the account id and does not move: the workspace, a payee, sessions.
//!
//! The applications for a trial move too. Under a name that is gone nobody could decide or pay one.
//!
//! # What it refuses
//!
//! - a new name that is not claimable (shape, reserved word, look-alike of a reserved word or of a
//!   held handle), held, retired, left behind in any table this command reads, or that moderation
//!   does not pass: a handle review of it that is waiting or was rejected, or the screen the claim
//!   flow runs;
//! - a seller with history: a round, a bid, a slot, an operator hold, feedback, a rank claim or
//!   tenure, a checkout, a Gauzy record (as the seller, or as the worker of a team's record), an
//!   appeal or a ledger account. History stays under the name it happened under, so a seller who
//!   has any is renamed by a reviewed migration, not by this;
//! - a seller with anything waiting for staff: a review of its own fields, its links or its team's
//!   members (reviews are keyed on the handle);
//! - a seller whose listing is on sale: pause it first;
//! - a workspace's page account: a provider page is not a seller.
//!
//! # Nothing can sell while it runs
//!
//! A checkout intent takes no lock a rename could wait on: it is written with no foreign key to the
//! listing and no lock on the seller (`ever_now_checkout::prepare`). What keeps one from starting
//! is the pause: a paused listing quotes nothing (the purchase engine refuses `paused` terms), and
//! the run reads the listing `FOR UPDATE`, so it cannot be resumed until the run ends, after which
//! there is no listing under the old name to resume. A round, slot or block offer row references
//! the listing by foreign key and waits on the same lock. A booking or rank claim takes the
//! seller's kind lock, which this run holds for both names. And the history is read again just
//! before the commit, so anything that landed before the locks were taken refuses the run.
//!
//! # When the screen cannot answer: `--staff-approve`
//!
//! The new name is screened as a claim's would be, and a screen that cannot answer (a gateway that
//! is down, unconfigured, or refuses the call) holds it. With [`StaffApproval`] the run approves
//! that hold as staff, through the roster import's own decision
//! ([`crate::staff_moderation::approve_for_import`]): the review is approved with the command as
//! `decided_by` and the operator's note as its reason, audited on the workspace's log, in the
//! rename's own transaction, and the rename goes on. It is the import's allow-list
//! ([`crate::staff_moderation::approvable_by_command`]): only a hold nobody judged — `unavailable`,
//! or an `unsure` naming no category — and never bytes the screen ever failed. A held review left
//! by an earlier run is asked of the screen again first, and approved only if it still cannot
//! answer. A judgement (a `fail`, an `unsure` with a category), a rejection by a person, and a
//! claim of the name somebody else filed still refuse.
//!
//! # The old name
//!
//! Retired in the same transaction (D88): it answers 410 with no reason, leaves the sitemap and
//! search, and nobody can claim it again; there is no release surface. The retirement records the
//! account as its prior holder and the operator's note, both private. The same note, with the new
//! name and the operator, is on the workspace's audit log as `account.rename`, which the
//! workspace's owner and admins can read.
//!
//! # Run twice
//!
//! A second run of the same rename finds the old name retired with this account as its prior
//! holder and the new name on the account, says so and writes nothing.

use core::fmt::Write as _;

use ever_now_moderation_api::Surface;
use ever_now_plugin_moderation_ai::store::NewSubmission;
use sqlx::{PgConnection, Row as _};
use time::OffsetDateTime;

use crate::AppState;

/// Who the records name for what this command does: the audit row's actor, and the `decided_by`
/// of a handle review it approves with `--staff-approve`.
pub const STAFF_ACTOR: &str = "cli:rename-seller";

/// One place a handle is stored by value: rows where `column = prefix || handle`, narrowed by
/// `filter`.
#[derive(Debug, Clone, Copy)]
struct Keyed {
    table: &'static str,
    column: &'static str,
    /// What the column stores ahead of the handle: `seller:` for a seller's ledger account.
    prefix: &'static str,
    /// A further condition (`AND …`), or empty.
    filter: &'static str,
    /// What a report calls the rows.
    what: &'static str,
}

const fn keyed(table: &'static str, column: &'static str, what: &'static str) -> Keyed {
    Keyed {
        table,
        column,
        prefix: "",
        filter: "",
        what,
    }
}

/// A seller's history. Any row here refuses the rename: these are sales, bids, money and
/// judgements, and they stay under the name they happened under.
const HISTORY: &[Keyed] = &[
    keyed("p_auction.round", "seller", "rounds"),
    keyed("p_auction.bid_claim", "seller", "bids"),
    keyed("p_auction.slot", "seller", "slots"),
    keyed("p_auction.operator_slot", "seller", "operator slots"),
    keyed("p_auction.operator_hold", "seller", "operator holds"),
    keyed("p_auction.usage_report", "profile_handle", "usage reports"),
    keyed("p_feedback.block", "seller", "feedback blocks"),
    keyed("p_feedback.review", "subject", "feedback"),
    keyed("p_ranks.claim", "seller", "rank claims"),
    keyed("p_ranks.claim_key", "seller", "rank claim keys"),
    keyed("p_ranks.tenure", "seller", "rank tenure"),
    keyed("checkout_intent", "seller", "checkouts"),
    keyed("checkout_intent", "handle", "checkouts (claims)"),
    keyed("p_gauzy.record", "seller_handle", "Gauzy records"),
    // A team's record names the member who worked it, and the writer finds that member's employee
    // and project through the worker mapping, which the rename moves: a record not yet written would
    // lose both. Written or not, it is history.
    Keyed {
        table: "p_gauzy.record",
        column: "worker_ref",
        prefix: "",
        filter: "AND worker_kind IN ('account', 'member')",
        what: "Gauzy records (as a worker)",
    },
    keyed("p_moderation.appeal", "seller_handle", "appeals"),
    // Not implied by a sale: a ledger account is the seller's money, whoever opened it.
    Keyed {
        table: "ledger_account",
        column: "key",
        prefix: "seller:",
        filter: "",
        what: "ledger accounts",
    },
];

/// What the rename moves. The new name must have no row in any of them, or in [`HISTORY`],
/// before the run.
const MOVED: &[Keyed] = &[
    keyed("p_profiles.profile", "handle", "card"),
    keyed("p_profiles.link", "handle", "links"),
    keyed("p_profiles.link_click", "handle", "link clicks"),
    keyed(
        "p_profiles.team_member",
        "member_handle",
        "team memberships",
    ),
    keyed("p_profiles.team_member", "team_handle", "team members"),
    keyed("p_auction.listing", "seller", "listing"),
    keyed("p_auction.block_offer", "seller", "block offers"),
    keyed("p_auction.listing_lane", "seller", "listing lanes"),
    keyed("p_wallet.seller", "handle", "seller tier"),
    keyed(
        "p_trials.application",
        "seller_handle",
        "trial applications",
    ),
    // A workspace counts "one trial per company" under its id, and a seller without one under the handle.
    Keyed {
        table: "p_trials.application",
        column: "provider_key",
        prefix: "",
        filter: "AND workspace_id IS NULL",
        what: "trial applications (one per company)",
    },
    // A Gauzy owner maps a worker to an employee by the seller's handle (`account`) or a member's
    // (`member`); an `instance` ref is a usage report's own name and is not a handle.
    Keyed {
        table: "p_gauzy.employee_map",
        column: "worker_ref",
        prefix: "",
        filter: "AND worker_kind IN ('account', 'member')",
        what: "Gauzy worker mappings",
    },
    keyed("workspace_account_request", "handle", "workspace record"),
];

/// The operator's `--staff-approve --approved-by`: who approves the new name as staff, and why.
#[derive(Debug, Clone, Copy)]
pub struct StaffApproval<'a> {
    /// Stored as the review's reason and on the workspace's `moderation.approve` audit row.
    pub note: &'a str,
}

/// How the new name got through moderation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewName {
    /// The screen passed it, or a person approved it before.
    Passed,
    /// The screen could not answer (`verdict` is what it recorded), and the run approved the hold
    /// as staff.
    ApprovedByStaff {
        /// `unavailable`, or `unsure` naming no category.
        verdict: String,
        /// What the screen gave this run as the reason it could not answer (`http_4xx`,
        /// `timeout`, …), when it gave one: on a hold an earlier run filed, the screen is asked
        /// again, and this is its answer now, not the one the hold was filed with.
        failure_class: Option<String>,
    },
}

/// What a run found, and whether it wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The rename was made before: the old name is retired with this account as its holder, and
    /// the account holds the new name. Nothing written.
    AlreadyDone {
        /// The account that holds the new name.
        account_id: String,
    },
    /// The rename, row by row: what a dry run would write, or what this run wrote.
    Renamed {
        /// The account renamed. Its id does not change.
        account_id: String,
        /// The workspace that owns it, if any.
        workspace_id: Option<String>,
        /// How the new name got through moderation.
        new_name: NewName,
        /// Rows moved per kind, in [`MOVED`] order, kinds with none left out.
        moved: Vec<(&'static str, u64)>,
        /// `false` for a dry run: the transaction was rolled back.
        applied: bool,
    },
}

impl Outcome {
    /// The lines an operator reads.
    #[must_use]
    pub fn render(&self, from: &str, to: &str) -> String {
        match self {
            Self::AlreadyDone { account_id } => format!(
                "rename-seller {from} -> {to}: already done (account {account_id} holds {to}, \
                 {from} is retired); nothing written"
            ),
            Self::Renamed {
                account_id,
                workspace_id,
                new_name,
                moved,
                applied,
            } => {
                let mut out = format!("rename-seller {from} -> {to} (account {account_id}");
                if let Some(workspace) = workspace_id {
                    let _ = write!(out, ", workspace {workspace}");
                }
                out.push_str(")\n");
                match new_name {
                    NewName::Passed => {
                        let _ = writeln!(out, "  {to}: screened, passed");
                    }
                    NewName::ApprovedByStaff {
                        verdict,
                        failure_class,
                    } => {
                        let why = failure_class
                            .as_deref()
                            .map_or_else(String::new, |class| format!(", {class}"));
                        let _ = writeln!(
                            out,
                            "  {to}: the screen could not answer ({verdict}{why}); its handle \
                             review approved by staff as {STAFF_ACTOR}, with the --approved-by note"
                        );
                    }
                }
                out.push_str("  account handle: 1\n");
                for (what, rows) in moved {
                    let _ = writeln!(out, "  {what}: {rows}");
                }
                let _ = writeln!(out, "  {from}: retired (410, never claimable again, D88)");
                out.push_str(if *applied {
                    "done: one transaction, committed"
                } else {
                    "dry run: nothing written"
                });
                out
            }
        }
    }
}

/// Renames the seller holding `from` to `to`, or says why not. `apply: false` is a dry run: the
/// same statements, the moderation screen included (a real call to the model), and with `staff`
/// the same approval, in a transaction that is rolled back, so the counts are the real ones.
///
/// `staff` is `--staff-approve`: see the module documentation.
///
/// `reason` is the operator's note: the retirement's private reason, and the `reason` of the
/// workspace's `account.rename` audit row, which the workspace's owner and admins read. `operator`
/// names who ran it, on the same two records.
///
/// # Errors
/// A sentence saying why the rename was not made: a refusal (see the module documentation) or a
/// database failure. Nothing was written, except when a real run's screen held the new name: its
/// review is filed for staff, as a claim's would be, and the sentence says so.
pub async fn rename_seller(
    state: &AppState,
    from: &str,
    to: &str,
    reason: &str,
    operator: Option<&str>,
    staff: Option<StaffApproval<'_>>,
    apply: bool,
) -> Result<Outcome, String> {
    let reason = reason.trim();
    if reason.is_empty() {
        return Err("a reason is required: it is the retirement's note".to_owned());
    }
    let staff = match staff {
        Some(StaffApproval { note }) if note.trim().is_empty() => {
            return Err(
                "--approved-by is required with --staff-approve: who approves the name, and why"
                    .to_owned(),
            );
        }
        Some(StaffApproval { note }) => Some(StaffApproval { note: note.trim() }),
        None => None,
    };
    let operator = operator.map(str::trim).filter(|who| !who.is_empty());
    if from == to {
        return Err(format!("`{from}` is already the name"));
    }
    if !ever_now_core::is_claimable_handle(to) {
        return Err(format!(
            "`{to}` is not a claimable handle (3-30 lowercase letters, digits and single \
             hyphens, starting with a letter, and not a reserved word)"
        ));
    }
    if let Some(word) = ever_now_core::reserved_confusable(to) {
        return Err(format!("`{to}` reads as the reserved word `{word}`"));
    }
    let Some(pool) = state.pool.as_ref() else {
        return Err("no database".to_owned());
    };

    let mut tx = pool.begin().await.map_err(text)?;
    // One rename at a time: two runs that each found the new name free must not both take it.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('ever-now:rename-seller'))")
        .execute(&mut *tx)
        .await
        .map_err(text)?;
    // The lock a booking, a rank claim and a card save take for a seller: none of them decides
    // anything about either name while the rows move.
    for name in [from, to] {
        ever_now_checkout::seller_kind::hold(&mut tx, name)
            .await
            .map_err(|error| error.to_string())?;
    }

    let holder = sqlx::query("SELECT id, workspace_id FROM account WHERE handle = $1 FOR UPDATE")
        .bind(from)
        .fetch_optional(&mut *tx)
        .await
        .map_err(text)?;
    let Some(holder) = holder else {
        return already_done(&mut tx, from, to).await;
    };
    let account_id: String = holder.try_get("id").map_err(text)?;
    let workspace_id: Option<String> = holder.try_get("workspace_id").map_err(text)?;
    if staff.is_some() && workspace_id.is_none() {
        return Err(format!(
            "`{from}` belongs to no workspace, and --staff-approve audits its approval on the \
             account's workspace, as the roster import's does; it cannot be used here"
        ));
    }

    seller_may_move(&mut tx, &account_id, from).await?;
    new_name_is_free(&mut tx, from, to).await?;
    no_history(&mut tx, from).await?;
    nothing_waiting(&mut tx, from).await?;
    let asked = Asked {
        to,
        workspace_id: workspace_id.as_deref(),
        staff,
        apply,
    };
    let new_name = match screen_new_name(state, &mut tx, &asked).await? {
        Screened::Passed(new_name) => new_name,
        Screened::Refused(why) => return Err(why),
        Screened::Filed(why) => {
            // The review alone: nothing has moved yet in this transaction.
            tx.commit().await.map_err(text)?;
            return Err(why);
        }
    };

    let moved = move_rows(&mut tx, &account_id, from, to).await?;

    retire_and_record(
        &mut tx,
        &account_id,
        workspace_id.as_deref(),
        (from, to),
        reason,
        operator,
    )
    .await?;

    // Read again under every lock this run holds: a sale that landed after the first read refuses
    // the run, and the rollback undoes the move.
    no_history(&mut tx, from).await?;

    if apply {
        tx.commit().await.map_err(text)?;
    } else {
        tx.rollback().await.map_err(text)?;
    }
    Ok(Outcome::Renamed {
        account_id,
        workspace_id,
        new_name,
        moved,
        applied: apply,
    })
}

/// Refuses an account that is a workspace's page, and a listing on sale; locks the listing so it
/// cannot be resumed while the run holds it.
async fn seller_may_move(
    tx: &mut PgConnection,
    account_id: &str,
    from: &str,
) -> Result<(), String> {
    let page: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM workspace WHERE page_account_id = $1)")
            .bind(account_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(text)?;
    if page {
        return Err(format!(
            "`{from}` is a workspace's page (a provider page, not a seller); this command renames \
             sellers only"
        ));
    }
    if exists(tx, "p_auction.listing").await? {
        let paused: Option<bool> =
            sqlx::query_scalar("SELECT paused FROM p_auction.listing WHERE seller = $1 FOR UPDATE")
                .bind(from)
                .fetch_optional(&mut *tx)
                .await
                .map_err(text)?;
        if paused == Some(false) {
            return Err(format!(
                "`{from}`'s listing is on sale; pause it first, so no buyer can start a checkout \
                 while its rows move, and resume it under the new name"
            ));
        }
    }

    Ok(())
}

/// Retires the old name with the operator's note, and writes the workspace's audit row.
async fn retire_and_record(
    tx: &mut PgConnection,
    account_id: &str,
    workspace_id: Option<&str>,
    (from, to): (&str, &str),
    reason: &str,
    operator: Option<&str>,
) -> Result<(), String> {
    let by = operator.map_or_else(String::new, |who| format!(" by {who}"));
    sqlx::query(
        "INSERT INTO handle_retirement (handle, reason, prior_account) VALUES ($1, $2, $3)",
    )
    .bind(from)
    .bind(format!("renamed to {to}{by}: {reason}"))
    .bind(account_id)
    .execute(&mut *tx)
    .await
    .map_err(text)?;

    if let Some(workspace) = workspace_id {
        ever_now_auth::workspace::audit(
            &mut *tx,
            workspace,
            ever_now_auth::workspace::ActorKind::Staff,
            STAFF_ACTOR,
            "account.rename",
            Some(account_id),
            &serde_json::json!({
                "from": from, "to": to, "reason": reason, "operator": operator,
            }),
            OffsetDateTime::now_utc(),
        )
        .await
        .map_err(|error| error.to_string())?;
    }

    Ok(())
}

/// No account holds `from`: either this rename was made before, or there is nothing to rename.
async fn already_done(tx: &mut PgConnection, from: &str, to: &str) -> Result<Outcome, String> {
    let done: Option<String> = sqlx::query_scalar(
        "SELECT a.id FROM account a
           JOIN handle_retirement r ON r.handle = $1 AND r.prior_account = a.id
          WHERE a.handle = $2",
    )
    .bind(from)
    .bind(to)
    .fetch_optional(&mut *tx)
    .await
    .map_err(text)?;
    done.map(|account_id| Outcome::AlreadyDone { account_id })
        .ok_or_else(|| format!("no account holds `{from}`"))
}

/// Refuses a new name somebody holds, that was retired, that looks like a held handle, or that
/// still has rows anywhere a seller's rows live.
async fn new_name_is_free(tx: &mut PgConnection, from: &str, to: &str) -> Result<(), String> {
    let held: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM account WHERE handle = $1)")
        .bind(to)
        .fetch_one(&mut *tx)
        .await
        .map_err(text)?;
    if held {
        return Err(format!("`{to}` is held by another account"));
    }
    if ever_now_auth::handle_retirement(&mut *tx, to)
        .await
        .map_err(|error| error.to_string())?
        .is_some()
    {
        return Err(format!(
            "`{to}` is retired and can never be claimed again (D88)"
        ));
    }
    // The old handle is left out in the query: it is about to be retired, and a lookup that
    // returned it would hide a real look-alike behind it.
    if let Some(like) = ever_now_auth::handle_confusable_with_other(&mut *tx, to, from)
        .await
        .map_err(|error| error.to_string())?
    {
        return Err(format!("`{to}` reads as the held handle `{like}`"));
    }
    for place in MOVED.iter().chain(HISTORY) {
        if count(tx, place, to).await? > 0 {
            return Err(format!(
                "`{to}` still has rows in {}; a name somebody left behind is not free",
                place.table
            ));
        }
    }
    Ok(())
}

/// Refuses a seller with any history (see [`HISTORY`]), naming every table that has some.
async fn no_history(tx: &mut PgConnection, from: &str) -> Result<(), String> {
    let mut found = Vec::new();
    for place in HISTORY {
        let rows = count(tx, place, from).await?;
        if rows > 0 {
            found.push(format!("{}: {rows}", place.table));
        }
    }
    if found.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "`{from}` has history this command does not move ({}); rename it with a reviewed \
             migration instead",
            found.join(", ")
        ))
    }
}

/// Refuses a seller with a review waiting for staff about anything under its handle: its own
/// fields (subject = the handle), and what it owns under another subject — its links (a link's
/// id) and, for a team, its members (`{team}:{position}`). A review is keyed on the handle, so a
/// rename would strand it: staff could no longer publish what they approve.
async fn nothing_waiting(tx: &mut PgConnection, from: &str) -> Result<(), String> {
    if !exists(tx, "p_moderation.submission").await? {
        return Ok(());
    }
    let waiting: i64 = sqlx::query_scalar(
        "SELECT count(*)::BIGINT FROM p_moderation.submission
          WHERE state = 'held' AND (subject_id = $1 OR subject_owner = $1)",
    )
    .bind(from)
    .fetch_one(&mut *tx)
    .await
    .map_err(text)?;
    if waiting > 0 {
        return Err(format!(
            "`{from}` has {waiting} item(s) waiting for staff review (its fields, links or team \
             members); decide them first, because a review is keyed on the handle"
        ));
    }
    Ok(())
}

/// What moderation said about the new name.
enum Screened {
    /// It passed, or staff approved it in this run; recorded in the run's transaction.
    Passed(NewName),
    /// Refused; nothing to keep.
    Refused(String),
    /// Held by the screen in a real run: its review is recorded and must be committed alone.
    Filed(String),
}

/// What the screen is asked about, and on whose behalf.
struct Asked<'a> {
    to: &'a str,
    workspace_id: Option<&'a str>,
    staff: Option<StaffApproval<'a>>,
    apply: bool,
}

/// The new name through moderation, as a claim's would go: refused when staff rejected it, or
/// when a handle review of it is waiting (with `--staff-approve`, only when somebody else's claim
/// filed it); then the screen the claim flow runs ([`crate::moderation::decide_once`], which also
/// answers from a person's earlier decision, and asks the screen again about a hold it could not
/// answer). A pass is recorded in the run's transaction. A hold the screen could not answer is
/// approved as staff when the run was asked to (see the module documentation). Any other hold in a
/// real run records its review for the caller to commit alone, as the roster import does for a
/// held name: the review is the only thing that can ever unblock it.
async fn screen_new_name(
    state: &AppState,
    tx: &mut PgConnection,
    asked: &Asked<'_>,
) -> Result<Screened, String> {
    let to = asked.to;
    if exists(tx, "p_moderation.submission").await? {
        let standing = sqlx::query(
            "SELECT state, subject_owner FROM p_moderation.submission
              WHERE surface = $1 AND subject_id = $2
              ORDER BY created_at DESC LIMIT 1",
        )
        .bind(Surface::Handle.as_str())
        .bind(to)
        .fetch_optional(&mut *tx)
        .await
        .map_err(text)?;
        let state: Option<String> = standing
            .as_ref()
            .map(|row| row.try_get("state"))
            .transpose()
            .map_err(text)?;
        let owner: Option<String> = standing
            .as_ref()
            .map(|row| row.try_get("subject_owner"))
            .transpose()
            .map_err(text)?
            .flatten();
        match state.as_deref() {
            Some("rejected") => {
                return Ok(Screened::Refused(format!(
                    "staff rejected `{to}` as a handle"
                )));
            }
            // Without the flag a waiting review is left to staff. With it, only this workspace's
            // own review (an earlier run's, an import's) is this run's to take further.
            Some("held") if asked.staff.is_none() || owner.as_deref() != asked.workspace_id => {
                return Ok(Screened::Refused(format!(
                    "`{to}` has a handle review waiting for staff; it cannot be taken until it is \
                     decided"
                )));
            }
            _ => {}
        }
    }
    let mut submission = NewSubmission::new(Surface::Handle, "handle", to, to);
    if let Some(workspace) = asked.workspace_id {
        submission = submission.owned_by(workspace);
    }
    let decision = crate::moderation::decide_once(state, &mut *tx, &submission)
        .await
        .map_err(|(_, message)| message)?;
    let now = OffsetDateTime::now_utc();
    if decision.publishes() {
        crate::moderation::record(state, &mut *tx, &submission, &decision, now)
            .await
            .map_err(|(_, message)| message)?;
        return Ok(Screened::Passed(NewName::Passed));
    }
    if decision.is_replayed_rejection() {
        return Ok(Screened::Refused(format!(
            "staff rejected `{to}` as a handle"
        )));
    }
    if let (Some(staff), Some(workspace_id)) = (asked.staff, asked.workspace_id) {
        return approve_as_staff(
            state,
            tx,
            asked,
            &submission,
            &decision,
            staff,
            workspace_id,
        )
        .await;
    }
    if asked.apply && !decision.is_replay() {
        crate::moderation::record(state, &mut *tx, &submission, &decision, now)
            .await
            .map_err(|(_, message)| message)?;
        return Ok(Screened::Filed(format!(
            "the moderation screen held `{to}`; its review is filed for staff, as a claim's would \
             be, and nothing else was written. Run again once staff approve it, or choose another \
             name"
        )));
    }
    Ok(Screened::Refused(if decision.waiting {
        format!("`{to}` has a handle review waiting for staff")
    } else {
        format!("the moderation screen does not pass `{to}`")
    }))
}

/// `--staff-approve`: the hold, approved as staff through the roster import's own decision, when
/// nobody judged it ([`crate::staff_moderation::approvable_by_command`]).
///
/// The hold is this run's review: the one the screen just answered (recorded here, in the run's
/// transaction), or the one already waiting when the screen still cannot answer about it. A hold
/// the screen judged is not the flag's to decide: in a real run its review is filed for staff, as
/// without the flag.
async fn approve_as_staff(
    state: &AppState,
    tx: &mut PgConnection,
    asked: &Asked<'_>,
    submission: &NewSubmission,
    decision: &crate::moderation::Decision,
    staff: StaffApproval<'_>,
    workspace_id: &str,
) -> Result<Screened, String> {
    use ever_now_plugin_moderation_ai::store as reviews;
    let to = asked.to;
    let now = OffsetDateTime::now_utc();
    let held = match decision.replay_of.clone() {
        Some(waiting) => waiting,
        None => {
            crate::moderation::record(state, &mut *tx, submission, decision, now)
                .await
                .map_err(|(_, message)| message)?
                .ok_or_else(|| format!("the screen's hold of `{to}` was not recorded"))?
                .submission_id
        }
    };
    let item = reviews::open_for(&mut *tx, to)
        .await
        .map_err(|error| error.to_string())?
        .into_iter()
        .find(|item| item.submission_id == held)
        .ok_or_else(|| format!("the handle review of `{to}` is no longer waiting; run again"))?;
    if item.subject_owner.as_deref() != Some(workspace_id) {
        return Ok(Screened::Refused(format!(
            "`{to}` has a handle review somebody else filed waiting for staff; it is decided in \
             the console, not by this command"
        )));
    }
    if !crate::staff_moderation::approvable_by_command(&item) {
        let judged = format!(
            "the moderation screen judged `{to}` ({}); --staff-approve approves only a hold the \
             screen could not answer, and a person decides this one in the console",
            item.verdict
        );
        return Ok(if asked.apply && !decision.is_replay() {
            Screened::Filed(format!(
                "{judged}. Its review is filed for staff, and nothing else was written"
            ))
        } else {
            Screened::Refused(judged)
        });
    }
    // This run's answer, not the hold's: a review an earlier run filed keeps the class the screen
    // gave then, and the operator approving it now needs to know why the screen is down now.
    let failure_class = decision
        .failure_class()
        .map(|class| class.as_str().to_owned());
    crate::staff_moderation::approve_for_import(
        &mut *tx,
        &held,
        &crate::staff_moderation::ImportApproval {
            actor: STAFF_ACTOR,
            note: staff.note,
            workspace_id,
            roster: None,
        },
        now,
    )
    .await
    .map_err(|(_, message)| format!("the staff approval of `{to}` failed: {message}"))?;
    Ok(Screened::Passed(NewName::ApprovedByStaff {
        verdict: item.verdict,
        failure_class,
    }))
}

/// Moves every row in [`MOVED`] from `from` to `to`, and the account's own handle.
///
/// The card and the listing are primary keys other rows reference, so each is copied under the
/// new name, its dependants repointed, and the old row deleted; the rest are updated in place.
async fn move_rows(
    tx: &mut PgConnection,
    account_id: &str,
    from: &str,
    to: &str,
) -> Result<Vec<(&'static str, u64)>, String> {
    sqlx::query("UPDATE account SET handle = $2 WHERE id = $1")
        .bind(account_id)
        .bind(to)
        .execute(&mut *tx)
        .await
        .map_err(text)?;

    let mut moved = Vec::new();
    let card = copy_row(tx, "p_profiles.profile", "handle", from, to).await?;
    for place in MOVED {
        let rows = match place.table {
            "p_profiles.profile" => card,
            "p_auction.listing" => copy_row(tx, place.table, place.column, from, to).await?,
            "workspace_account_request" => {
                // The roster import finds the workspace by the keys it created accounts with,
                // `roster:<roster>:<handle>`, so a key that names the old handle names the new.
                sqlx::query(
                    "UPDATE workspace_account_request
                        SET handle = $3,
                            idempotency_key = CASE
                              WHEN idempotency_key LIKE 'roster:%:' || $2
                              THEN left(idempotency_key, length(idempotency_key) - length($2)) || $3
                              ELSE idempotency_key END
                      WHERE account_id = $1 AND handle = $2",
                )
                .bind(account_id)
                .bind(from)
                .bind(to)
                .execute(&mut *tx)
                .await
                .map_err(text)?
                .rows_affected()
            }
            _ => update(tx, place, from, to).await?,
        };
        if rows > 0 {
            moved.push((place.what, rows));
        }
    }
    delete(tx, "p_auction.listing", "seller", from).await?;
    delete(tx, "p_profiles.profile", "handle", from).await?;
    Ok(moved)
}

/// Copies `table`'s row keyed `column = from` under `to`. Generic over the columns, so a column a
/// later migration adds is copied too.
async fn copy_row(
    tx: &mut PgConnection,
    table: &str,
    column: &str,
    from: &str,
    to: &str,
) -> Result<u64, String> {
    if !exists(tx, table).await? {
        return Ok(0);
    }
    let sql = format!(
        "INSERT INTO {table}
         SELECT (jsonb_populate_record(NULL::{table}, to_jsonb(t) || jsonb_build_object('{column}', $2::TEXT))).*
           FROM {table} t WHERE t.{column} = $1"
    );
    Ok(sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(from)
        .bind(to)
        .execute(&mut *tx)
        .await
        .map_err(text)?
        .rows_affected())
}

async fn update(tx: &mut PgConnection, place: &Keyed, from: &str, to: &str) -> Result<u64, String> {
    if !exists(tx, place.table).await? {
        return Ok(0);
    }
    let Keyed {
        table,
        column,
        prefix,
        filter,
        ..
    } = place;
    let sql = format!("UPDATE {table} SET {column} = $2 WHERE {column} = $1 {filter}");
    Ok(sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(format!("{prefix}{from}"))
        .bind(format!("{prefix}{to}"))
        .execute(&mut *tx)
        .await
        .map_err(text)?
        .rows_affected())
}

async fn delete(
    tx: &mut PgConnection,
    table: &str,
    column: &str,
    from: &str,
) -> Result<(), String> {
    if !exists(tx, table).await? {
        return Ok(());
    }
    let sql = format!("DELETE FROM {table} WHERE {column} = $1");
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(from)
        .execute(&mut *tx)
        .await
        .map_err(text)?;
    Ok(())
}

async fn count(tx: &mut PgConnection, place: &Keyed, handle: &str) -> Result<i64, String> {
    if !exists(tx, place.table).await? {
        return Ok(0);
    }
    let Keyed {
        table,
        column,
        prefix,
        filter,
        ..
    } = place;
    let sql = format!("SELECT count(*)::BIGINT FROM {table} WHERE {column} = $1 {filter}");
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(format!("{prefix}{handle}"))
        .fetch_one(&mut *tx)
        .await
        .map_err(text)
}

/// Whether `table` exists: a plugin's schema is there only when the plugin is enabled.
async fn exists(tx: &mut PgConnection, table: &str) -> Result<bool, String> {
    sqlx::query_scalar("SELECT to_regclass($1) IS NOT NULL")
        .bind(table)
        .fetch_one(&mut *tx)
        .await
        .map_err(text)
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "the shape `map_err` hands over; the error is only read"
)]
fn text(error: sqlx::Error) -> String {
    format!("the database refused: {error}")
}

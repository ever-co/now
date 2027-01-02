// SPDX-License-Identifier: Apache-2.0
//! The roster import itself (spec 045): one run of `ever-now-admin import-roster`.
//!
//! # What a run does, in order
//!
//! 1. Refuses a roster that breaks a rule ([`super::Roster::problems`]) — before the database is
//!    touched.
//! 2. Finds the workspace: a workspace that already owns sellers the roster names first — adopted
//!    only when it is this roster's (the address given is its owner's, or those accounts were
//!    created by this roster), refused otherwise — then by the owner's e-mail and the roster's
//!    name.
//! 3. Decides every refusal that concerns the run as a whole — a suspended workspace or owner,
//!    sellers spread over two workspaces, `--resume` before the seller terms are accepted — while
//!    nothing has been written.
//! 4. With no workspace found, provisions one in a single transaction: the owner's account (the one
//!    a first magic link would create) and the workspace, with no seller-terms acceptance on record
//!    and the owner's membership pending, because the owner has done neither.
//! 5. For every seller: the account and its handle, the card, the listing, the picture.
//!
//! # Paused until the owner has accepted the seller terms
//!
//! A listing takes a sale the moment it exists and is not paused. A workspace whose owner has not
//! accepted the seller terms has nobody who agreed to sell, nobody who is told about a sale and no
//! payee, so while `workspace.tos_accepted_at` is null **every listing the roster names is paused,
//! whatever the run was asked** — a rule, not a flag an operator has to remember on every run, the
//! one after staff approve a held handle included. `--resume` is refused for the same reason.
//!
//! Once the owner has accepted, a run leaves a pause as it stands — and a listing the run CREATES
//! is created paused all the same. Selling starts only by an explicit `--resume`, and only for an
//! account that is routed to a payee: a new seller must not go on sale beside paused siblings
//! because the run that listed it carried no flag, and a sale needs somewhere for the money to go.
//!
//! # What waits for staff stays one question
//!
//! A line the screen held is in the review queue; a line staff rejected stays rejected. A re-run
//! that states the same bytes files nothing for either: the report says `held, unchanged` or
//! `rejected by staff`, read from the queue itself ([`store::standing_for`]), and the run exits 1
//! so nobody mistakes it for done. A line held because the screen could NOT ANSWER is the one the
//! run asks about again — nobody has judged it, and that is how it gets judged once the screen is
//! back — and while the screen still cannot answer, that files nothing either.
//!
//! # Idempotent, by comparing first
//!
//! Each step reads what is stored and compares it with what the roster says. Equal means nothing
//! is called: no model screens anything, no version moves, no audit row is written. So a re-run of
//! an unchanged roster changes nothing, a changed field is one write, and `--dry-run` is the same
//! comparison with the writes left out — what it prints is what the run would do.
//!
//! # The writes are the routes' own
//!
//! A card is written by `profiles::save_profile_for` and a listing by `market::upsert_listing_for`,
//! the bodies of the console's and the workspace API's routes, so validation, the write-once kind,
//! the pre-publication screen (D85), the minimum sale and `listing.updated` are exactly theirs. An
//! account is created in the order `POST /v1/seller-workspace/accounts` creates one. Every write
//! is audited on the workspace as `staff` / [`ACTOR`].
//!
//! # Staff approval, when staff ask for it
//!
//! With [`Options::staff_approve`] the run decides, as staff, the lines of the roster that nobody
//! has judged: each open review whose bytes are the roster's, and which the screen could not
//! answer for or held without naming a category, is approved through the staff console's own
//! decision ([`crate::staff_moderation::approve_for_import`]), and the seller's steps are run
//! again to finish what the approval unblocked. A provider's roster imported by staff is a staff
//! act on content staff have read, and a screen that is down must not make listing impossible.
//!
//! It is an allow-list, and it is scoped: never a line the screen judged (a `fail`, an `unsure`
//! that names a category, a line it ever answered `fail` for), never a line a person rejected,
//! never an open review about other bytes or one somebody else filed, and nothing at all for a
//! seller the run refused to write. Without it nothing changes: the screen runs, fail-closed.
//!
//! # Not one transaction per seller, and why
//!
//! The screen is a model call and never runs inside a transaction (see `crate::moderation`), so a
//! seller is four short transactions — account, card, listing, picture — not one. Each is atomic
//! and each is compared before it is written, so a run that stops half way through a seller leaves
//! a state the next run completes.

use core::future::Future;
use core::pin::Pin;
use std::collections::HashSet;

use ever_now_auth::workspace::{self, ActorKind, Workspace};
use ever_now_moderation_api::Surface;
use ever_now_plugin_auction::fixed::ListingMode;
use ever_now_plugin_auction::store::ListingRow;
use ever_now_plugin_profiles::store;
use ever_now_storage_api::MediaKind;
use serde_json::{Value, json};
use sqlx::Acquire as _;
use time::OffsetDateTime;

use super::{Roster, RosterSeller, present};
use crate::AppState;

/// Who every write of an import is audited as (`workspace_audit.actor_id`, with kind `staff`).
pub const ACTOR: &str = "cli:import-roster";

/// What the import's writes are reported as having come from. The listing event's vocabulary is
/// closed (`console`, `workspace_api`, `engine`), and an operator's import is the console's kind of
/// write: an Ever Ops instance that sees it pulls the value, exactly as after a console edit.
const SOURCE: &str = "console";

/// Where a roster's pictures come from. A trait so the run can be tested without a network, and so
/// this crate needs no HTTP client: the binary supplies one.
pub trait ImageSource: Send + Sync {
    /// The bytes at `url`, or the sentence saying why they could not be had. The URL has already
    /// passed [`super::avatar_url_allowed`]; an implementation must not follow a redirect.
    fn fetch<'a>(
        &'a self,
        url: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, String>> + Send + 'a>>;

    /// Whether two encodings are the same picture. The import asks only when the bytes differ: a
    /// resizer between the roster and the source may encode one picture differently from run to
    /// run, and a re-encoding is not a new picture. The default knows nothing about pixels and
    /// says no, which stores it — an implementation that can decode both should.
    fn same_picture(&self, stored: &[u8], fetched: &[u8]) -> bool {
        let _ = (stored, fetched);
        false
    }
}

/// What one run was asked.
#[derive(Debug, Clone)]
pub struct Options {
    /// The workspace owner's e-mail.
    pub owner_email: String,
    /// Compare and report; write nothing.
    pub dry_run: bool,
    /// The hosts a picture may be fetched from.
    pub avatar_hosts: Vec<String>,
    /// The roster file's SHA-256, for the audit trail.
    pub digest: String,
    /// `Some(true)` pauses every listing the roster names and `Some(false)` resumes it; `None`
    /// leaves a pause as it stands (and a new listing sells). A paused seller stays public with
    /// its card and its price, and takes no new sale (D43).
    ///
    /// What the run was ASKED. While the workspace's seller terms are not accepted the run pauses
    /// every listing regardless, and refuses `Some(false)` (see the module's note on the rule).
    pub pause: Option<bool>,
    /// `Some(note)` makes the run a staff reviewer for the roster's own lines: what the screen
    /// holds or cannot answer for is approved as the roster states it, with `note` (who approved
    /// the roster, and why) stored as the decision's reason. `None` — the default — leaves every
    /// held line to the staff console.
    pub staff_approve: Option<String>,
}

/// What a step did — or, on a dry run, would do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// It did not exist and was (would be) written.
    Create,
    /// It differed in these fields and was (would be) written.
    Update(Vec<String>),
    /// It already says what the roster says.
    Unchanged,
    /// A fact outside the roster stops it; the reason is for the operator.
    Skipped(String),
    /// The write was refused or failed.
    Failed(String),
    /// The roster does not state it, so what is stored is left alone.
    NotManaged,
}

impl Step {
    /// Whether the step wrote (or would write) something.
    #[must_use]
    pub const fn changes(&self) -> bool {
        matches!(self, Self::Create | Self::Update(_))
    }

    /// Whether the step could not do what the roster asked.
    #[must_use]
    pub const fn is_problem(&self) -> bool {
        matches!(self, Self::Skipped(_) | Self::Failed(_))
    }

    fn words(&self, dry_run: bool) -> String {
        match (self, dry_run) {
            (Self::Create, true) => "would create".to_owned(),
            (Self::Create, false) => "created".to_owned(),
            (Self::Update(fields), true) => format!("would update ({})", fields.join(", ")),
            (Self::Update(fields), false) => format!("updated ({})", fields.join(", ")),
            (Self::Unchanged, _) => "unchanged".to_owned(),
            (Self::Skipped(why), _) => format!("SKIPPED: {why}"),
            (Self::Failed(why), _) => format!("FAILED: {why}"),
            (Self::NotManaged, _) => "not in the roster".to_owned(),
        }
    }
}

/// A step after it was run again: the later state, unless that would hide a write the earlier
/// pass made.
fn later_step(earlier: Step, later: Step) -> Step {
    if later.is_problem() || later.changes() || !earlier.changes() {
        later
    } else {
        earlier
    }
}

/// One seller's four steps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SellerReport {
    /// The handle.
    pub handle: String,
    /// The kind.
    pub kind: String,
    /// The account and its handle.
    pub account: Step,
    /// The card.
    pub profile: Step,
    /// The listing.
    pub listing: Step,
    /// The picture.
    pub avatar: Step,
    /// Whether the listing takes a sale after this run (on a dry run: would). `Some(false)` is
    /// paused; `None` when the seller has no listing to speak of.
    pub selling: Option<bool>,
    /// What this run filed for review: the roster's lines the screen held, by field.
    pub held: Vec<String>,
    /// The roster's lines that were already waiting for staff before this run. Nothing was filed
    /// for them again.
    pub held_unchanged: Vec<String>,
    /// The roster's lines staff rejected. Nothing is filed for them again; the roster has to say
    /// something else.
    pub rejected: Vec<String>,
    /// The roster's lines this run approved as staff (on a dry run: would approve).
    pub approved: Vec<String>,
    /// The roster's lines the SCREEN rejected (a prohibited category matched). Staff approval
    /// does not cover them; they wait for a person in the console. A subset of the waiting lines.
    pub screen_rejected: Vec<String>,
    /// Open reviews about this seller that are not this run's to decide, by surface: other
    /// words than the roster's, or a claim of the same name that somebody else filed. Left alone.
    pub held_elsewhere: Vec<String>,
    /// Why a staff approval stopped, when one did. What it approved before that stands, and is
    /// in `approved`.
    pub staff_error: Option<String>,
    /// Where the last sale holds the minimum bid above the roster's (D9): both amounts, in words.
    pub floor_held: Option<String>,
}

impl SellerReport {
    fn steps(&self) -> [&Step; 4] {
        [&self.account, &self.profile, &self.listing, &self.avatar]
    }

    fn blocked(handle: &str, kind: &str, account: Step) -> Self {
        let after = || Step::Skipped("no account".to_owned());
        Self {
            handle: handle.to_owned(),
            kind: kind.to_owned(),
            account,
            profile: after(),
            listing: after(),
            avatar: after(),
            selling: None,
            held: Vec::new(),
            held_unchanged: Vec::new(),
            rejected: Vec::new(),
            approved: Vec::new(),
            screen_rejected: Vec::new(),
            held_elsewhere: Vec::new(),
            staff_error: None,
            floor_held: None,
        }
    }

    /// This report after the seller's steps were run again (`later`), as one account of the run:
    /// the later state of each step, unless that would hide a write the earlier pass made.
    fn then(self, later: Self) -> Self {
        Self {
            handle: later.handle,
            kind: later.kind,
            account: later_step(self.account, later.account),
            profile: later_step(self.profile, later.profile),
            listing: later_step(self.listing, later.listing),
            avatar: later_step(self.avatar, later.avatar),
            selling: later.selling,
            held: later.held,
            held_unchanged: later.held_unchanged,
            rejected: later.rejected,
            approved: self.approved,
            screen_rejected: later.screen_rejected,
            held_elsewhere: later.held_elsewhere,
            staff_error: self.staff_error.or(later.staff_error),
            floor_held: later.floor_held,
        }
    }

    /// The seller's line about what it sells: `paused`, `selling`, or nothing without a listing.
    fn selling_words(&self) -> &'static str {
        match self.selling {
            Some(true) => "selling",
            Some(false) => "paused",
            None => "no listing",
        }
    }
}

/// What a run did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// Nothing was written.
    pub dry_run: bool,
    /// The roster's name.
    pub roster: String,
    /// The database the run read (`current_database()`).
    pub database: String,
    /// The merchant of record the workspace contracts with.
    pub platform_entity: String,
    /// The owner's account.
    pub owner: Step,
    /// The owner's account id, once it exists.
    pub owner_account_id: Option<String>,
    /// The owner's address, masked ([`mask_email`]): enough to see whose workspace this is without
    /// printing an address into a terminal or a log.
    pub owner_masked: String,
    /// The workspace.
    pub workspace: Step,
    /// The workspace's id, once it exists.
    pub workspace_id: Option<String>,
    /// What an operator should know about how the owner and the workspace were found: a workspace
    /// found by its sellers under another owner or another name.
    pub notes: Vec<String>,
    /// Whether the owner's acceptance of the seller terms is on record.
    pub seller_terms_accepted: bool,
    /// Whether the owner has taken the workspace over (their membership is live).
    pub owner_active: bool,
    /// The staff approval the run was asked to make, by its note; `None` when it was not.
    pub staff_approval: Option<String>,
    /// The workspace's public page (spec 046): its handle and the name it shows.
    pub page: Step,
    /// The page's lines that wait for staff (`handle`, `name`), filed by this run or an earlier
    /// one. A handle that waits is not claimed; a name that waits leaves the page unpublished.
    pub page_held: Vec<String>,
    /// The page's lines staff rejected. The roster has to say something else.
    pub page_rejected: Vec<String>,
    /// The page's lines this run approved as staff (on a dry run: would approve).
    pub page_approved: Vec<String>,
    /// Every seller, in roster order.
    pub sellers: Vec<SellerReport>,
}

impl Report {
    /// How many steps wrote (or would write) something, the owner and workspace included.
    #[must_use]
    pub fn changes(&self) -> usize {
        self.sellers
            .iter()
            .flat_map(SellerReport::steps)
            .chain([&self.owner, &self.workspace, &self.page])
            .filter(|step| step.changes())
            .count()
    }

    /// How many sellers have a step that was skipped or failed — the provider's page counted as
    /// one more when its step was.
    #[must_use]
    pub fn problems(&self) -> usize {
        self.sellers
            .iter()
            .filter(|seller| {
                seller.staff_error.is_some() || seller.steps().iter().any(|step| step.is_problem())
            })
            .count()
            + usize::from(self.page.is_problem())
    }

    /// How many of the sellers' fields the screen held for review on this run.
    #[must_use]
    pub fn held(&self) -> usize {
        self.sellers.iter().map(|seller| seller.held.len()).sum()
    }

    /// How many of the roster's lines are waiting for staff, filed by this run or an earlier one:
    /// the sellers' and the provider page's.
    #[must_use]
    pub fn waiting(&self) -> usize {
        self.sellers
            .iter()
            .map(|seller| seller.held.len() + seller.held_unchanged.len())
            .sum::<usize>()
            + self.page_held.len()
    }

    /// How many of the roster's lines staff rejected, the provider page's included.
    #[must_use]
    pub fn rejected(&self) -> usize {
        self.sellers
            .iter()
            .map(|seller| seller.rejected.len())
            .sum::<usize>()
            + self.page_rejected.len()
    }

    /// How many of the roster's lines this run approved as staff (on a dry run: would approve),
    /// the provider page's included.
    #[must_use]
    pub fn approved(&self) -> usize {
        self.sellers
            .iter()
            .map(|seller| seller.approved.len())
            .sum::<usize>()
            + self.page_approved.len()
    }

    /// Whether the run left the roster fully listed: no step skipped or failed, nothing waiting
    /// for staff, nothing staff rejected. The command exits 0 only then.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.problems() == 0 && self.waiting() == 0 && self.rejected() == 0
    }

    /// The report as the operator reads it.
    #[must_use]
    pub fn render(&self) -> String {
        let mut out = self.head();
        for seller in &self.sellers {
            out.extend(self.seller_lines(seller));
        }
        out.extend(self.summary());
        out.join("\n")
    }

    /// The run, the owner, the workspace and the rules in force.
    fn head(&self) -> Vec<String> {
        let mut out = Vec::new();
        out.push(format!(
            "roster `{}`: {} sellers{}",
            self.roster,
            self.sellers.len(),
            if self.dry_run {
                " — DRY RUN, nothing is written"
            } else {
                ""
            }
        ));
        out.push(format!(
            "database `{}`, platform entity `{}`",
            self.database, self.platform_entity
        ));
        out.push(format!(
            "owner      {} {}{}",
            self.owner.words(self.dry_run),
            self.owner_masked,
            self.owner_account_id
                .as_ref()
                .map_or_else(|| " (no account yet)".to_owned(), |id| format!(" [{id}]"))
        ));
        out.push(format!(
            "workspace  {}{}",
            self.workspace.words(self.dry_run),
            self.workspace_id
                .as_ref()
                .map_or_else(String::new, |id| format!(" [{id}]"))
        ));
        out.extend(self.notes.iter().map(|note| format!("  note: {note}")));
        if let Some(note) = self.staff_approval.as_ref() {
            out.push(format!(
                "  staff approval: ON, approved by `{note}`. A line of this roster that the \
                 screen cannot answer for, or holds without naming a category, is approved as \
                 staff; a line the screen or a person rejected is not"
            ));
            if self.dry_run {
                out.push(
                    "  a dry run does not ask the screen: it lists the reviews that are open now \
                     as `would be approved by staff`. What the screen holds during the run is \
                     approved then, and listed then"
                        .to_owned(),
                );
            }
        }
        out.push(
            if self.seller_terms_accepted {
                "  seller terms: accepted by the owner"
            } else {
                "  seller terms: NOT accepted. The owner accepts them when they take the \
                 workspace over (signed in: POST /v1/my/workspaces/{id}/accept with \
                 accept_seller_terms)"
            }
            .to_owned(),
        );
        if !self.seller_terms_accepted {
            out.push(
                "  listings: PAUSED, every one, until the owner has accepted the seller terms. \
                 A rule of the import, not a flag: a listing nobody agreed to sell takes no sale"
                    .to_owned(),
            );
        }
        if !self.owner_active {
            out.push(
                "  owner: has not taken the workspace over, so they read nothing, change nothing \
                 and get no seller mail yet"
                    .to_owned(),
            );
        }
        out.push(
            "  payee: not something an import attaches. Where sales are charged, an account stays \
             off sale until its owner routes it to a payee"
                .to_owned(),
        );
        if self.page != Step::NotManaged {
            out.push(format!("page       {}", self.page.words(self.dry_run)));
            let approved = if self.dry_run {
                "would be approved by staff"
            } else {
                "approved by staff"
            };
            for (label, fields) in [
                (approved, &self.page_approved),
                (
                    "HELD for review, so the page is not public yet",
                    &self.page_held,
                ),
                ("REJECTED by staff", &self.page_rejected),
            ] {
                if !fields.is_empty() {
                    out.push(format!("  page {label}: {}", fields.join(", ")));
                }
            }
        }
        out
    }

    /// One seller: its four steps and what it sells, then where its lines stand with staff.
    fn seller_lines(&self, seller: &SellerReport) -> Vec<String> {
        let mut out = vec![format!(
            "{:<16} {:<5}  account {} | card {} | listing {} [{}] | picture {}",
            seller.handle,
            seller.kind,
            seller.account.words(self.dry_run),
            seller.profile.words(self.dry_run),
            seller.listing.words(self.dry_run),
            seller.selling_words(),
            seller.avatar.words(self.dry_run),
        )];
        let approved = if self.dry_run {
            "would be approved by staff"
        } else {
            "approved by staff"
        };
        for (label, fields) in [
            (approved, &seller.approved),
            ("HELD for review", &seller.held),
            ("held, unchanged", &seller.held_unchanged),
            (
                "REJECTED by the screen, not approved",
                &seller.screen_rejected,
            ),
            ("REJECTED by staff", &seller.rejected),
            ("held, not this run's to decide", &seller.held_elsewhere),
        ] {
            if !fields.is_empty() {
                out.push(format!("{:<16} {label}: {}", "", fields.join(", ")));
            }
        }
        if let Some(error) = seller.staff_error.as_ref() {
            out.push(format!("{:<16} staff approval FAILED: {error}", ""));
        }
        if let Some(held) = seller.floor_held.as_ref() {
            out.push(format!("{:<16} {held}", ""));
        }
        out
    }

    /// The counts, and what an operator must not do next.
    fn summary(&self) -> Vec<String> {
        let mut out = Vec::new();
        let count =
            |pick: fn(&SellerReport) -> bool| self.sellers.iter().filter(|s| pick(s)).count();
        out.push(format!(
            "summary: {} sellers; {} with a change{}, {} unchanged, {} with a skipped or failed \
             step; {} selling, {} paused; {} line(s) {}approved by staff; {} field(s) held for \
             review on this run, {} more still waiting for staff, {} rejected by staff",
            self.sellers.len(),
            count(|s| s.steps().iter().any(|step| step.changes())),
            if self.dry_run { " to make" } else { "" },
            count(|s| {
                s.steps()
                    .iter()
                    .all(|step| matches!(step, Step::Unchanged | Step::NotManaged))
            }),
            self.problems(),
            count(|s| s.selling == Some(true)),
            count(|s| s.selling == Some(false)),
            self.approved(),
            if self.dry_run { "to be " } else { "" },
            self.held(),
            self.waiting() - self.held(),
            self.rejected(),
        ));
        if self.waiting() > 0 {
            out.push(
                "do not run the import again while lines wait for staff: a re-run files nothing \
                 new for them and changes nothing until staff have decided"
                    .to_owned(),
            );
        }
        if self.rejected() > 0 {
            out.push(
                "a rejected line stays rejected: change it in the roster, then run again"
                    .to_owned(),
            );
        }
        out
    }
}

/// What every step of a run needs.
struct Run<'a> {
    state: &'a AppState,
    pool: &'a sqlx::PgPool,
    roster: &'a Roster,
    options: &'a Options,
    images: &'a dyn ImageSource,
    /// `None` only on a dry run that would provision it.
    workspace: Option<Workspace>,
    /// The pause in force: what the run was asked, or `Some(true)` while the workspace's seller
    /// terms are not accepted (the module's rule).
    pause: Option<bool>,
}

fn text<E: core::fmt::Display>(error: E) -> String {
    error.to_string()
}

fn refusal((_, body): (axum::http::StatusCode, String)) -> String {
    body
}

/// Imports `roster`.
///
/// # Errors
/// The sentence saying why nothing was done: a roster that breaks a rule (every problem, one per
/// line), no database, no moderation screen on a run that would write, another import of the same
/// roster in progress, a suspended workspace, or a storage failure before the first seller.
pub async fn import(
    state: &AppState,
    roster: &Roster,
    options: &Options,
    images: &dyn ImageSource,
) -> Result<Report, String> {
    let problems = roster.problems(&options.avatar_hosts);
    if !problems.is_empty() {
        return Err(format!(
            "the roster breaks {} rule(s); nothing was read or written:\n  {}",
            problems.len(),
            problems.join("\n  ")
        ));
    }
    if let Some(note) = options.staff_approve.as_deref() {
        if !(3..=300).contains(&note.trim().chars().count()) {
            return Err(
                "--staff-approve needs --approved-by: who approved this roster and why, in 3 to \
                 300 characters. It is stored as the reason of every decision the run makes. \
                 Nothing was read or written."
                    .to_owned(),
            );
        }
        // The note is written to the workspace's audit log, which the provider's owner and admins
        // read. A name and a reason belong there; an address does not.
        if note.contains('@') {
            return Err(
                "--approved-by must not carry an e-mail address (it contains `@`): the note is \
                 stored on the workspace's audit log, which the provider's owner and admins can \
                 read. Name the reviewer and the reason. Nothing was read or written."
                    .to_owned(),
            );
        }
    }
    if options.pause == Some(false) && state.checkout.is_none() {
        return Err(
            "--resume is refused: this process has no payment rail composed, so it cannot see \
             whether an account is routed to a payee, and a listing is not put on sale without \
             one. Run it where the API runs. Nothing was read or written."
                .to_owned(),
        );
    }
    let Some(pool) = state.pool.as_ref() else {
        return Err("no database".to_owned());
    };
    if !options.dry_run && state.screen.is_none() {
        return Err(
            "this process has no moderation screen (no OPENROUTER_API_KEY), so every handle and \
             every line of every card would be held for review and nothing would be listed. \
             Nothing was written. Run it where the API runs, or with --dry-run."
                .to_owned(),
        );
    }
    // One import of a roster at a time: two at once would each miss the workspace the other is
    // about to provision. Session-level, on a connection held for the run and released by name —
    // a pooled connection that kept the lock would refuse the next run for as long as it lived.
    let lock_key = format!("roster-import:{}", roster.roster.trim());
    let mut lock = pool.acquire().await.map_err(text)?;
    let held: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock(hashtextextended($1, 0))")
        .bind(&lock_key)
        .fetch_one(&mut *lock)
        .await
        .map_err(text)?;
    if !held {
        return Err(format!(
            "another import of roster `{}` is running against this database",
            roster.roster.trim()
        ));
    }
    let outcome = import_locked(state, pool, roster, options, images).await;
    let released = sqlx::query("SELECT pg_advisory_unlock(hashtextextended($1, 0))")
        .bind(&lock_key)
        .execute(&mut *lock)
        .await;
    if let Err(error) = released {
        tracing::warn!(%error, "the roster import's lock was not released; closing its connection");
        drop(lock.detach());
    }
    outcome
}

async fn import_locked(
    state: &AppState,
    pool: &sqlx::PgPool,
    roster: &Roster,
    options: &Options,
    images: &dyn ImageSource,
) -> Result<Report, String> {
    let mut conn = pool.acquire().await.map_err(text)?;
    let database: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&mut *conn)
        .await
        .map_err(text)?;

    // Read, then refuse: nothing is written above the line that provisions.
    let found = find_workspace(&mut conn, roster, options).await?;
    let (terms_accepted, pause) = refuse_before_writing(&found, options)?;
    let Found {
        workspace,
        owner,
        mut notes,
    } = found;
    let (owner, owner_step, workspace, workspace_step) =
        owner_and_workspace(state, &mut conn, roster, options, owner, workspace).await?;
    // Not an error to stop on: by now the run may have provisioned, and "refused, nothing
    // written" has to stay true of every refusal. A read that fails here fails again, and is
    // reported, at the first seller.
    let owner_active = match (workspace.as_ref(), owner.as_ref()) {
        (Some(ws), Some(owner)) => workspace::member_role(&mut conn, &ws.id, &owner.id)
            .await
            .is_ok_and(|role| role.is_some()),
        _ => false,
    };
    drop(conn);
    if let Some(ws) = workspace.as_ref()
        && ws.name != roster.workspace.name.trim()
    {
        notes.push(format!(
            "the workspace is named `{}` and the roster says `{}`; the name is its owner's to \
             change and was left",
            ws.name,
            roster.workspace.name.trim()
        ));
    }
    let mut report = Report {
        dry_run: options.dry_run,
        roster: roster.roster.trim().to_owned(),
        database,
        platform_entity: state.money_scope.platform_entity.as_str().to_owned(),
        owner: owner_step,
        owner_account_id: owner.as_ref().map(|owner| owner.id.clone()),
        owner_masked: owner
            .as_ref()
            .and_then(|owner| owner.email.as_deref())
            .map_or_else(|| mask_email(&options.owner_email), mask_email),
        workspace: workspace_step,
        workspace_id: workspace.as_ref().map(|ws| ws.id.clone()),
        notes,
        seller_terms_accepted: terms_accepted,
        owner_active,
        staff_approval: options
            .staff_approve
            .as_deref()
            .map(|note| note.trim().to_owned()),
        page: Step::NotManaged,
        page_held: Vec::new(),
        page_rejected: Vec::new(),
        page_approved: Vec::new(),
        sellers: Vec::with_capacity(roster.sellers.len()),
    };
    let run = Run {
        state,
        pool,
        roster,
        options,
        images,
        workspace,
        pause,
    };
    let page = run.page_as_staff().await;
    report.page = page.step;
    report.page_held = page.held;
    report.page_rejected = page.rejected;
    report.page_approved = page.approved;
    report.sellers = run.sellers().await;
    Ok(report)
}

/// Every refusal that concerns the run as a whole, decided while nothing has been written: a
/// suspended owner, a suspended workspace, `--resume` before the seller terms are accepted.
///
/// Returns whether the terms are accepted and the pause in force — what the run was asked, or
/// `Some(true)` while they are not: no accepted terms, no sale, whatever the run was asked.
fn refuse_before_writing(found: &Found, options: &Options) -> Result<(bool, Option<bool>), String> {
    if let Some(owner) = found.owner.as_ref()
        && owner.suspended_at.is_some()
    {
        return Err(format!(
            "the owner's account [{}] ({}) is suspended by staff, so a workspace of theirs cannot \
             be provisioned or changed. Nothing was written.",
            owner.id,
            owner
                .email
                .as_deref()
                .map_or_else(|| "no address".to_owned(), mask_email),
        ));
    }
    if let Some(ws) = found.workspace.as_ref()
        && ws.suspended_at.is_some()
    {
        return Err(format!(
            "the workspace `{}` is suspended by staff; nothing in it can be changed. Nothing was \
             written.",
            ws.name
        ));
    }
    let terms_accepted = found
        .workspace
        .as_ref()
        .is_some_and(|ws| ws.tos_accepted_at.is_some());
    if !terms_accepted && options.pause == Some(false) {
        return Err(
            "--resume is refused: the workspace's seller terms are not accepted, so nobody has \
             agreed to sell, nobody is told about a sale and there is no payee. Its listings stay \
             paused until the owner accepts the terms, signed in. Nothing was written."
                .to_owned(),
        );
    }
    let pause = if terms_accepted {
        options.pause
    } else {
        Some(true)
    };
    Ok((terms_accepted, pause))
}

/// The owner and the workspace the run works on, each with what was done to have it: found as it
/// is, provisioned (the run's first write), or — on a dry run — only promised.
async fn owner_and_workspace(
    state: &AppState,
    conn: &mut sqlx::PgConnection,
    roster: &Roster,
    options: &Options,
    owner: Option<ever_now_auth::Account>,
    workspace: Option<Workspace>,
) -> Result<
    (
        Option<ever_now_auth::Account>,
        Step,
        Option<Workspace>,
        Step,
    ),
    String,
> {
    if let Some(ws) = workspace {
        return Ok((owner, Step::Unchanged, Some(ws), Step::Unchanged));
    }
    if options.dry_run {
        let step = if owner.is_some() {
            Step::Unchanged
        } else {
            // The same judgement the create makes, so a dry run refuses what the run would.
            let mut tx = conn.begin().await.map_err(text)?;
            ever_now_auth::find_or_create_account(&mut tx, &options.owner_email)
                .await
                .map_err(text)?;
            tx.rollback().await.map_err(text)?;
            Step::Create
        };
        return Ok((owner, step, None, Step::Create));
    }
    let (owner, created, ws) = provision(state, conn, roster, options).await?;
    let step = if created {
        Step::Create
    } else {
        Step::Unchanged
    };
    Ok((Some(owner), step, Some(ws), Step::Create))
}

/// An address with everything but its first character and its domain replaced: `m***@example.com`.
/// Enough for an operator to see whose workspace a run concerns; not an address in a terminal's
/// scrollback or a log.
#[must_use]
pub fn mask_email(email: &str) -> String {
    let email = email.trim();
    match email.rsplit_once('@') {
        Some((local, domain)) if !domain.is_empty() => {
            let first: String = local.chars().take(1).collect();
            format!("{first}***@{}", domain.to_lowercase())
        }
        _ => "***".to_owned(),
    }
}

/// The workspace a roster belongs to, as the database stands, and its owner.
struct Found {
    /// The workspace, when one exists.
    workspace: Option<Workspace>,
    /// The workspace's owner when it exists; otherwise the account behind the address given, when
    /// there is one.
    owner: Option<ever_now_auth::Account>,
    /// What the operator should be told about how it was found.
    notes: Vec<String>,
}

/// Whether every one of `held` — the accounts of workspace `id` that the roster names — was
/// created by the roster called `roster`: a seller the import makes carries the roster's own
/// creation key, and the page it claims (spec 046) is on the workspace's audit log as claimed by
/// this roster.
async fn created_by_roster(
    conn: &mut sqlx::PgConnection,
    id: &str,
    held: &[String],
    roster: &str,
) -> Result<bool, String> {
    let ours: i64 = sqlx::query_scalar(
        "SELECT count(*)::BIGINT FROM account a
          WHERE a.workspace_id = $1 AND a.handle = ANY($2)
            AND (EXISTS (SELECT 1 FROM workspace_account_request r
                          WHERE r.workspace_id = a.workspace_id AND r.account_id = a.id
                            AND r.idempotency_key = 'roster:' || $3 || ':' || a.handle)
                 OR EXISTS (SELECT 1 FROM workspace_audit c
                             WHERE c.workspace_id = a.workspace_id AND c.action = 'page.claim'
                               AND c.detail->>'handle' = a.handle
                               AND c.detail->>'roster' = $3))",
    )
    .bind(id)
    .bind(held)
    .bind(roster)
    .fetch_one(&mut *conn)
    .await
    .map_err(text)?;
    Ok(usize::try_from(ours).is_ok_and(|ours| ours == held.len()))
}

/// Finds the roster's workspace without writing anything.
///
/// **By its sellers first.** A workspace that already owns one of the roster's handles is the
/// roster's workspace — whoever owns it now and whatever it is called. Looking it up by the
/// owner's e-mail and the roster's name alone meant a run with another address, after a rename or
/// after an ownership transfer found nothing, provisioned a second, empty workspace and then
/// skipped every row as "held outside this workspace".
///
/// # Errors
/// When the roster's handles are spread over more than one workspace — an import writes one, and
/// which one is not something to guess — naming each; or a storage failure.
async fn find_workspace(
    conn: &mut sqlx::PgConnection,
    roster: &Roster,
    options: &Options,
) -> Result<Found, String> {
    // The page's handle is one of the workspace's names too (spec 046): its account is owned by
    // the workspace like a seller's, so it finds the workspace the same way.
    let handles: Vec<String> = roster
        .sellers
        .iter()
        .map(RosterSeller::handle)
        .chain(roster.workspace.page_handle())
        .collect();
    let holders: Vec<(String, Vec<String>)> = sqlx::query_as(
        "SELECT workspace_id, array_agg(handle ORDER BY handle)
           FROM account
          WHERE handle = ANY($1) AND workspace_id IS NOT NULL
          GROUP BY workspace_id ORDER BY workspace_id",
    )
    .bind(&handles)
    .fetch_all(&mut *conn)
    .await
    .map_err(text)?;
    let given = ever_now_auth::account_by_email(conn, &options.owner_email)
        .await
        .map_err(text)?;

    if holders.len() > 1 {
        let mut named = Vec::with_capacity(holders.len());
        for (id, held) in &holders {
            let name = workspace::workspace_by_id(conn, id)
                .await
                .map_err(text)?
                .map_or_else(|| "(unknown)".to_owned(), |ws| ws.name);
            named.push(format!("`{name}` [{id}] holds {}", held.join(", ")));
        }
        return Err(format!(
            "the roster's sellers belong to {} workspaces, and an import writes one: {}. Nothing \
             was written.",
            holders.len(),
            named.join("; ")
        ));
    }
    if let Some((id, held)) = holders.first() {
        let ws = workspace::workspace_by_id(conn, id)
            .await
            .map_err(text)?
            .ok_or_else(|| format!("workspace `{id}` owns accounts and does not exist"))?;
        let owned_by_given =
            given.as_ref().map(|account| &account.id) == Some(&ws.owner_account_id);
        let created_here = created_by_roster(conn, id, held, roster.roster.trim()).await?;
        // One colliding name must not adopt a whole workspace. A workspace is this roster's when
        // the owner the run names owns it, or when the accounts it shares with the roster were
        // created by this roster. Anything else is another provider's workspace that happens to
        // hold a name the file also lists — and writing the rest of the roster into it would put
        // one provider's sellers, and their listings, under another's terms and payee.
        if !owned_by_given && !created_here {
            return Err(format!(
                "`{}` [{}] already owns {} of this roster's handles ({}), and it is not this \
                 roster's workspace: the address given is not its owner's, and those accounts \
                 were not created by roster `{}`. An import does not write into another \
                 provider's workspace. Nothing was written.",
                ws.name,
                ws.id,
                held.len(),
                held.join(", "),
                roster.roster.trim(),
            ));
        }
        let owner = ever_now_auth::account_by_id(conn, &ws.owner_account_id)
            .await
            .map_err(text)?;
        let mut notes = Vec::new();
        if !owned_by_given {
            notes.push(format!(
                "the workspace was found by the sellers this roster created in it ({} of them). \
                 Its owner is account [{}], which is not the account of the address given ({}); \
                 the address given was not used and no account was created for it",
                held.len(),
                ws.owner_account_id,
                mask_email(&options.owner_email),
            ));
        }
        return Ok(Found {
            workspace: Some(ws),
            owner,
            notes,
        });
    }
    let workspace = match given.as_ref() {
        Some(owner) => {
            workspace::workspace_of_owner_named(conn, &owner.id, roster.workspace.name.trim())
                .await
                .map_err(text)?
        }
        None => None,
    };
    Ok(Found {
        workspace,
        owner: given,
        notes: Vec::new(),
    })
}

/// Provisions the roster's workspace for its owner: the owner's account, found by its address or
/// created the way a first magic link creates one (an address and nothing else — no password
/// exists on Ever Now; the mailbox is the proof, and the owner proves it the first time they sign
/// in), then the workspace and its audit row.
///
/// **One transaction.** An account created for a workspace that then could not be provisioned
/// would be a committed row behind a run that reported "refused, nothing written".
///
/// Returns the owner, whether the account was created, and the workspace.
async fn provision(
    state: &AppState,
    conn: &mut sqlx::PgConnection,
    roster: &Roster,
    options: &Options,
) -> Result<(ever_now_auth::Account, bool, Workspace), String> {
    let now = OffsetDateTime::now_utc();
    let mut tx = conn.begin().await.map_err(text)?;
    let (owner, created) = ever_now_auth::find_or_create_account(&mut tx, &options.owner_email)
        .await
        .map_err(text)?;
    let ws = workspace::provision_workspace(
        &mut tx,
        &owner,
        roster.workspace.name.trim(),
        state.money_scope.platform_entity.as_str(),
        now,
    )
    .await
    .map_err(text)?;
    workspace::audit(
        &mut tx,
        &ws.id,
        ActorKind::Staff,
        ACTOR,
        "workspace.provision",
        Some(&ws.id),
        &json!({
            "roster": roster.roster.trim(),
            "roster_sha256": options.digest,
            "owner_account_id": owner.id,
            "seller_terms": "not accepted",
        }),
        now,
    )
    .await
    .map_err(text)?;
    tx.commit().await.map_err(text)?;
    Ok((owner, created, ws))
}

/// Where a seller's handle stands before the run touches it.
enum Slot {
    /// The workspace already owns it, under this account id; and whether it is deactivated.
    Owned(String, bool),
    /// Nobody holds it and nothing forbids it.
    Free,
    /// A database fact stops this row.
    Blocked(String),
}

/// Why a name NOBODY holds cannot be claimed, or `None` when it can: what staff decided about it, a
/// retirement, or a name too close to one that is taken. The claim's own refusals, read ahead.
async fn unclaimed(
    conn: &mut sqlx::PgConnection,
    handle: &str,
    standing: &Standing,
    dry_run: bool,
) -> Result<Option<String>, String> {
    // The name itself, as staff left it: a handle they rejected is not asked about again, and one
    // that waits on a model's hold is not filed a second time. Both read here, so a dry run says
    // it too.
    if standing.rejected.iter().any(|field| field == HANDLE_FIELD) {
        return Ok(Some(
            "the handle was rejected by staff; the roster has to name another".to_owned(),
        ));
    }
    if standing.settled(HANDLE_FIELD) {
        return Ok(Some(
            "the handle is waiting for staff (held, unchanged); they decide it, then run the \
             import again"
                .to_owned(),
        ));
    }
    if Standing::has(&standing.unjudged, HANDLE_FIELD) && dry_run {
        // Held because the screen could not answer. The run asks it again; a dry run asks
        // nothing, so it can only say that.
        return Ok(Some(
            "the handle is held because the screen could not answer for it; the run asks the \
             screen again, and it stays held while the screen still cannot"
                .to_owned(),
        ));
    }
    if ever_now_auth::handle_retirement(conn, handle)
        .await
        .map_err(text)?
        .is_some()
    {
        return Ok(Some(
            "the handle was retired and can never be claimed again".to_owned(),
        ));
    }
    if let Some(existing) = ever_now_auth::handle_confusable_with_existing(conn, handle)
        .await
        .map_err(text)?
    {
        return Ok(Some(format!(
            "the handle is too close to `{existing}`, which is taken"
        )));
    }
    Ok(None)
}

/// The audit row a write of this import carries: staff, by name.
fn staff_audit<'a>(ws: &'a Workspace, account_id: &'a str) -> crate::profiles::WorkspaceAudit<'a> {
    crate::profiles::WorkspaceAudit {
        workspace_id: &ws.id,
        actor_kind: ActorKind::Staff,
        actor_id: ACTOR,
        account_id,
        source: SOURCE,
    }
}

/// How often a seller's steps are run again after a staff pass approved something. Two are
/// needed (the name, then the card's lines); the rest is headroom, and a bound.
const STAFF_PASSES: usize = 4;

impl Run<'_> {
    /// Every seller of the roster, reported in the file's order.
    ///
    /// Teams are WRITTEN last, whatever order the file lists them in: a team names its members by
    /// handle, and a member whose own row this run could not list must not be named by a handle
    /// somebody else holds — the team page would link a stranger.
    async fn sellers(&self) -> Vec<SellerReport> {
        let sellers = &self.roster.sellers;
        let mut unlisted = HashSet::new();
        let mut reports: Vec<Option<SellerReport>> = vec![None; sellers.len()];
        let teams_last = (0..sellers.len())
            .filter(|at| sellers[*at].kind.trim() != "team")
            .chain((0..sellers.len()).filter(|at| sellers[*at].kind.trim() == "team"));
        for at in teams_last {
            let report = self.seller_as_staff(&sellers[at], &unlisted).await;
            if report.account.is_problem() {
                unlisted.insert(report.handle.clone());
            }
            reports[at] = Some(report);
        }
        reports.into_iter().flatten().collect()
    }

    /// [`Self::seller`], and — when the run was asked to approve as staff — a staff pass after it:
    /// the open reviews about the roster's own bytes are approved, and the seller's steps are run
    /// again to finish what that unblocked (an approved name is an account to create; an account
    /// is a card whose lines the screen may hold in turn). The steps compare before they write,
    /// so running them again is the same act as a second run of the command.
    async fn seller_as_staff(
        &self,
        seller: &RosterSeller,
        unlisted: &HashSet<String>,
    ) -> SellerReport {
        let mut report = self.seller(seller, unlisted).await;
        let Some(note) = self.options.staff_approve.as_deref() else {
            return report;
        };
        let stated = screened_bytes(self.roster, seller, unlisted);
        for _ in 0..STAFF_PASSES {
            let pass = self.staff_pass(&report.handle, &stated, note.trim()).await;
            report.screen_rejected = pass.screen_rejected;
            report.held_elsewhere = pass.elsewhere;
            let decided = !pass.approved.is_empty();
            // One entry per decision: a pass decides each open review once, so nothing repeats.
            // Kept whatever happened next: an approval that was made is on record, and a report
            // that dropped it because a later one failed would understate what the run did.
            report.approved.extend(pass.approved);
            if let Some(error) = pass.error {
                report.staff_error = Some(error);
                break;
            }
            // A dry run decides nothing, so there is nothing a second pass could find.
            if !decided || self.options.dry_run {
                break;
            }
            report = report.then(self.seller(seller, unlisted).await);
        }
        report
    }

    /// Decides, as staff, the open reviews about `handle` that are this run's to decide.
    ///
    /// # Whose reviews
    ///
    /// Only a name nobody holds yet, or an account of THIS workspace that staff have not
    /// suspended. A handle held by an account outside the workspace, or a suspended one, is a row
    /// the run has just refused to write — and its open reviews, when their bytes happen to be the
    /// roster's, are that other account's content: approving them would publish on somebody else's
    /// card and audit it in a workspace that does not own it.
    ///
    /// A review of the NAME is this run's only when this workspace's import filed it (its
    /// submission names the workspace as its owner). A held claim of the same name by a person on
    /// the website is theirs: the import leaves it, and does not take the name through it.
    ///
    /// # Which reviews: an allow-list
    ///
    /// Exactly two verdicts are approved: `unavailable` (the screen could not answer, so nobody
    /// has judged the line) and an `unsure` that names NO category (the model declined to say).
    /// Everything else is a judgement about the content and stays with a person: a `fail`, an
    /// `unsure` that names a category, and any line the screen ever answered `fail` for — a
    /// rejection does not stop being one because a later submission of the same bytes, made while
    /// the screen was down, superseded it.
    ///
    /// By the time this runs the seller's steps have already asked the screen again about every
    /// line held for an outage, so with a live screen there is nothing `unavailable` left here.
    ///
    /// On a dry run nothing is decided, and the same list is what would be.
    async fn staff_pass(
        &self,
        handle: &str,
        stated: &[(String, Surface, String)],
        note: &str,
    ) -> StaffPass {
        use ever_now_plugin_moderation_ai::store as reviews;
        let mut pass = StaffPass::default();
        let mut conn = match self.pool.acquire().await {
            Ok(conn) => conn,
            Err(error) => {
                pass.error = Some(text(error));
                return pass;
            }
        };
        let workspace_id = self.workspace.as_ref().map(|ws| ws.id.as_str());
        match ever_now_auth::account_by_handle(&mut conn, handle).await {
            Ok(None) => {}
            Ok(Some(account))
                if account.workspace_id.as_deref() == workspace_id
                    && workspace_id.is_some()
                    && account.suspended_at.is_none() => {}
            // Somebody else's account, or one staff suspended: not this run's to decide for.
            Ok(Some(_)) => return pass,
            Err(error) => {
                pass.error = Some(text(error));
                return pass;
            }
        }
        let open = match reviews::open_for(&mut conn, handle).await {
            Ok(open) => open,
            Err(error) => {
                pass.error = Some(text(error));
                return pass;
            }
        };
        for item in open {
            let field = stated.iter().find(|(_, surface, bytes)| {
                surface.as_str() == item.surface && reviews::digest_of(bytes) == item.digest
            });
            let Some((field, surface, _)) = field else {
                // Somebody's other words — an owner's edit, an earlier roster. Not this run's to
                // decide: it approves what staff read, which is the roster.
                pass.elsewhere.push(item.surface);
                continue;
            };
            // With no workspace yet (a first dry run) no claim can be this run's.
            if *surface == Surface::Handle
                && (workspace_id.is_none() || item.subject_owner.as_deref() != workspace_id)
            {
                pass.elsewhere.push(format!(
                    "{field} (a claim of this name that somebody else filed)"
                ));
                continue;
            }
            if !crate::staff_moderation::approvable_by_command(&item) {
                // The screen judged these bytes. A person overturns that in the console, with the
                // content in front of them — not a flag.
                pass.screen_rejected.push(field.clone());
                continue;
            }
            if !self.options.dry_run {
                let Some(workspace_id) = workspace_id else {
                    continue;
                };
                if let Err(error) = self
                    .approve(&mut conn, &item.submission_id, note, workspace_id)
                    .await
                {
                    pass.error = Some(format!("{field}: {error}"));
                    return pass;
                }
            }
            pass.approved.push(field.clone());
        }
        pass
    }

    /// One approval, in its own transaction: the console's decision, with this run on record.
    async fn approve(
        &self,
        conn: &mut sqlx::PgConnection,
        submission_id: &str,
        note: &str,
        workspace_id: &str,
    ) -> Result<(), String> {
        let mut tx = conn.begin().await.map_err(text)?;
        crate::staff_moderation::approve_for_import(
            &mut tx,
            submission_id,
            &crate::staff_moderation::ImportApproval {
                actor: ACTOR,
                note,
                workspace_id,
                roster: Some((self.roster.roster.trim(), &self.options.digest)),
            },
            OffsetDateTime::now_utc(),
        )
        .await
        .map_err(refusal)?;
        tx.commit().await.map_err(text)
    }

    /// [`Self::page`], and — when the run was asked to approve as staff — a staff pass after it,
    /// exactly as [`Self::seller_as_staff`] does for a seller: the page's handle and its name are
    /// lines of the roster like any other, and a screen that cannot answer holds both.
    async fn page_as_staff(&self) -> PageReport {
        let mut report = PageReport::default();
        let Some(handle) = self.roster.workspace.page_handle() else {
            report.step = Step::NotManaged;
            return report;
        };
        let name = self.roster.workspace.name.trim().to_owned();
        let stated = vec![
            (HANDLE_FIELD.to_owned(), Surface::Handle, handle.clone()),
            (
                PAGE_NAME_FIELD.to_owned(),
                Surface::ProfileDisplayName,
                name.clone(),
            ),
        ];
        report.step = self.page(&handle, &name, &stated).await;
        if let Some(note) = self.options.staff_approve.as_deref() {
            for _ in 0..STAFF_PASSES {
                let pass = self.staff_pass(&handle, &stated, note.trim()).await;
                let decided = !pass.approved.is_empty();
                // Kept whatever happens next: an approval that was made is on record.
                report.approved.extend(pass.approved);
                if let Some(error) = pass.error {
                    report.step = Step::Failed(format!("the staff approval failed: {error}"));
                    break;
                }
                if !decided || self.options.dry_run {
                    break;
                }
                let later = self.page(&handle, &name, &stated).await;
                report.step =
                    later_step(core::mem::replace(&mut report.step, Step::Unchanged), later);
            }
        }
        if let Ok(standing) = self.standing(&handle, &stated).await {
            report.held = standing.waiting;
            report.rejected = standing.rejected;
        }
        report
    }

    /// The workspace's public page (spec 046): its handle, claimed once through the claim's own
    /// rules, and the name it shows, screened as a display name. Compared first, like every step,
    /// and — like every step — it files nothing for a line that already waits for staff or that
    /// staff rejected.
    async fn page(&self, handle: &str, name: &str, stated: &[(String, Surface, String)]) -> Step {
        let standing = match self.standing(handle, stated).await {
            Ok(standing) => standing,
            Err(error) => return Step::Failed(error),
        };
        let stored = match self.stored_page().await {
            Ok(stored) => stored,
            Err(error) => return Step::Failed(error),
        };
        let step = match stored.as_ref() {
            Some(page) if page.handle != handle => {
                return Step::Skipped(format!(
                    "this workspace's page is at `{}`, and a page handle is set once",
                    page.handle
                ));
            }
            Some(page) if page.name.as_deref() == Some(name) => return Step::Unchanged,
            // The handle is claimed and the name is with staff: nothing to write until they decide.
            Some(_) if standing.settled(PAGE_NAME_FIELD) => return Step::Unchanged,
            Some(_) => Step::Update(vec![PAGE_NAME_FIELD.to_owned()]),
            None => match self.page_name_taken(handle, &standing).await {
                Ok(None) => Step::Create,
                Ok(Some(why)) => return Step::Skipped(why),
                Err(error) => return Step::Failed(error),
            },
        };
        let (Some(ws), false) = (self.workspace.as_ref(), self.options.dry_run) else {
            return step;
        };
        if stored.is_none()
            && let Err(refused) = self.claim_page(ws, handle).await
        {
            return refused;
        }
        if standing.settled(PAGE_NAME_FIELD) {
            return step;
        }
        match self.name_page(ws, handle, name).await {
            // Written, or held: either way the step happened. A held name is reported from the
            // review queue, and the page is not public until staff approve it.
            Ok(_) => step,
            Err(error) => Step::Failed(error),
        }
    }

    /// Why the page's handle cannot be claimed, or `None` when it can: an account that holds it
    /// (a seller of this workspace, or somebody else), then everything that stops a name nobody
    /// holds. Read ahead of the claim, so a dry run reports it.
    async fn page_name_taken(
        &self,
        handle: &str,
        standing: &Standing,
    ) -> Result<Option<String>, String> {
        let mut conn = self.pool.acquire().await.map_err(text)?;
        if let Some(account) = ever_now_auth::account_by_handle(&mut conn, handle)
            .await
            .map_err(text)?
        {
            let ours = self
                .workspace
                .as_ref()
                .is_some_and(|ws| account.workspace_id.as_deref() == Some(ws.id.as_str()));
            return Ok(Some(
                if ours {
                    "the handle is one of this workspace's sellers; a page needs a name of its own"
                } else {
                    "the handle is held by an account outside this workspace"
                }
                .to_owned(),
            ));
        }
        unclaimed(&mut conn, handle, standing, self.options.dry_run).await
    }

    async fn stored_page(&self) -> Result<Option<workspace::ProviderPage>, String> {
        let Some(ws) = self.workspace.as_ref() else {
            return Ok(None);
        };
        let mut conn = self.pool.acquire().await.map_err(text)?;
        workspace::page_of(&mut conn, &ws.id).await.map_err(text)
    }

    /// Claims the page handle: the screen on the name, then the claim and its audit row in one
    /// transaction — the order an account's handle is claimed in.
    async fn claim_page(&self, ws: &Workspace, handle: &str) -> Result<(), Step> {
        let failed = |error: String| Step::Failed(error);
        let now = OffsetDateTime::now_utc();
        let mut conn = self.pool.acquire().await.map_err(|e| failed(text(e)))?;
        let mut tx = conn.begin().await.map_err(|e| failed(text(e)))?;
        // Named for the workspace that files it, as a seller's claim is: staff approval decides
        // this run's claim of a name, never somebody else's.
        let submission = ever_now_plugin_moderation_ai::store::NewSubmission::new(
            Surface::Handle,
            "handle",
            handle,
            handle,
        )
        .owned_by(&ws.id);
        let decision = crate::moderation::decide_once(self.state, &mut tx, &submission)
            .await
            .map_err(|e| failed(refusal(e)))?;
        crate::moderation::record(self.state, &mut tx, &submission, &decision, now)
            .await
            .map_err(|e| failed(refusal(e)))?;
        if !decision.publishes() {
            tx.commit().await.map_err(|e| failed(text(e)))?;
            return Err(Step::Skipped(
                if decision.is_replayed_rejection() {
                    "the handle was rejected by staff; the roster has to name another"
                } else {
                    "the handle is held for review; staff decide it, then run the import again"
                }
                .to_owned(),
            ));
        }
        match workspace::claim_page_handle(&mut tx, &ws.id, handle, now).await {
            Ok(()) => {}
            Err(ever_now_core::EverNowError::Invalid(message)) => {
                return Err(Step::Skipped(message));
            }
            Err(other) => return Err(failed(text(other))),
        }
        workspace::audit(
            &mut tx,
            &ws.id,
            ActorKind::Staff,
            ACTOR,
            "page.claim",
            Some(&ws.id),
            &json!({
                "handle": handle,
                "roster": self.roster.roster.trim(),
                "roster_sha256": self.options.digest,
            }),
            now,
        )
        .await
        .map_err(|e| failed(text(e)))?;
        tx.commit().await.map_err(|e| failed(text(e)))
    }

    /// Screens the page's name and writes it when it clears. `false` means it was held: the review
    /// row is filed, the column is untouched, and a staff approval writes the name itself.
    async fn name_page(&self, ws: &Workspace, handle: &str, name: &str) -> Result<bool, String> {
        let submission = ever_now_plugin_moderation_ai::store::NewSubmission::new(
            Surface::ProfileDisplayName,
            crate::providers::PAGE_NAME_SUBJECT,
            handle,
            name,
        )
        .owned_by(handle);
        let now = OffsetDateTime::now_utc();
        let mut conn = self.pool.acquire().await.map_err(text)?;
        // The model call, outside any transaction.
        let decision = crate::moderation::decide_once(self.state, &mut conn, &submission)
            .await
            .map_err(refusal)?;
        let mut tx = conn.begin().await.map_err(text)?;
        crate::moderation::record(self.state, &mut tx, &submission, &decision, now)
            .await
            .map_err(refusal)?;
        if decision.publishes() {
            workspace::set_page_name(&mut tx, &ws.id, name)
                .await
                .map_err(text)?;
            workspace::audit(
                &mut tx,
                &ws.id,
                ActorKind::Staff,
                ACTOR,
                "page.name",
                Some(&ws.id),
                &json!({ "handle": handle, "name": name }),
                now,
            )
            .await
            .map_err(text)?;
        }
        tx.commit().await.map_err(text)?;
        Ok(decision.publishes())
    }

    async fn seller(&self, seller: &RosterSeller, unlisted: &HashSet<String>) -> SellerReport {
        let handle = seller.handle();
        let kind = seller.kind.trim().to_owned();
        let stated = screened_bytes(self.roster, seller, unlisted);
        // Where the roster's own lines stand with staff BEFORE this run writes: what is already
        // waiting is not filed again, and what was rejected is not asked again.
        let before = match self.standing(&handle, &stated).await {
            Ok(standing) => standing,
            Err(error) => return SellerReport::blocked(&handle, &kind, Step::Failed(error)),
        };
        let slot = match self.slot(&handle, &kind, &before).await {
            Ok(slot) => slot,
            Err(error) => return SellerReport::blocked(&handle, &kind, Step::Failed(error)),
        };
        let (account_id, deactivated, account) = match slot {
            Slot::Blocked(why) => {
                let mut report = SellerReport::blocked(&handle, &kind, Step::Skipped(why));
                report.held_unchanged = before.waiting;
                report.rejected = before.rejected;
                return report;
            }
            Slot::Owned(id, deactivated) => (Some(id), deactivated, Step::Unchanged),
            Slot::Free if self.options.dry_run => (None, false, Step::Create),
            Slot::Free => match self.create_account(&handle, &kind).await {
                Ok(id) => (Some(id), false, Step::Create),
                Err(step) => {
                    let mut report = SellerReport::blocked(&handle, &kind, step);
                    // A name this run sent to review is this run's doing, and one that was
                    // already waiting is not: say which.
                    if let Ok(after) = self.standing(&handle, &stated).await {
                        (report.held_unchanged, report.held) = after
                            .waiting
                            .into_iter()
                            .partition(|field| before.waiting.contains(field));
                        report.rejected = after.rejected;
                    }
                    return report;
                }
            },
        };
        let profile = self
            .profile(account_id.as_deref(), &handle, seller, unlisted, &before)
            .await;
        let (listing, selling) = self
            .listing(account_id.as_deref(), &handle, seller, deactivated)
            .await;
        let floor_held = self.floor_held(&handle, seller).await;
        // A picture hangs off a card: with none (a save that was refused), there is nothing to
        // point at it.
        let avatar = if matches!(profile, Step::Failed(_)) {
            Step::Skipped("the card was not written".to_owned())
        } else {
            self.avatar(account_id.as_deref(), &handle, seller).await
        };
        // And where they stand AFTER: what is waiting now and was not before is what this run
        // filed. A dry run files nothing, so its "after" is its "before".
        let after = if self.options.dry_run {
            before.clone()
        } else {
            self.standing(&handle, &stated)
                .await
                .unwrap_or_else(|_| before.clone())
        };
        let (held_unchanged, held): (Vec<String>, Vec<String>) = after
            .waiting
            .into_iter()
            .partition(|field| before.waiting.contains(field));
        SellerReport {
            handle,
            kind,
            account,
            profile,
            listing,
            avatar,
            selling,
            held,
            held_unchanged,
            rejected: after.rejected,
            approved: Vec::new(),
            screen_rejected: Vec::new(),
            held_elsewhere: Vec::new(),
            staff_error: None,
            floor_held,
        }
    }

    /// Which of the lines the roster states for one seller are waiting for staff, and which staff
    /// rejected — by the bytes themselves, read from the review queue and nowhere else.
    async fn standing(
        &self,
        handle: &str,
        stated: &[(String, Surface, String)],
    ) -> Result<Standing, String> {
        use ever_now_plugin_moderation_ai::store as reviews;
        let mut conn = self.pool.acquire().await.map_err(text)?;
        let rows = reviews::standing_for(&mut conn, handle)
            .await
            .map_err(text)?;
        let mut standing = Standing::default();
        for (field, surface, bytes) in stated {
            let digest = reviews::digest_of(bytes);
            let Some(row) = rows
                .iter()
                .find(|row| row.surface == surface.as_str() && row.digest == digest)
            else {
                continue;
            };
            let list = match row.state.as_str() {
                "held" => {
                    if row.verdict == "unavailable" && !standing.unjudged.contains(field) {
                        standing.unjudged.push(field.clone());
                    }
                    &mut standing.waiting
                }
                "rejected" => &mut standing.rejected,
                _ => continue,
            };
            if !list.contains(field) {
                list.push(field.clone());
            }
        }
        Ok(standing)
    }

    /// Reads where `handle` stands. The claim's own refusals, read ahead so a dry run reports them.
    async fn slot(&self, handle: &str, kind: &str, standing: &Standing) -> Result<Slot, String> {
        let mut conn = self.pool.acquire().await.map_err(text)?;
        if let Some(account) = ever_now_auth::account_by_handle(&mut conn, handle)
            .await
            .map_err(text)?
        {
            let owned = match self.workspace.as_ref() {
                Some(ws) if account.workspace_id.as_deref() == Some(ws.id.as_str()) => {
                    workspace::owned_account(&mut conn, &ws.id, &account.id)
                        .await
                        .map_err(text)?
                }
                _ => None,
            };
            let Some(owned) = owned else {
                // An account of this workspace with no creation request is its page (spec 046):
                // the name is the workspace's own, and it is a page, never a seller.
                let own_page = self
                    .workspace
                    .as_ref()
                    .is_some_and(|ws| account.workspace_id.as_deref() == Some(ws.id.as_str()));
                return Ok(Slot::Blocked(if own_page {
                    "the handle is this workspace's page, and a page is not a seller".to_owned()
                } else {
                    "the handle is held by an account outside this workspace".to_owned()
                }));
            };
            if owned.kind != kind {
                return Ok(Slot::Blocked(format!(
                    "it was created as `{}`, and a seller's kind is declared once",
                    owned.kind
                )));
            }
            if owned.suspended_at.is_some() {
                return Ok(Slot::Blocked(
                    "the account is suspended by staff, so what it offers cannot change".to_owned(),
                ));
            }
            return Ok(Slot::Owned(owned.id, owned.deactivated_at.is_some()));
        }
        Ok(unclaimed(&mut conn, handle, standing, self.options.dry_run)
            .await?
            .map_or(Slot::Free, Slot::Blocked))
    }

    /// Creates the account and claims its handle, in the order
    /// `POST /v1/seller-workspace/accounts` does: the limit, the claim's checks, the screen on the
    /// name, then the write and its audit row in one transaction.
    async fn create_account(&self, handle: &str, kind: &str) -> Result<String, Step> {
        let failed = |error: String| Step::Failed(error);
        let Some(ws) = self.workspace.as_ref() else {
            return Err(failed("the workspace does not exist".to_owned()));
        };
        let now = OffsetDateTime::now_utc();
        let mut conn = self.pool.acquire().await.map_err(|e| failed(text(e)))?;
        let mut tx = conn.begin().await.map_err(|e| failed(text(e)))?;
        // The route's own lock, so a credential creating the same handle at the same moment waits.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(format!("ws-account:{}:{handle}", ws.id))
            .execute(&mut *tx)
            .await
            .map_err(|e| failed(text(e)))?;
        let count = workspace::owned_account_count(&mut tx, &ws.id)
            .await
            .map_err(|e| failed(text(e)))?;
        if count >= workspace::MAX_ACCOUNTS {
            return Err(Step::Skipped(format!(
                "a workspace holds at most {} accounts",
                workspace::MAX_ACCOUNTS
            )));
        }
        // The claim names the workspace that filed it. A handle's review is otherwise the same
        // row whoever asks — a person on the website claiming the same name files one just like
        // it — and staff approval must be able to tell this run's claim from theirs.
        let submission = ever_now_plugin_moderation_ai::store::NewSubmission::new(
            Surface::Handle,
            "handle",
            handle,
            handle,
        )
        .owned_by(&ws.id);
        // `decide_once`: a name already waiting on a model's hold, or already rejected, is
        // answered from the queue and files nothing (`slot` reads the same and normally stops the
        // row first; this is the same rule under the account's lock). A name held because the
        // screen could not answer is asked about again here.
        let decision = crate::moderation::decide_once(self.state, &mut tx, &submission)
            .await
            .map_err(|e| failed(refusal(e)))?;
        crate::moderation::record(self.state, &mut tx, &submission, &decision, now)
            .await
            .map_err(|e| failed(refusal(e)))?;
        if !decision.publishes() {
            // The review row is the only thing that can unblock the name: it commits, the account
            // does not exist.
            tx.commit().await.map_err(|e| failed(text(e)))?;
            return Err(Step::Skipped(
                if decision.is_replayed_rejection() {
                    "the handle was rejected by staff; the roster has to name another"
                } else {
                    "the handle is held for review; staff decide it, then run the import again"
                }
                .to_owned(),
            ));
        }
        let key = format!("roster:{}:{handle}", self.roster.roster.trim());
        let account_id =
            match workspace::create_owned_account(&mut tx, &ws.id, handle, kind, &key, now).await {
                Ok(id) => id,
                Err(ever_now_core::EverNowError::Invalid(message)) => {
                    return Err(Step::Skipped(message));
                }
                Err(other) => return Err(failed(text(other))),
            };
        workspace::audit(
            &mut tx,
            &ws.id,
            ActorKind::Staff,
            ACTOR,
            workspace::ACTION_ACCOUNT_CREATE,
            Some(&account_id),
            &json!({
                "handle": handle,
                "kind": kind,
                "roster": self.roster.roster.trim(),
                "roster_sha256": self.options.digest,
            }),
            now,
        )
        .await
        .map_err(|e| failed(text(e)))?;
        tx.commit().await.map_err(|e| failed(text(e)))?;
        Ok(account_id)
    }

    async fn profile(
        &self,
        account_id: Option<&str>,
        handle: &str,
        seller: &RosterSeller,
        unlisted: &HashSet<String>,
        standing: &Standing,
    ) -> Step {
        let card = match self.owner_card(handle).await {
            Ok(card) => card,
            Err(error) => return Step::Failed(error),
        };
        let step = match card.as_ref() {
            None => Step::Create,
            Some(card) => {
                // A field whose roster bytes are waiting for staff, or were rejected by them,
                // differs from the card for exactly that reason, and saving it again would change
                // nothing: the card keeps what is live. It is not a change to make, so a dry run
                // does not promise one and a run does not attempt one.
                let fields: Vec<String> =
                    profile_diff(self.roster, seller, unlisted, card, standing)
                        .into_iter()
                        .filter(|field| !standing.settled(field))
                        .collect();
                if fields.is_empty() {
                    Step::Unchanged
                } else {
                    Step::Update(fields)
                }
            }
        };
        let (Some(ws), Some(account_id), true) = (
            self.workspace.as_ref(),
            account_id,
            step.changes() && !self.options.dry_run,
        ) else {
            return step;
        };
        let intake = card
            .as_ref()
            .and_then(|card| card.get("intake"))
            .and_then(Value::as_str);
        let payload = profile_payload(self.roster, seller, unlisted, intake);
        let body = match serde_json::from_value(payload) {
            Ok(body) => body,
            Err(error) => return Step::Failed(text(error)),
        };
        let saved = crate::profiles::save_profile_for(
            self.state,
            handle,
            body,
            crate::profiles::SaveContext {
                expected_version: None,
                detect_noop: true,
                audit: Some(staff_audit(ws, account_id)),
            },
        )
        .await;
        match saved {
            Err(error) => Step::Failed(refusal(error)),
            // What the save held is read back from the review queue by the caller, with what was
            // already there: one source for "waiting", whichever run filed it.
            Ok((_, true)) => step,
            Ok((_, false)) => Step::Unchanged,
        }
    }

    /// The card as its owner reads it, private half included, or `None` before one exists.
    async fn owner_card(&self, handle: &str) -> Result<Option<Value>, String> {
        let mut conn = self.pool.acquire().await.map_err(text)?;
        let Some((card, links)) = store::owner_profile(&mut conn, handle)
            .await
            .map_err(text)?
        else {
            return Ok(None);
        };
        crate::profiles::owner_card(&mut conn, &card, &links)
            .await
            .map(Some)
            .map_err(text)
    }

    /// The listing step and whether the seller takes a sale after it (`None`: no listing).
    async fn listing(
        &self,
        account_id: Option<&str>,
        handle: &str,
        seller: &RosterSeller,
        deactivated: bool,
    ) -> (Step, Option<bool>) {
        let stored = match self.read_listing(handle).await {
            Ok(stored) => stored,
            Err(error) => return (Step::Failed(error), None),
        };
        let selling_now = stored.as_ref().map(|listing| !listing.paused);
        // The workspace route's own refusal (`account_deactivated`): a deactivated account is
        // reactivated before its sales are resumed, and a listing write that asks to resume it is
        // refused whole.
        if deactivated && self.pause == Some(false) {
            return (
                Step::Skipped(
                    "the account is deactivated: reactivate it before resuming its sales"
                        .to_owned(),
                ),
                selling_now,
            );
        }
        // Selling starts by an explicit resume and only where the money has somewhere to go: an
        // account routed to a payee that can receive payouts now. Without a route a sale is
        // charged and the seller's share is owed to nobody in particular; to a payee whose
        // onboarding is unfinished the rail refuses the transfer. Either way the account's listing
        // is not put on sale — and is not written at all by this run, which was asked to do
        // exactly that. It is the workspace API's own rule (`refuse_sale_without_payee`): staff
        // must not put on sale what an owner could not. One account's refusal stops only that
        // account; the run goes on and its summary counts what is selling and what is paused.
        //
        // Asked on the way INTO sale only, as the API asks it: a listing that is already on sale
        // has nothing to resume, and is neither skipped nor paused for what its payee is today.
        if self.pause == Some(false) && selling_now != Some(true) {
            match self.payee_of(account_id).await {
                Ok(Payee::CanReceive) => {}
                Ok(Payee::None) => {
                    return (
                        Step::Skipped(
                            "no payee is routed for this account, so its sales are not resumed: \
                             the owner routes it in the console, then run with --resume again"
                                .to_owned(),
                        ),
                        selling_now,
                    );
                }
                Ok(Payee::CannotReceive) => {
                    return (
                        Step::Skipped(
                            "this account's payee cannot receive payouts yet, so its sales are \
                             not resumed: the owner finishes the payee's onboarding, then run \
                             with --resume again"
                                .to_owned(),
                        ),
                        selling_now,
                    );
                }
                Err(error) => return (Step::Failed(error), selling_now),
            }
        }
        // A listing this run CREATES is created paused, whatever else is true: after the owner
        // has accepted the terms a plain run would otherwise put a new seller on sale beside
        // thirty-seven paused ones, with nothing having checked for a payee. Only an explicit
        // resume (above) creates one that sells.
        let pause = match (stored.as_ref(), self.pause) {
            (None, None) => Some(true),
            (_, asked) => asked,
        };
        let floor_minor = match self.floor_to_write(seller, stored.as_ref()).await {
            Ok(floor_minor) => floor_minor,
            Err(error) => return (Step::Failed(error), selling_now),
        };
        let step = match listing_diff(seller, stored.as_ref(), pause, floor_minor) {
            Ok(step) => step,
            Err(error) => return (Step::Failed(error), selling_now),
        };
        // What the listing will say once the step is done: the pause in force, else what stands.
        let selling_then = Some(pause.map_or_else(
            || stored.as_ref().is_some_and(|listing| !listing.paused),
            |paused| !paused,
        ));
        let (Some(ws), Some(account_id), true) = (
            self.workspace.as_ref(),
            account_id,
            step.changes() && !self.options.dry_run,
        ) else {
            return (step, selling_then);
        };
        let step = match self
            .write_listing(ws, account_id, handle, seller, pause)
            .await
        {
            Ok(true) => step,
            Ok(false) => Step::Unchanged,
            Err(error) => Step::Failed(error),
        };
        // Read back, not assumed: the line an operator acts on is what the row says.
        let selling = match self.read_listing(handle).await {
            Ok(listing) => listing.map(|listing| !listing.paused),
            Err(_) => selling_now,
        };
        (step, selling)
    }

    /// Where `account_id`'s share of a sale would go, read from the rail this process composed
    /// (`import` refuses a resume without one): no route, a payee that cannot receive yet, or one
    /// that can. "Can receive" is the stored standing, as the workspace API reads it: as fresh as
    /// the rail's last word, and not asked of the rail here. An account that does not exist yet —
    /// a dry run's — has no route.
    async fn payee_of(&self, account_id: Option<&str>) -> Result<Payee, String> {
        let (Some(deps), Some(ws), Some(account_id)) = (
            self.state.checkout.as_ref(),
            self.workspace.as_ref(),
            account_id,
        ) else {
            return Ok(Payee::None);
        };
        let entity =
            ever_now_core::PlatformEntity::new(ws.platform_entity.clone()).map_err(text)?;
        let mut conn = self.pool.acquire().await.map_err(text)?;
        let Some(position) = deps
            .backend
            .account_route(&mut conn, &entity, account_id)
            .await
            .map_err(text)?
        else {
            return Ok(Payee::None);
        };
        let receiving = deps
            .backend
            .workspace_payees(&mut conn, &entity, &ws.id)
            .await
            .map_err(text)?
            .iter()
            .any(|payee| payee.record.position == position && payee.record.can_receive);
        Ok(if receiving {
            Payee::CanReceive
        } else {
            Payee::CannotReceive
        })
    }

    /// The floor this run writes for `seller` ([`held_floor`]), read outside a transaction.
    async fn floor_to_write(
        &self,
        seller: &RosterSeller,
        stored: Option<&ListingRow>,
    ) -> Result<i64, String> {
        let mut conn = self.pool.acquire().await.map_err(text)?;
        held_floor(&mut conn, seller, stored).await
    }

    /// What the operator reads when the last sale holds the minimum bid above the roster's, so that
    /// a lower amount in the file is not taken for a change that was made. A read that fails is the
    /// listing step's to report.
    async fn floor_held(&self, handle: &str, seller: &RosterSeller) -> Option<String> {
        let stored = self.read_listing(handle).await.ok().flatten()?;
        let held = self.floor_to_write(seller, Some(&stored)).await.ok()?;
        let stated = seller.floor_minor();
        if held <= stated {
            return None;
        }
        let currency = stored.floor.currency();
        Some(format!(
            "minimum bid held at {} by the last sale (the roster says {}): only the seller lowers it",
            ever_now_core::Money::from_minor(held, currency),
            ever_now_core::Money::from_minor(stated, currency),
        ))
    }

    async fn read_listing(&self, handle: &str) -> Result<Option<ListingRow>, String> {
        let mut conn = self.pool.acquire().await.map_err(text)?;
        ever_now_plugin_auction::store::read_listing(&mut conn, handle)
            .await
            .map_err(text)
    }

    /// The workspace route's listing write, as staff: the console's own write, `listing.updated`,
    /// and the audit row, in one transaction. `false` when the write changed nothing.
    async fn write_listing(
        &self,
        ws: &Workspace,
        account_id: &str,
        handle: &str,
        seller: &RosterSeller,
        pause: Option<bool>,
    ) -> Result<bool, String> {
        use ever_now_plugin_auction::{listing, store as auction};
        let mut conn = self.pool.acquire().await.map_err(text)?;
        let mut tx = conn.begin().await.map_err(text)?;
        let before = auction::lock_listing(&mut tx, handle).await.map_err(text)?;
        // Asked again under the lock: a sale between the comparison and this write moves the floor.
        let floor_minor = held_floor(&mut tx, seller, before.as_ref()).await?;
        crate::market::upsert_listing_for(&mut tx, handle, &listing_body(seller, floor_minor))
            .await
            .map_err(refusal)?;
        if let Some(paused) = pause {
            // In the listing's own transaction, as the workspace route's `paused` is: a listing
            // created paused is never on sale for a moment in between. `pause` is the pause in
            // force for THIS listing: `true` for every listing while the seller terms are not
            // accepted, and `true` for one this run creates unless it was told to resume.
            auction::set_paused(&mut tx, handle, paused)
                .await
                .map_err(text)?;
        }
        let after = auction::read_listing(&mut tx, handle)
            .await
            .map_err(text)?
            .ok_or("the listing was written but could not be read back")?;
        let version = listing::version(&after);
        if before.as_ref().map(listing::version).as_deref() == Some(version.as_str()) {
            tx.rollback().await.map_err(text)?;
            return Ok(false);
        }
        crate::market::publish_listing_change(
            &mut tx,
            handle,
            before.as_ref(),
            listing::Source::Console,
        )
        .await
        .map_err(refusal)?;
        workspace::audit(
            &mut tx,
            &ws.id,
            ActorKind::Staff,
            ACTOR,
            "listing.write",
            Some(account_id),
            &json!({ "version": version, "source": SOURCE, "paused": after.paused }),
            OffsetDateTime::now_utc(),
        )
        .await
        .map_err(text)?;
        tx.commit().await.map_err(text)?;
        Ok(true)
    }

    async fn avatar(&self, account_id: Option<&str>, handle: &str, seller: &RosterSeller) -> Step {
        let Some(url) = present(seller.avatar_url.as_deref()) else {
            return Step::NotManaged;
        };
        if self.state.storage.is_none() {
            return Step::Skipped("this deployment has no object store configured".to_owned());
        }
        let bytes = match self.images.fetch(url).await {
            Ok(bytes) => bytes,
            Err(error) => {
                return Step::Failed(format!("the picture could not be fetched: {error}"));
            }
        };
        if let Err(why) = acceptable_avatar(&bytes) {
            return Step::Failed(why);
        }
        let stored = match crate::avatars::stored_bytes(self.state, handle).await {
            Ok(stored) => stored,
            Err(error) => return Step::Failed(refusal(error)),
        };
        // What the database committed for this account's picture, when it says: a write is done
        // when the row answers for the bytes, not when the bytes are in the store.
        let recorded = match (self.workspace.as_ref(), account_id) {
            (Some(ws), Some(account_id)) => {
                match crate::avatars::recorded_sha256(self.state, &ws.id, account_id).await {
                    Ok(recorded) => recorded,
                    Err(error) => return Step::Failed(refusal(error)),
                }
            }
            _ => None,
        };
        let digest = crate::avatars::sha256_hex(&bytes);
        let (step, send) = match stored {
            None => (Step::Create, true),
            Some(current) if current == bytes => {
                if recorded.as_deref() == Some(digest.as_str()) {
                    return Step::Unchanged;
                }
                // The object is these bytes and no committed write says so: a write that stopped
                // between the store and the database, or one from before the digest was recorded.
                // Finishing it is one transaction, and the bytes are not sent again.
                (Step::Update(vec!["picture record".to_owned()]), false)
            }
            // A resizer may encode the same picture differently from one day to the next; the
            // same picture is not a new one, and storing it would move every cached URL.
            Some(current) if self.images.same_picture(&current, &bytes) => return Step::Unchanged,
            Some(_) => (Step::Update(vec!["picture".to_owned()]), true),
        };
        let (Some(ws), Some(account_id), false) =
            (self.workspace.as_ref(), account_id, self.options.dry_run)
        else {
            return step;
        };
        let audit = Some(staff_audit(ws, account_id));
        let written = if send {
            crate::avatars::store_for(self.state, handle, &bytes, audit).await
        } else {
            crate::avatars::record_for(self.state, handle, &bytes, audit).await
        };
        match written {
            Ok(()) => step,
            Err(error) => Step::Failed(refusal(error)),
        }
    }
}

/// What one staff pass over a seller's open reviews found, by the roster's field names.
#[derive(Debug, Default)]
struct StaffPass {
    /// Approved (on a dry run: would be).
    approved: Vec<String>,
    /// The roster's bytes, judged by the screen: not approved.
    screen_rejected: Vec<String>,
    /// Open reviews that are not this run's to decide: left alone.
    elsewhere: Vec<String>,
    /// Why the pass stopped early, when it did. What it approved before that is in `approved`.
    error: Option<String>,
}

/// The name a seller's handle goes by in a report's review lines.
const HANDLE_FIELD: &str = "handle";

/// The name the provider page's name goes by in a report's review lines.
const PAGE_NAME_FIELD: &str = "name";

/// The page step, and where the page's two lines (its handle, its name) stand with staff.
#[derive(Debug)]
struct PageReport {
    step: Step,
    held: Vec<String>,
    rejected: Vec<String>,
    approved: Vec<String>,
}

impl Default for PageReport {
    fn default() -> Self {
        Self {
            step: Step::Unchanged,
            held: Vec::new(),
            rejected: Vec::new(),
            approved: Vec::new(),
        }
    }
}

/// Where the lines a roster states for one seller stand with staff, by field.
#[derive(Debug, Clone, Default)]
struct Standing {
    /// Waiting for a person to decide.
    waiting: Vec<String>,
    /// The part of `waiting` that the screen never judged: held because it could not answer.
    unjudged: Vec<String>,
    /// Rejected by a person.
    rejected: Vec<String>,
}

impl Standing {
    fn has(list: &[String], field: &str) -> bool {
        list.iter().any(|name| name == field)
    }

    /// Whether the question about `field`, as the roster states it, is ANSWERED or with a person:
    /// rejected, or waiting on a hold a model made. Writing it again would file nothing and change
    /// nothing, so the run does not, and a dry run does not promise to.
    ///
    /// A line held because the screen could not answer is not settled: nobody has judged it, and
    /// the run asks the screen again — that is how it gets judged once the screen is back.
    fn settled(&self, field: &str) -> bool {
        Self::has(&self.rejected, field)
            || (Self::has(&self.waiting, field) && !Self::has(&self.unjudged, field))
    }
}

/// Every line the roster states for `seller` that the screen judges, as `(field, surface, bytes)`
/// — the bytes exactly as the write submits them, so their digest is the one the review queue
/// holds. The field is the name a report prints, and for a card's own text it is the name
/// [`profile_diff`] uses, which is what lets a waiting or rejected field be left out of a save.
fn screened_bytes(
    roster: &Roster,
    seller: &RosterSeller,
    unlisted: &HashSet<String>,
) -> Vec<(String, Surface, String)> {
    let mut stated = vec![(HANDLE_FIELD.to_owned(), Surface::Handle, seller.handle())];
    let mut line = |field: &str, surface: Surface, value: Option<&str>| {
        if let Some(value) = present(value) {
            stated.push((field.to_owned(), surface, value.to_owned()));
        }
    };
    line(
        "display_name",
        Surface::ProfileDisplayName,
        Some(&seller.display_name),
    );
    line(
        "tagline",
        Surface::ProfileTagline,
        seller.tagline.as_deref(),
    );
    line("bio", Surface::ProfileBio, seller.bio.as_deref());
    line(
        "model_info",
        Surface::ProfileModelInfo,
        seller.model_info.as_deref(),
    );
    line(
        "experience_summary",
        Surface::ProfileExperienceSummary,
        seller.experience_summary.as_deref(),
    );
    line(
        "skills",
        Surface::ProfileSkills,
        ever_now_plugin_profiles::operated::skills_text(&skills(seller)).as_deref(),
    );
    for link in seller.links_in(&roster.link_groups) {
        let url = link.url.trim();
        line(&format!("link {url}"), Surface::ExternalLink, Some(url));
        line(
            &format!("link label of {url}"),
            Surface::ExternalLink,
            link.label.as_deref(),
        );
    }
    if seller.kind.trim() == "team" {
        for member in &seller.members {
            let handle = present(member.handle.as_deref())
                .map(str::to_lowercase)
                .filter(|handle| !unlisted.contains(handle));
            let words = ever_now_plugin_profiles::members::screened_text(
                member.display_name.trim(),
                present(member.role.as_deref()),
                handle.as_deref(),
            );
            line(
                &format!("member {}", member.display_name.trim()),
                Surface::TeamMember,
                Some(&words),
            );
        }
    }
    stated
}

/// The avatar policy, judged before the store is asked — so a dry run says what the run would.
fn acceptable_avatar(bytes: &[u8]) -> Result<(), String> {
    let policy = &crate::avatars::AVATAR_POLICY;
    let Some(kind) = MediaKind::sniff(bytes) else {
        return Err("the picture is not a PNG, JPEG or WebP image".to_owned());
    };
    if !policy.allowed.contains(&kind) {
        return Err(format!(
            "the picture is {}, which an avatar cannot be",
            kind.content_type()
        ));
    }
    if bytes.len() > policy.max_bytes {
        return Err(format!(
            "the picture is {} KB and an avatar is at most {} KB",
            bytes.len() / 1024,
            policy.max_bytes / 1024
        ));
    }
    Ok(())
}

/// The links the card carries, as the save takes them: a grouped link only when the roster
/// publishes its group.
fn link_triples(roster: &Roster, seller: &RosterSeller) -> Vec<Value> {
    seller
        .links_in(&roster.link_groups)
        .map(|link| {
            json!({
                "kind": link.kind.trim(),
                "url": link.url.trim(),
                "label": present(link.label.as_deref()),
            })
        })
        .collect()
}

/// The roster's links as the card would hold them with nothing left to write: a label that is
/// with staff (waiting on a model's hold, or rejected) reads as what the card stores for it. A
/// held label is not written — the row keeps the label it had, often none — so compared as the
/// roster states it, such a link differs from its row for ever, and every run would "update
/// (links)" to file the same label again.
fn links_as_stored(
    roster: &Roster,
    seller: &RosterSeller,
    card: &Value,
    standing: &Standing,
) -> Vec<Value> {
    let stored_label = |kind: &str, url: &str| -> Value {
        card.get("links")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|row| {
                row.get("kind").and_then(Value::as_str) == Some(kind)
                    && row.get("url").and_then(Value::as_str) == Some(url)
            })
            .and_then(|row| row.get("label").cloned())
            .unwrap_or(Value::Null)
    };
    link_triples(roster, seller)
        .into_iter()
        .map(|mut link| {
            let kind = link["kind"].as_str().unwrap_or_default().to_owned();
            let url = link["url"].as_str().unwrap_or_default().to_owned();
            if standing.settled(&format!("link label of {url}")) {
                link["label"] = stored_label(&kind, &url);
            }
            link
        })
        .collect()
}

/// A team's members as the save takes them. A member whose own row this run could not list
/// (`unlisted`) is named without its handle: the name stands, and nothing links.
fn member_rows(seller: &RosterSeller, unlisted: &HashSet<String>) -> Vec<Value> {
    seller
        .members
        .iter()
        .map(|member| {
            let handle = present(member.handle.as_deref())
                .map(str::to_lowercase)
                .filter(|handle| !unlisted.contains(handle));
            json!({
                "handle": handle,
                "display_name": member.display_name.trim(),
                "role": present(member.role.as_deref()),
                "kind": member.kind.trim(),
                "operated": member.operated,
                "is_lead": member.is_lead,
            })
        })
        .collect()
}

fn skills(seller: &RosterSeller) -> Vec<String> {
    seller
        .skills
        .iter()
        .map(|skill| skill.trim().to_owned())
        .collect()
}

/// The body of the profile save for `seller`: every field the roster manages, stated — an absent
/// one is sent as its "clear" spelling, so a line removed from the roster leaves the card.
///
/// The fields it does NOT manage are left as they stand: the intake line is re-submitted as
/// stored (absent would clear it), and the access record, the autonomy, the track record and the
/// badge switch-offs are omitted, which the save reads as "keep". The Operated mark and its link
/// are stated only when the roster carries its `ops` block.
fn profile_payload(
    roster: &Roster,
    seller: &RosterSeller,
    unlisted: &HashSet<String>,
    intake: Option<&str>,
) -> Value {
    let kind = seller.kind.trim();
    let mut payload = json!({
        "kind": kind,
        "display_name": seller.display_name.trim(),
        "tagline": present(seller.tagline.as_deref()).unwrap_or_default(),
        "bio": present(seller.bio.as_deref()).unwrap_or_default(),
        "concurrency": seller.concurrency(),
        "links": link_triples(roster, seller),
        "skills": skills(seller),
        "experience_summary": present(seller.experience_summary.as_deref()).unwrap_or_default(),
        "model_info": present(seller.model_info.as_deref()).unwrap_or_default(),
        "automated": seller.automated,
    });
    if let Some(intake) = intake {
        payload["intake"] = json!(intake);
    }
    if kind == "team" {
        payload["members"] = json!(member_rows(seller, unlisted));
    }
    if let Some(ops) = roster.ops.as_ref() {
        let link = seller.ops_link(ops);
        payload["managed_by"] = json!(link.as_ref().map(|_| "ever-ops"));
        payload["ever_ops_link"] = json!(link);
    }
    payload
}

/// The managed fields in which the stored card differs from the roster. Empty means the save
/// would change nothing, so it is not made.
fn profile_diff(
    roster: &Roster,
    seller: &RosterSeller,
    unlisted: &HashSet<String>,
    card: &Value,
    standing: &Standing,
) -> Vec<String> {
    let stored = |key: &str| card.get(key).cloned().unwrap_or(Value::Null);
    let wanted_text = |value: Option<&str>| json!(present(value));
    let mut pairs = vec![
        ("kind", json!(seller.kind.trim()), stored("kind")),
        (
            "display_name",
            wanted_text(Some(&seller.display_name)),
            stored("display_name"),
        ),
        (
            "tagline",
            wanted_text(seller.tagline.as_deref()),
            stored("tagline"),
        ),
        ("bio", wanted_text(seller.bio.as_deref()), stored("bio")),
        (
            "concurrency",
            json!(seller.concurrency()),
            stored("concurrency"),
        ),
        (
            "links",
            json!(links_as_stored(roster, seller, card, standing)),
            stored_rows(card, "links", &["kind", "url", "label"]),
        ),
        ("skills", json!(skills(seller)), stored_list(card, "skills")),
        (
            "experience_summary",
            wanted_text(seller.experience_summary.as_deref()),
            stored("experience_summary"),
        ),
        (
            "model_info",
            wanted_text(seller.model_info.as_deref()),
            stored("model_info"),
        ),
        ("automated", json!(seller.automated), stored("automated")),
    ];
    if seller.kind.trim() == "team" {
        pairs.push((
            "members",
            json!(member_rows(seller, unlisted)),
            stored_rows(
                card,
                "members",
                &[
                    "handle",
                    "display_name",
                    "role",
                    "kind",
                    "operated",
                    "is_lead",
                ],
            ),
        ));
    }
    if let Some(ops) = roster.ops.as_ref() {
        let link = seller.ops_link(ops);
        pairs.push((
            "managed_by",
            json!(link.as_ref().map(|_| "ever-ops")),
            stored("managed_by"),
        ));
        pairs.push(("ever_ops_link", json!(link), stored("ever_ops_link")));
    }
    pairs
        .into_iter()
        .filter(|(_, wanted, stored)| wanted != stored)
        .map(|(name, _, _)| name.to_owned())
        .collect()
}

/// A stored list of objects, cut down to the keys the roster states.
fn stored_rows(card: &Value, key: &str, keep: &[&str]) -> Value {
    let rows = card
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|row| {
            Value::Object(
                keep.iter()
                    .map(|name| {
                        (
                            (*name).to_owned(),
                            row.get(*name).cloned().unwrap_or(Value::Null),
                        )
                    })
                    .collect(),
            )
        })
        .collect();
    Value::Array(rows)
}

/// A stored list of strings; an absent or null one is empty.
fn stored_list(card: &Value, key: &str) -> Value {
    match card.get(key) {
        Some(Value::Array(items)) => Value::Array(items.clone()),
        _ => json!([]),
    }
}

/// The floor to hold for `seller`: what the roster states, or what the last sale holds it at where
/// that is above the roster's minimum bid. The roster states where bidding starts; it does not take
/// back what a buyer's bid did to the floor (D9). Lowering that is the seller's own reset.
async fn held_floor(
    conn: &mut sqlx::PgConnection,
    seller: &RosterSeller,
    stored: Option<&ListingRow>,
) -> Result<i64, String> {
    let stated = seller.floor_minor();
    let Some(stored) = stored else {
        return Ok(stated);
    };
    if seller.listing.minimum_bid_minor.is_none() {
        return Ok(stated);
    }
    let held = ever_now_plugin_auction::store::floor_held_by_sale(conn, stored)
        .await
        .map_err(text)?;
    Ok(held.map_or(stated, |held| held.minor().max(stated)))
}

/// The body of the listing write for `seller`: one-hour blocks, sold from the queue, the default
/// start rule, which needs no pushed windows. Without a minimum bid the hour is a fixed price at the
/// hourly rate with the prepaid blocks beside it at no discount; with one it is sold by bids from
/// `floor_minor`, and the hourly rate is the standard price.
fn listing_body(seller: &RosterSeller, floor_minor: i64) -> crate::market::ListingBody {
    let sold_by_bids = seller.listing.minimum_bid_minor.is_some();
    let mode = if sold_by_bids {
        ListingMode::Auction
    } else {
        ListingMode::FixedPrice
    };
    let block_hours: &[i32] = if sold_by_bids {
        &[]
    } else {
        &seller.listing.block_hours
    };
    let billing_mode = present(seller.listing.billing_mode.as_deref())
        .filter(|_| !sold_by_bids)
        .map(str::to_owned);
    crate::market::ListingBody {
        block_minutes: 60,
        floor_minor,
        currency: seller.listing.currency.trim().to_uppercase(),
        lead_minutes: 0,
        escrow: seller.listing.escrow,
        start_rule: Some("queue".to_owned()),
        mode: Some(mode.token().to_owned()),
        list_price_minor: Some(seller.listing.hourly_rate_minor),
        offers: Some(
            block_hours
                .iter()
                .map(|hours| crate::market::OfferBody {
                    hours: *hours,
                    discount_bps: 0,
                })
                .collect(),
        ),
        billing_mode,
        // The roster states no trial, so a run never touches one (spec 040).
        trial_offered: None,
        trial_hours: None,
        // Nor how a sale is paid out (spec 039): a run keeps what is stored.
        settlement: None,
        pool_validity_days: None,
    }
}

/// Whether the stored listing already says what the roster says, and in which terms it does not.
/// `floor_minor` is the floor this run holds ([`held_floor`]). The pause is not a term the roster
/// states: it is compared and written only when the run was asked for one (`pause`).
fn listing_diff(
    seller: &RosterSeller,
    stored: Option<&ListingRow>,
    pause: Option<bool>,
    floor_minor: i64,
) -> Result<Step, String> {
    let Some(stored) = stored else {
        return Ok(Step::Create);
    };
    let (currency, pricing) = seller.pricing()?;
    let floor = ever_now_core::Money::from_minor(floor_minor, currency);
    let checks = [
        ("block", stored.block == time::Duration::HOUR),
        (
            "price",
            stored.floor == floor && stored.pricing.list_price == pricing.list_price,
        ),
        ("mode", stored.pricing.mode == pricing.mode),
        ("blocks", stored.pricing.offers == pricing.offers),
        (
            "billing_mode",
            stored.pricing.billing_mode == pricing.billing_mode,
        ),
        ("lead", stored.lead_offset == time::Duration::ZERO),
        ("escrow", stored.escrow == seller.listing.escrow),
        (
            "start_rule",
            stored.start_rule == ever_now_plugin_auction::operator::StartRule::Queue,
        ),
        ("paused", pause.is_none_or(|paused| stored.paused == paused)),
    ];
    let fields: Vec<String> = checks
        .into_iter()
        .filter(|(_, same)| !same)
        .map(|(name, _)| name.to_owned())
        .collect();
    Ok(if fields.is_empty() {
        Step::Unchanged
    } else {
        Step::Update(fields)
    })
}

/// Where an account's share of a sale would go, as far as a resume is concerned.
enum Payee {
    /// Routed to a payee that can receive payouts now.
    CanReceive,
    /// Routed to a payee whose onboarding is not finished.
    CannotReceive,
    /// No route.
    None,
}

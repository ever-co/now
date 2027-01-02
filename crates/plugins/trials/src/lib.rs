// SPDX-License-Identifier: Apache-2.0
//! Trial applications (spec 040, ruling **D124**).
//!
//! A company that wants to try a seller applies and says what it wants done; the seller approves or
//! declines; an approval freezes the fee and gives the applicant a deadline to pay it. One trial per
//! company per seller, whatever two approvals do at the same moment.
//!
//! # This plugin moves no money
//!
//! [`MANIFEST`] does not declare [`Capability::MoneyPropose`]. An application is a record and a
//! decision; nothing is charged by either, and a declined or expired one can never be paid.
//!
//! # What it learns, and from whom
//!
//! Plugins never depend on each other, so this one reads no listing, no operator window, no profile
//! and no account. The composition root hands in the seller ([`Seller`]), the applicant's proven
//! address and the hours on offer, holds the operator window an approval needs, and releases it when
//! [`expire_due`] says an application ran out. The events leave here with the seller's own facts
//! (`kind`, `provider_ref`, `ever_ops_link`, `workspace_id`) null, for the same root to fill.
//!
//! # Every decision is taken on the locked row
//!
//! [`lock`] holds the application for the rest of the transaction, so a decision and the deadline
//! job cannot both win. Two applications from one company are two rows, so the company is locked as
//! well ([`refuse_approval`]), and a partial unique index stands behind it.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

pub mod company;
pub mod policy;
pub mod store;

use ever_now_core::{EverNowError, JobSpec, Money, PendingEvent, Result};
use ever_now_plugin_api::{
    Capability, Effects, Migration, MigrationSet, Plugin, PluginContext, PluginManifest,
    PluginResult, Registrar, Registration,
};
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use ulid::Ulid;

pub use policy::TrialPolicy;
pub use store::{Application, Status, lock};

/// This plugin's compile-time identity.
pub static MANIFEST: PluginManifest = PluginManifest {
    id: ever_now_plugin_api::PluginId::new("trials"),
    name: "Trials",
    version: "0.1.0",
    description: "Trial applications and the seller's decision on them (spec 040, ruling D124).",
    capabilities: &[Capability::DbOwnSchema, Capability::JobsEnqueue],
};

/// The migration set this plugin owns (D70).
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 20_261_210_110_000,
        name: "trials_schema",
        sql: include_str!("../migrations/20261210110000_trials_schema.sql"),
    },
    Migration {
        version: 20_270_101_120_000,
        name: "trial_validity",
        sql: include_str!("../migrations/20270101120000_trial_validity.sql"),
    },
];

/// Somebody applied.
pub const TRIAL_APPLIED: &str = "trial.applied";
/// The seller approved.
pub const TRIAL_APPROVED: &str = "trial.approved";
/// The seller declined.
pub const TRIAL_DECLINED: &str = "trial.declined";
/// Nobody decided in time, or the approved applicant did not pay in time.
pub const TRIAL_EXPIRED: &str = "trial.expired";
/// The `schema_version` all four carry (spec 033 FR-002).
pub const TRIAL_SCHEMA_VERSION: u32 = 1;

/// The job that runs an application out at its deadline.
pub const EXPIRE_JOB: &str = "trial.expire";

/// The most applications one account may send in a day. The fee is what keeps trials honest (D124),
/// but it is paid only after an approval: without a bound, one account could fill every seller's
/// list for nothing.
pub const APPLICATIONS_PER_DAY: i64 = 20;
/// The longest answer to "what do you want done", in characters.
pub const MAX_WANTS: usize = 2_000;
/// The longest company name, in characters.
pub const MAX_COMPANY: usize = 120;
/// The longest website or repository address, in characters.
pub const MAX_URL: usize = 300;
/// The most repository addresses.
pub const MAX_REPOS: usize = 5;
/// The most tools.
pub const MAX_TOOLS: usize = 10;
/// The longest name of a tool, in characters.
pub const MAX_TOOL: usize = 40;
/// The longest reason for a decline, in characters.
pub const MAX_REASON: usize = 500;

/// Who is being asked for a trial, as the composition root knows them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seller {
    /// The seller's handle.
    pub handle: String,
    /// The workspace that owns the seller's account, if one does.
    pub workspace_id: Option<String>,
}

impl Seller {
    /// Who the one-trial-per-company rule counts against: the workspace, or the seller without one.
    #[must_use]
    pub fn provider_key(&self) -> &str {
        self.workspace_id.as_deref().unwrap_or(&self.handle)
    }
}

/// What the applicant wrote.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Answers {
    /// The company's name.
    pub company: Option<String>,
    /// Its website.
    pub website: Option<String>,
    /// The repositories the work is in.
    pub repo_urls: Vec<String>,
    /// The tools it uses.
    pub tools: Vec<String>,
    /// What they want done.
    pub what_they_want_to_do: String,
    /// The team members they ask for, by handle.
    pub requested_members: Option<Vec<String>>,
}

impl Answers {
    /// The answers as they are stored: trimmed, with empty entries left out.
    ///
    /// # Errors
    /// The sentence naming the first answer that is missing or too long.
    pub fn checked(self) -> core::result::Result<Self, String> {
        let company = optional(self.company, MAX_COMPANY, "the company name")?;
        let website = web_address(self.website, "the website")?;
        let wants = self.what_they_want_to_do.trim().to_owned();
        if wants.is_empty() {
            return Err("say what you want done".to_owned());
        }
        if wants.chars().count() > MAX_WANTS {
            return Err(format!(
                "what you want done may be at most {MAX_WANTS} characters"
            ));
        }
        let mut repo_urls = Vec::new();
        for url in self.repo_urls {
            repo_urls.extend(web_address(Some(url), "a repository address")?);
        }
        if repo_urls.len() > MAX_REPOS {
            return Err(format!("name at most {MAX_REPOS} repositories"));
        }
        let mut tools = Vec::new();
        for tool in self.tools {
            tools.extend(optional(Some(tool), MAX_TOOL, "a tool's name")?);
        }
        if tools.len() > MAX_TOOLS {
            return Err(format!("name at most {MAX_TOOLS} tools"));
        }
        let mut asked: Vec<String> = Vec::new();
        for member in self.requested_members.unwrap_or_default() {
            let handle = member.trim().trim_start_matches('@').to_ascii_lowercase();
            if !handle.is_empty() && !asked.contains(&handle) {
                asked.push(handle);
            }
        }
        let requested_members = Some(asked).filter(|members| !members.is_empty());
        Ok(Self {
            company,
            website,
            repo_urls,
            tools,
            what_they_want_to_do: wants,
            requested_members,
        })
    }
}

/// A trimmed answer, `None` when it is empty.
fn optional(
    value: Option<String>,
    longest: usize,
    what: &str,
) -> core::result::Result<Option<String>, String> {
    let Some(value) = value
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
    else {
        return Ok(None);
    };
    if value.chars().count() > longest {
        return Err(format!("{what} may be at most {longest} characters"));
    }
    Ok(Some(value))
}

/// A web address, `None` when it is empty. The seller opens it from a page, so nothing but the two
/// web schemes is stored.
fn web_address(value: Option<String>, what: &str) -> core::result::Result<Option<String>, String> {
    let Some(value) = optional(value, MAX_URL, what)? else {
        return Ok(None);
    };
    let lower = value.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return Err(format!("{what} starts with https://"));
    }
    if !names_a_host(&value) {
        return Err(format!("{what} is a web address, like https://example.com"));
    }
    Ok(Some(value))
}

/// Whether an address names a host a browser could open. Words typed into the box do not.
fn names_a_host(address: &str) -> bool {
    let after_scheme = address.split_once("://").map_or("", |(_, rest)| rest);
    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    let has_space = address.chars().any(|c| c.is_whitespace() || c.is_control());
    !has_space && authority.contains('.') && !authority.starts_with('.')
}

/// One application, before it is stored.
#[derive(Debug, Clone)]
pub struct NewApplication {
    /// Who is asked.
    pub seller: Seller,
    /// The applicant's account.
    pub buyer_account: String,
    /// The address the applicant signed in with, which proves it is theirs.
    pub work_email: String,
    /// What they wrote, already [`Answers::checked`].
    pub answers: Answers,
    /// How many hours the listing offers.
    pub hours: i16,
    /// The start the applicant was shown.
    pub proposed_start: Option<OffsetDateTime>,
}

/// Why an application or an approval was refused. Nothing was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The address the applicant signed in with names no company.
    NoCompany,
    /// The company has an approved, paid, running or finished trial with this seller.
    CompanyHasTrial {
        /// The company's key.
        company_key: String,
    },
    /// The applicant has another application open with this seller.
    AlreadyApplied {
        /// That application.
        application_id: String,
    },
    /// The applicant sent too many today.
    TooMany,
    /// The application is no longer waiting for a decision.
    AlreadyDecided {
        /// Where it stands.
        status: Status,
    },
    /// The address is at a free mail provider, and the seller did not say to approve it anyway.
    FreeMail,
}

impl Refusal {
    /// The machine-readable code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::NoCompany => "work_email_required",
            Self::CompanyHasTrial { .. } => "company_has_trial",
            Self::AlreadyApplied { .. } => "already_applied",
            Self::TooMany => "too_many_applications",
            Self::AlreadyDecided { .. } => "already_decided",
            Self::FreeMail => "free_mail_address",
        }
    }

    /// The sentence a person reads.
    #[must_use]
    pub fn sentence(&self) -> String {
        match self {
            Self::NoCompany => "sign in with your work e-mail to apply for a trial".to_owned(),
            Self::CompanyHasTrial { company_key } => {
                format!("{company_key} already has a trial with this seller")
            }
            Self::AlreadyApplied { .. } => {
                "you already have an application open with this seller, with other answers. Wait \
                 for their decision first"
                    .to_owned()
            }
            Self::TooMany => format!(
                "you sent {APPLICATIONS_PER_DAY} trial applications in the last day. Try again \
                 tomorrow"
            ),
            Self::AlreadyDecided { status } => format!(
                "this application is {}, so there is nothing left to decide",
                status.token()
            ),
            Self::FreeMail => {
                "the applicant's address is at a free mail provider, so it says nothing about \
                 their company. Send `override_free_mail: true` to approve it anyway"
                    .to_owned()
            }
        }
    }
}

/// An application as it now stands, with what the host applies beside it.
#[derive(Debug, Clone)]
pub struct Recorded {
    /// The application.
    pub application: Application,
    /// Effects for the host to apply in the same transaction. Never money.
    pub effects: Effects,
}

/// Records an application (FR-003 to FR-006).
///
/// The same application sent twice is the first one again, with nothing published: a browser that
/// lost the answer may ask again.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure, and [`EverNowError::Invalid`] when a deadline
/// cannot be represented. A refusal is the inner `Err`.
pub async fn apply(
    conn: &mut PgConnection,
    new: &NewApplication,
    policy: &TrialPolicy,
    now: OffsetDateTime,
) -> Result<core::result::Result<Recorded, Refusal>> {
    let Some(company) = company::company_of(&new.work_email) else {
        return Ok(Err(Refusal::NoCompany));
    };
    // One applicant at a time, so the count below and the insert cannot be passed by a second
    // request between them.
    store::lock_key(conn, "trial-applicant", &new.buyer_account).await?;
    if let Some(open) = store::open_of(conn, &new.seller.handle, &new.buyer_account).await? {
        if open.answers == new.answers && open.work_email == new.work_email {
            return Ok(Ok(Recorded {
                application: open,
                effects: Effects::none(),
            }));
        }
        return Ok(Err(Refusal::AlreadyApplied {
            application_id: open.id,
        }));
    }
    if store::company_has_trial(conn, new.seller.provider_key(), &company.key).await? {
        return Ok(Err(Refusal::CompanyHasTrial {
            company_key: company.key,
        }));
    }
    let day_ago = now - time::Duration::days(1);
    if store::sent_since(conn, &new.buyer_account, day_ago).await? >= APPLICATIONS_PER_DAY {
        return Ok(Err(Refusal::TooMany));
    }
    let decide_by = now
        .checked_add(policy.decide_within)
        .ok_or_else(|| EverNowError::invalid("the decision deadline is out of range"))?;
    let id = Ulid::new().to_string();
    let application = store::insert(conn, &id, new, &company, decide_by, now).await?;
    let effects = Effects::none()
        .event(event(TRIAL_APPLIED, &application)?)
        .job(expire_at(&application.id, decide_by));
    Ok(Ok(Recorded {
        application,
        effects,
    }))
}

/// Why `application` cannot be approved, or `None` when it can — and the company is then locked to
/// the end of the transaction, so a second approval for it waits and is refused.
///
/// The caller asks this before it holds a start, and [`approve`] writes what this allowed.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn refuse_approval(
    conn: &mut PgConnection,
    application: &Application,
    seller: &Seller,
    override_free_mail: bool,
) -> Result<Option<Refusal>> {
    if application.status != Status::Applied {
        return Ok(Some(Refusal::AlreadyDecided {
            status: application.status,
        }));
    }
    if application.free_mail && !override_free_mail {
        return Ok(Some(Refusal::FreeMail));
    }
    let provider = seller.provider_key();
    store::lock_key(
        conn,
        "trial-company",
        &format!("{provider}:{}", application.company_key),
    )
    .await?;
    if store::company_has_trial(conn, provider, &application.company_key).await? {
        return Ok(Some(Refusal::CompanyHasTrial {
            company_key: application.company_key.clone(),
        }));
    }
    Ok(None)
}

/// Where a decision was taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecidedBy {
    /// The seller, signed in.
    Console,
    /// A workspace credential.
    WorkspaceApi,
}

impl DecidedBy {
    /// The stored and wire spelling.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::Console => "console",
            Self::WorkspaceApi => "workspace_api",
        }
    }
}

/// How an approved trial's start was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    /// After what the listing has already sold, worked out again when the fee is paid.
    Queue {
        /// Where the queue ends now, the lead included.
        at: OffsetDateTime,
    },
    /// A start inside an operator window held for this application.
    OperatorSlot {
        /// The start.
        at: OffsetDateTime,
        /// When the window ends: paying later than that could not start the trial in it.
        window_end: OffsetDateTime,
    },
}

impl Start {
    /// The stored and wire spelling of how it was found.
    #[must_use]
    pub const fn basis(self) -> &'static str {
        match self {
            Self::Queue { .. } => "queue",
            Self::OperatorSlot { .. } => "operator_slot",
        }
    }

    /// The start.
    #[must_use]
    pub const fn at(self) -> OffsetDateTime {
        match self {
            Self::Queue { at } | Self::OperatorSlot { at, .. } => at,
        }
    }

    /// The last moment the fee can be paid: the deployment's window, and never past the end of the
    /// operator window that is held, because the hold is worth nothing after it.
    fn pay_by(self, policy: &TrialPolicy, now: OffsetDateTime) -> Result<OffsetDateTime> {
        let latest = now
            .checked_add(policy.pay_within)
            .ok_or_else(|| EverNowError::invalid("the payment deadline is out of range"))?;
        Ok(match self {
            Self::Queue { .. } => latest,
            Self::OperatorSlot { window_end, .. } => core::cmp::min(latest, window_end),
        })
    }
}

/// What an approval gives: where the trial starts, and how its hours are used from there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grant {
    /// The start.
    pub start: Start,
    /// Whether the seller sells hours that are used over time (D123): the trial is then hours too,
    /// usable for as long as the deployment's terms say. Otherwise it is one block from its start.
    pub over_time: bool,
}

/// Approves an application [`refuse_approval`] allowed: the start, the fee in force, how long its
/// hours can be used and the payment deadline are written down with the decision (FR-009).
///
/// # Errors
/// [`EverNowError::Conflict`] when the row was decided in between, which the locks make impossible
/// unless a caller skipped them; [`EverNowError::Upstream`] on storage failure.
pub async fn approve(
    conn: &mut PgConnection,
    application: &Application,
    seller: &Seller,
    grant: Grant,
    by: DecidedBy,
    policy: &TrialPolicy,
    now: OffsetDateTime,
) -> Result<Recorded> {
    let pay_by = grant.start.pay_by(policy, now)?;
    let approval = store::Approval {
        seller,
        start: grant.start,
        fee: policy.fee,
        valid_days: grant.over_time.then(|| policy.valid_days()),
        pay_by,
        by,
        override_free_mail: application.free_mail,
    };
    let application = store::approve(conn, &application.id, &approval, now)
        .await?
        .ok_or_else(|| EverNowError::conflict("this application was decided meanwhile"))?;
    let effects = Effects::none()
        .event(event(TRIAL_APPROVED, &application)?)
        .job(expire_at(&application.id, pay_by));
    Ok(Recorded {
        application,
        effects,
    })
}

/// Declines an application, with the seller's reason if they gave one.
///
/// # Errors
/// [`EverNowError::Invalid`] for a reason that is too long; [`EverNowError::Upstream`] on storage
/// failure. An application that is no longer open is the inner `Err`.
pub async fn decline(
    conn: &mut PgConnection,
    application: &Application,
    reason: Option<&str>,
    by: DecidedBy,
    now: OffsetDateTime,
) -> Result<core::result::Result<Recorded, Refusal>> {
    if application.status != Status::Applied {
        return Ok(Err(Refusal::AlreadyDecided {
            status: application.status,
        }));
    }
    let reason = optional(reason.map(str::to_owned), MAX_REASON, "the reason")
        .map_err(EverNowError::invalid)?;
    let application = store::decline(conn, &application.id, reason.as_deref(), by, now)
        .await?
        .ok_or_else(|| EverNowError::conflict("this application was decided meanwhile"))?;
    let effects = Effects::none().event(event(TRIAL_DECLINED, &application)?);
    Ok(Ok(Recorded {
        application,
        effects,
    }))
}

/// What the deadline job decided about one application.
#[derive(Debug, Clone)]
pub enum Expiry {
    /// It ran out. The caller applies the effects and releases the window it held.
    Due(Box<Recorded>),
    /// Its deadline has not come by the database's clock: run the job again then.
    Later(OffsetDateTime),
    /// Decided, paid or gone: nothing to do.
    Never,
}

/// Runs an application out when its deadline has passed (FR-010): an undecided one at `decide_by`,
/// an approved and unpaid one at `pay_by`. Safe to call at any time.
///
/// The database's clock alone decides, read after the lock: it is the clock the queue handed this
/// job out by, and a worker whose own clock runs ahead must not cut an applicant's time short.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn expire_due(conn: &mut PgConnection, id: &str) -> Result<Expiry> {
    let Some(application) = store::lock(conn, id).await? else {
        return Ok(Expiry::Never);
    };
    let (deadline, why) = match (application.status, application.pay_by) {
        (Status::Applied, _) => (application.decide_by, "not decided in time"),
        (Status::Approved, Some(pay_by)) => (pay_by, "not paid in time"),
        _ => return Ok(Expiry::Never),
    };
    let now = store::db_clock(conn).await?;
    if now < deadline {
        return Ok(Expiry::Later(deadline));
    }
    let Some(application) = store::expire(conn, id, now).await? else {
        return Ok(Expiry::Never);
    };
    let mut expired = event(TRIAL_EXPIRED, &application)?;
    expired.data["reason"] = json!(why);
    Ok(Expiry::Due(Box::new(Recorded {
        application,
        effects: Effects::none().event(expired),
    })))
}

/// Why the fee of an application cannot be paid (FR-011). Nothing was charged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaymentRefusal {
    /// It is not approved, or no longer.
    NotApproved {
        /// Where it stands.
        status: Status,
    },
    /// The time to pay has passed.
    Late,
}

impl PaymentRefusal {
    /// The machine-readable code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::NotApproved { .. } => "trial_not_approved",
            Self::Late => "trial_payment_late",
        }
    }

    /// The sentence a person reads.
    #[must_use]
    pub fn sentence(self) -> String {
        match self {
            Self::NotApproved {
                status: Status::Applied,
            } => "the seller has not decided on this trial yet, so there is nothing to pay"
                .to_owned(),
            Self::NotApproved {
                status: Status::Paid | Status::Started | Status::Ended,
            } => "this trial is already paid".to_owned(),
            Self::NotApproved { status } => {
                format!(
                    "this application is {}, so there is nothing to pay",
                    status.token()
                )
            }
            Self::Late => {
                "the time to pay for this trial has passed. Apply again to ask for another start"
                    .to_owned()
            }
        }
    }
}

/// Why the fee of `application` cannot be paid at `now`, or `None` when it can.
///
/// Asked when the payment is opened and again, under the application's lock, when it has gone
/// through: an approval can run out, or be paid by another tab, while the applicant types a card
/// number.
#[must_use]
pub fn refuse_payment(application: &Application, now: OffsetDateTime) -> Option<PaymentRefusal> {
    if application.status != Status::Approved {
        return Some(PaymentRefusal::NotApproved {
            status: application.status,
        });
    }
    application
        .pay_by
        .is_none_or(|pay_by| now >= pay_by)
        .then_some(PaymentRefusal::Late)
}

/// Marks an application paid, by the slot its fee bought (FR-014), with the start that slot really
/// has: a queue can have grown since the approval showed one. `None` keeps the approval's.
///
/// # Errors
/// [`EverNowError::Conflict`] when it is not approved, which the caller's lock makes impossible;
/// [`EverNowError::Upstream`] on storage failure.
pub async fn paid(
    conn: &mut PgConnection,
    application: &Application,
    sale_ref: &str,
    starts_at: Option<OffsetDateTime>,
    now: OffsetDateTime,
) -> Result<Application> {
    store::paid(conn, &application.id, sale_ref, starts_at, now)
        .await?
        .ok_or_else(|| EverNowError::conflict("this application is no longer waiting for payment"))
}

/// Marks a paid application started. Nothing changes for one that is not paid, so a job that runs
/// twice, or after the trial ended, is harmless.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn started(conn: &mut PgConnection, id: &str) -> Result<()> {
    store::advance(conn, id, &[Status::Paid], Status::Started)
        .await
        .map(drop)
}

/// Marks a paid application ended, whether or not its start was recorded.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn ended(conn: &mut PgConnection, id: &str) -> Result<()> {
    store::advance(conn, id, &[Status::Paid, Status::Started], Status::Ended)
        .await
        .map(drop)
}

/// Marks a paid application cancelled by its seller (FR-016). The company may apply again: the trial
/// it had was never given.
///
/// # Errors
/// [`EverNowError::Conflict`] when it is not paid; [`EverNowError::Upstream`] on storage failure.
pub async fn cancelled(conn: &mut PgConnection, id: &str) -> Result<Application> {
    store::advance(conn, id, &[Status::Paid], Status::Cancelled)
        .await?
        .ok_or_else(|| EverNowError::conflict("only a paid trial can be cancelled"))
}

/// Runs out an application whose payment the rail declined after it was marked paid. No money moved,
/// so the company may apply again. `None` when it was not paid.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn payment_declined(conn: &mut PgConnection, id: &str) -> Result<Option<Recorded>> {
    let paid = [Status::Paid, Status::Started, Status::Ended];
    let Some(application) = store::advance(conn, id, &paid, Status::Expired).await? else {
        return Ok(None);
    };
    let mut expired = event(TRIAL_EXPIRED, &application)?;
    expired.data["reason"] = json!("its payment was declined");
    Ok(Some(Recorded {
        application,
        effects: Effects::none().event(expired),
    }))
}

/// The deadline job for one application.
fn expire_at(id: &str, at: OffsetDateTime) -> JobSpec {
    JobSpec::at(EXPIRE_JOB, json!({ "application": id }), at)
}

/// The event for the state an application is in, as `contracts/events/trial.*.v1.schema.json`
/// publishes it. The seller's own facts are null here and filled by the composition root.
fn event(event_type: &str, application: &Application) -> Result<PendingEvent> {
    let fee = application.fee.map(
        |fee: Money| json!({ "amount_minor": fee.minor(), "currency": fee.currency().code() }),
    );
    Ok(PendingEvent::new(
        format!("seller/{}", application.seller_handle),
        event_type,
        json!({
            "schema_version": TRIAL_SCHEMA_VERSION,
            "application_id": application.id,
            "status": application.status.token(),
            "seller_handle": application.seller_handle,
            "workspace_id": application.workspace_id,
            "provider_ref": Value::Null,
            "ever_ops_link": Value::Null,
            "kind": Value::Null,
            "requested_members": application.answers.requested_members,
            "buyer": application.buyer_account,
            "work_email": application.work_email,
            "company": application.answers.company,
            "company_key": application.company_key,
            "website": application.answers.website,
            "repo_urls": application.answers.repo_urls,
            "tools": application.answers.tools,
            "what_they_want_to_do": application.answers.what_they_want_to_do,
            "proposed_start": wire(application.proposed_start)?,
            "scheduled_start": wire(application.scheduled_start)?,
            "hours": application.hours,
            "valid_days": application.valid_days,
            "fee": fee,
            "pay_by": wire(application.pay_by)?,
            "decided_by": application.decided_by,
            "reason": application.decline_reason,
            // The rail's view of the card: there is no card before a payment.
            "risk": Value::Null,
            "created_at": wire(Some(application.created_at))?,
        }),
    ))
}

/// An instant on the wire.
fn wire(at: Option<OffsetDateTime>) -> Result<Option<String>> {
    at.map(|at| at.format(&Rfc3339))
        .transpose()
        .map_err(|error| EverNowError::internal(error.to_string()))
}

/// The trials plugin.
#[derive(Debug, Default)]
pub struct TrialsPlugin;

impl TrialsPlugin {
    /// Builds the plugin.
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

#[async_trait::async_trait]
impl Plugin for TrialsPlugin {
    fn manifest(&self) -> &'static PluginManifest {
        &MANIFEST
    }

    fn migrations(&self) -> Option<MigrationSet> {
        Some(MigrationSet {
            schema: "p_trials",
            migrations: MIGRATIONS,
        })
    }

    async fn init(&self, _cx: &PluginContext) -> PluginResult<()> {
        Ok(())
    }

    fn register(&self, _registrar: &mut Registrar<'_>) -> PluginResult<Vec<Registration>> {
        Ok(vec![])
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Answers, Capability, MANIFEST, MAX_REPOS, MAX_TOOLS, MAX_WANTS, OffsetDateTime, Seller,
        Start, TrialPolicy,
    };
    use time::Duration;

    fn answers() -> Answers {
        Answers {
            what_they_want_to_do: "Port our billing worker.".to_owned(),
            ..Answers::default()
        }
    }

    #[test]
    fn trials_cannot_move_money() {
        assert!(!MANIFEST.grants(Capability::MoneyPropose));
        assert_eq!(MANIFEST.privileged().count(), 0);
        // The control: the manifest does grant something.
        assert!(MANIFEST.grants(Capability::DbOwnSchema));
    }

    #[test]
    fn answers_are_trimmed_and_an_empty_one_is_no_answer() {
        let checked = Answers {
            company: Some("  Acme  ".to_owned()),
            website: Some("   ".to_owned()),
            repo_urls: vec![" https://code.example.test/app ".to_owned(), String::new()],
            tools: vec!["rust".to_owned(), "  ".to_owned()],
            what_they_want_to_do: "  Port it.  ".to_owned(),
            requested_members: Some(vec!["@Ana".to_owned(), " ".to_owned(), "ana".to_owned()]),
        }
        .checked()
        .unwrap();
        assert_eq!(checked.company.as_deref(), Some("Acme"));
        assert_eq!(checked.website, None);
        assert_eq!(checked.repo_urls, vec!["https://code.example.test/app"]);
        assert_eq!(checked.tools, vec!["rust"]);
        assert_eq!(checked.what_they_want_to_do, "Port it.");
        assert_eq!(checked.requested_members, Some(vec!["ana".to_owned()]));
    }

    #[test]
    fn each_limit_is_refused_by_name_and_met_exactly() {
        let full = Answers {
            what_they_want_to_do: "é".repeat(MAX_WANTS),
            repo_urls: vec!["https://code.example.test/a".to_owned(); MAX_REPOS],
            tools: vec!["rust".to_owned(); MAX_TOOLS],
            ..answers()
        };
        assert!(full.clone().checked().is_ok());

        let mut long = full.clone();
        long.what_they_want_to_do.push('é');
        assert!(long.checked().unwrap_err().contains("2000"));
        let mut repos = full.clone();
        repos
            .repo_urls
            .push("https://code.example.test/b".to_owned());
        assert!(repos.checked().unwrap_err().contains("repositories"));
        let mut tools = full;
        tools.tools.push("go".to_owned());
        assert!(tools.checked().unwrap_err().contains("tools"));

        let mut silent = answers();
        silent.what_they_want_to_do = "  ".to_owned();
        assert!(silent.checked().is_err());
    }

    #[test]
    fn only_a_web_address_is_stored_as_one() {
        for refused in [
            "javascript:alert(1)",
            "data:text/html,x",
            "acme.io",
            "https://not an address",
            "https://",
            "https:///acme.io",
            "https://acme",
        ] {
            let mut asked = answers();
            asked.website = Some(refused.to_owned());
            assert!(asked.checked().is_err(), "{refused}");
            let mut repo = answers();
            repo.repo_urls = vec![refused.to_owned()];
            assert!(repo.checked().is_err(), "{refused}");
        }
        let mut asked = answers();
        asked.website = Some("HTTPS://acme.io".to_owned());
        assert!(asked.checked().is_ok());
    }

    #[test]
    fn the_rule_counts_against_the_workspace_or_the_seller_without_one() {
        let mut seller = Seller {
            handle: "ana".to_owned(),
            workspace_id: None,
        };
        assert_eq!(seller.provider_key(), "ana");
        seller.workspace_id = Some("01WORKSPACE".to_owned());
        assert_eq!(seller.provider_key(), "01WORKSPACE");
    }

    #[test]
    fn a_held_window_ends_the_time_to_pay_and_a_queue_does_not() {
        let policy = TrialPolicy::defaults();
        let now = OffsetDateTime::UNIX_EPOCH;
        let soon = Start::OperatorSlot {
            at: now + Duration::hours(2),
            window_end: now + Duration::hours(10),
        };
        assert_eq!(
            soon.pay_by(&policy, now).unwrap(),
            now + Duration::hours(10)
        );
        let far = Start::OperatorSlot {
            at: now + Duration::days(9),
            window_end: now + Duration::days(10),
        };
        assert_eq!(far.pay_by(&policy, now).unwrap(), now + Duration::hours(48));
        let queue = Start::Queue { at: now };
        assert_eq!(
            queue.pay_by(&policy, now).unwrap(),
            now + Duration::hours(48)
        );
    }
}

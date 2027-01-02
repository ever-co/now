// SPDX-License-Identifier: Apache-2.0
//! Persistence for trial applications, inside the caller's transaction.

use ever_now_core::{Currency, EverNowError, Money, Result};
use sqlx::{PgConnection, Row as _, postgres::PgRow};
use time::OffsetDateTime;

use crate::{Answers, DecidedBy, NewApplication, Seller, Start, company::Company};

/// Every storage failure in this plugin wears the same face.
fn upstream(error: impl core::fmt::Display) -> EverNowError {
    EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}

/// Where an application stands (spec 040, the state machine).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Waiting for the seller.
    Applied,
    /// Approved, waiting for the fee.
    Approved,
    /// Declined by the seller.
    Declined,
    /// Undecided or unpaid at its deadline.
    Expired,
    /// The fee is paid and the start is ahead.
    Paid,
    /// The trial is running.
    Started,
    /// The trial is over.
    Ended,
    /// Cancelled by the seller before it started, and refunded.
    Cancelled,
}

impl Status {
    /// Every state, in the order an application can meet them.
    pub const ALL: [Self; 8] = [
        Self::Applied,
        Self::Approved,
        Self::Declined,
        Self::Expired,
        Self::Paid,
        Self::Started,
        Self::Ended,
        Self::Cancelled,
    ];

    /// The stored and wire spelling.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::Approved => "approved",
            Self::Declined => "declined",
            Self::Expired => "expired",
            Self::Paid => "paid",
            Self::Started => "started",
            Self::Ended => "ended",
            Self::Cancelled => "cancelled",
        }
    }

    /// Parses the stored or wire spelling; `None` for anything else.
    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|status| status.token() == token)
    }
}

/// One application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Application {
    /// The application's id.
    pub id: String,
    /// The seller asked.
    pub seller_handle: String,
    /// The workspace that owned the seller's account, when one did.
    pub workspace_id: Option<String>,
    /// The applicant's account.
    pub buyer_account: String,
    /// The address they signed in with.
    pub work_email: String,
    /// Their company: its registrable domain, or the address at a free mail provider.
    pub company_key: String,
    /// Whether the address is at a free mail provider.
    pub free_mail: bool,
    /// What they wrote.
    pub answers: Answers,
    /// How many hours the trial lasts.
    pub hours: i16,
    /// Where it stands.
    pub status: Status,
    /// The start the applicant was shown.
    pub proposed_start: Option<OffsetDateTime>,
    /// The start the seller approved.
    pub scheduled_start: Option<OffsetDateTime>,
    /// How that start was found ([`Start::basis`]).
    pub start_basis: Option<String>,
    /// The fee, frozen at approval.
    pub fee: Option<Money>,
    /// For how many days from its start its hours can be used, frozen with the fee; `None` for a
    /// trial of one block of time.
    pub valid_days: Option<i16>,
    /// When an undecided application runs out.
    pub decide_by: OffsetDateTime,
    /// When an approved, unpaid one does.
    pub pay_by: Option<OffsetDateTime>,
    /// Where it was decided ([`DecidedBy::token`]).
    pub decided_by: Option<String>,
    /// When.
    pub decided_at: Option<OffsetDateTime>,
    /// The seller's reason for declining.
    pub decline_reason: Option<String>,
    /// When it was made.
    pub created_at: OffsetDateTime,
}

/// What an approval writes.
pub(crate) struct Approval<'a> {
    pub(crate) seller: &'a Seller,
    pub(crate) start: Start,
    pub(crate) fee: Money,
    pub(crate) valid_days: Option<i16>,
    pub(crate) pay_by: OffsetDateTime,
    pub(crate) by: DecidedBy,
    pub(crate) override_free_mail: bool,
}

/// The columns [`application`] reads, as a literal the statements below are joined with: `sqlx`
/// takes only static SQL, so a formatted column list is not an option.
macro_rules! columns {
    () => {
        "id, seller_handle, workspace_id, buyer_account, work_email, company_key, free_mail,
         company, website, repo_urls, tools, what_they_want_to_do, requested_members, hours,
         status, proposed_start, scheduled_start, start_basis, fee_minor, fee_currency, decide_by,
         pay_by, decided_by, decided_at, decline_reason, created_at, valid_days"
    };
}

fn application(row: &PgRow) -> Result<Application> {
    let status: String = row.try_get("status").map_err(upstream)?;
    let fee_minor: Option<i64> = row.try_get("fee_minor").map_err(upstream)?;
    let fee_currency: Option<String> = row.try_get("fee_currency").map_err(upstream)?;
    let fee = match (fee_minor, fee_currency) {
        (Some(minor), Some(code)) => Some(Money::from_minor(minor, Currency::from_code(&code)?)),
        _ => None,
    };
    Ok(Application {
        id: row.try_get("id").map_err(upstream)?,
        seller_handle: row.try_get("seller_handle").map_err(upstream)?,
        workspace_id: row.try_get("workspace_id").map_err(upstream)?,
        buyer_account: row.try_get("buyer_account").map_err(upstream)?,
        work_email: row.try_get("work_email").map_err(upstream)?,
        company_key: row.try_get("company_key").map_err(upstream)?,
        free_mail: row.try_get("free_mail").map_err(upstream)?,
        answers: Answers {
            company: row.try_get("company").map_err(upstream)?,
            website: row.try_get("website").map_err(upstream)?,
            repo_urls: row.try_get("repo_urls").map_err(upstream)?,
            tools: row.try_get("tools").map_err(upstream)?,
            what_they_want_to_do: row.try_get("what_they_want_to_do").map_err(upstream)?,
            requested_members: row.try_get("requested_members").map_err(upstream)?,
        },
        hours: row.try_get("hours").map_err(upstream)?,
        status: Status::parse(&status).ok_or_else(|| {
            EverNowError::internal(format!("an application has the unknown status `{status}`"))
        })?,
        proposed_start: row.try_get("proposed_start").map_err(upstream)?,
        scheduled_start: row.try_get("scheduled_start").map_err(upstream)?,
        start_basis: row.try_get("start_basis").map_err(upstream)?,
        fee,
        valid_days: row.try_get("valid_days").map_err(upstream)?,
        decide_by: row.try_get("decide_by").map_err(upstream)?,
        pay_by: row.try_get("pay_by").map_err(upstream)?,
        decided_by: row.try_get("decided_by").map_err(upstream)?,
        decided_at: row.try_get("decided_at").map_err(upstream)?,
        decline_reason: row.try_get("decline_reason").map_err(upstream)?,
        created_at: row.try_get("created_at").map_err(upstream)?,
    })
}

/// The database's clock now, read fresh after whatever lock the caller waited for.
pub(crate) async fn db_clock(conn: &mut PgConnection) -> Result<OffsetDateTime> {
    sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&mut *conn)
        .await
        .map_err(upstream)
}

/// Serialises every transaction that names the same `(class, key)`, to its end.
pub(crate) async fn lock_key(conn: &mut PgConnection, class: &str, key: &str) -> Result<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("{class}:{key}"))
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    Ok(())
}

/// One application, as it stands.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn read(conn: &mut PgConnection, id: &str) -> Result<Option<Application>> {
    sqlx::query(concat!(
        "SELECT ",
        columns!(),
        " FROM p_trials.application WHERE id = $1"
    ))
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?
    .as_ref()
    .map(application)
    .transpose()
}

/// One application, locked for the rest of the transaction.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn lock(conn: &mut PgConnection, id: &str) -> Result<Option<Application>> {
    sqlx::query(concat!(
        "SELECT ",
        columns!(),
        " FROM p_trials.application WHERE id = $1 FOR UPDATE"
    ))
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?
    .as_ref()
    .map(application)
    .transpose()
}

/// The applicant's undecided application with this seller, if there is one.
pub(crate) async fn open_of(
    conn: &mut PgConnection,
    seller: &str,
    buyer: &str,
) -> Result<Option<Application>> {
    sqlx::query(concat!(
        "SELECT ",
        columns!(),
        " FROM p_trials.application
          WHERE seller_handle = $1 AND buyer_account = $2 AND status = 'applied'"
    ))
    .bind(seller)
    .bind(buyer)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?
    .as_ref()
    .map(application)
    .transpose()
}

/// Whether the company holds the one trial it may have with this provider.
pub(crate) async fn company_has_trial(
    conn: &mut PgConnection,
    provider: &str,
    company_key: &str,
) -> Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM p_trials.application
                         WHERE provider_key = $1 AND company_key = $2
                           AND status IN ('approved', 'paid', 'started', 'ended'))",
    )
    .bind(provider)
    .bind(company_key)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)
}

/// How many applications the account has sent since `since`.
pub(crate) async fn sent_since(
    conn: &mut PgConnection,
    buyer: &str,
    since: OffsetDateTime,
) -> Result<i64> {
    sqlx::query_scalar(
        "SELECT count(*) FROM p_trials.application WHERE buyer_account = $1 AND created_at > $2",
    )
    .bind(buyer)
    .bind(since)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)
}

/// Writes a new application.
pub(crate) async fn insert(
    conn: &mut PgConnection,
    id: &str,
    new: &NewApplication,
    company: &Company,
    decide_by: OffsetDateTime,
    now: OffsetDateTime,
) -> Result<Application> {
    let answers = &new.answers;
    let row = sqlx::query(concat!(
        "INSERT INTO p_trials.application
             (id, seller_handle, workspace_id, provider_key, buyer_account, work_email, company_key,
              free_mail, company, website, repo_urls, tools, what_they_want_to_do,
              requested_members, hours, proposed_start, decide_by, created_at, updated_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18,
                 $18)
      RETURNING ",
        columns!()
    ))
    .bind(id)
    .bind(&new.seller.handle)
    .bind(&new.seller.workspace_id)
    .bind(new.seller.provider_key())
    .bind(&new.buyer_account)
    .bind(&new.work_email)
    .bind(&company.key)
    .bind(company.free_mail)
    .bind(&answers.company)
    .bind(&answers.website)
    .bind(&answers.repo_urls)
    .bind(&answers.tools)
    .bind(&answers.what_they_want_to_do)
    .bind(&answers.requested_members)
    .bind(new.hours)
    .bind(new.proposed_start)
    .bind(decide_by)
    .bind(now)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)?;
    application(&row)
}

/// Moves an undecided application to `approved`. The seller's workspace is written again with it:
/// an account may have joined or left one since the application, and the rule counts against
/// whoever decides.
pub(crate) async fn approve(
    conn: &mut PgConnection,
    id: &str,
    approval: &Approval<'_>,
    now: OffsetDateTime,
) -> Result<Option<Application>> {
    sqlx::query(concat!(
        "UPDATE p_trials.application
            SET status = 'approved', workspace_id = $2, provider_key = $3, scheduled_start = $4,
                start_basis = $5, fee_minor = $6, fee_currency = $7, pay_by = $8, decided_by = $9,
                decided_at = $10, override_free_mail = $11, valid_days = $12, updated_at = $10
          WHERE id = $1 AND status = 'applied'
      RETURNING ",
        columns!()
    ))
    .bind(id)
    .bind(&approval.seller.workspace_id)
    .bind(approval.seller.provider_key())
    .bind(approval.start.at())
    .bind(approval.start.basis())
    .bind(approval.fee.minor())
    .bind(approval.fee.currency().code())
    .bind(approval.pay_by)
    .bind(approval.by.token())
    .bind(now)
    .bind(approval.override_free_mail)
    .bind(approval.valid_days)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?
    .as_ref()
    .map(application)
    .transpose()
}

/// Moves an undecided application to `declined`.
pub(crate) async fn decline(
    conn: &mut PgConnection,
    id: &str,
    reason: Option<&str>,
    by: DecidedBy,
    now: OffsetDateTime,
) -> Result<Option<Application>> {
    sqlx::query(concat!(
        "UPDATE p_trials.application
            SET status = 'declined', decline_reason = $2, decided_by = $3, decided_at = $4,
                updated_at = $4
          WHERE id = $1 AND status = 'applied'
      RETURNING ",
        columns!()
    ))
    .bind(id)
    .bind(reason)
    .bind(by.token())
    .bind(now)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?
    .as_ref()
    .map(application)
    .transpose()
}

/// Runs out an application nobody decided or paid.
pub(crate) async fn expire(
    conn: &mut PgConnection,
    id: &str,
    now: OffsetDateTime,
) -> Result<Option<Application>> {
    sqlx::query(concat!(
        "UPDATE p_trials.application SET status = 'expired', updated_at = $2
          WHERE id = $1 AND status IN ('applied', 'approved')
      RETURNING ",
        columns!()
    ))
    .bind(id)
    .bind(now)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?
    .as_ref()
    .map(application)
    .transpose()
}

/// Marks an approved application paid, by the slot its payment bought.
pub(crate) async fn paid(
    conn: &mut PgConnection,
    id: &str,
    sale_ref: &str,
    starts_at: Option<OffsetDateTime>,
    now: OffsetDateTime,
) -> Result<Option<Application>> {
    sqlx::query(concat!(
        "UPDATE p_trials.application
            SET status = 'paid', sale_ref = $2, scheduled_start = COALESCE($3, scheduled_start),
                updated_at = $4
          WHERE id = $1 AND status = 'approved'
      RETURNING ",
        columns!()
    ))
    .bind(id)
    .bind(sale_ref)
    .bind(starts_at)
    .bind(now)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?
    .as_ref()
    .map(application)
    .transpose()
}

/// Moves a paid application on, from any status in `from`.
pub(crate) async fn advance(
    conn: &mut PgConnection,
    id: &str,
    from: &[Status],
    to: Status,
) -> Result<Option<Application>> {
    let from: Vec<&str> = from.iter().map(|status| status.token()).collect();
    sqlx::query(concat!(
        "UPDATE p_trials.application SET status = $3, updated_at = now()
          WHERE id = $1 AND status = ANY($2)
      RETURNING ",
        columns!()
    ))
    .bind(id)
    .bind(&from)
    .bind(to.token())
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?
    .as_ref()
    .map(application)
    .transpose()
}

/// The applications sent to any of `sellers`, newest first; only those in `status` when it is given,
/// and only older than the application `before` when that is.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn for_sellers(
    conn: &mut PgConnection,
    sellers: &[String],
    status: Option<Status>,
    before: Option<&str>,
    limit: i64,
) -> Result<Vec<Application>> {
    sqlx::query(concat!(
        "SELECT ",
        columns!(),
        " FROM p_trials.application
          WHERE seller_handle = ANY($1)
            AND ($2::TEXT IS NULL OR status = $2)
            AND ($3::TEXT IS NULL OR (created_at, id) <
                 (SELECT created_at, id FROM p_trials.application WHERE id = $3))
          ORDER BY created_at DESC, id DESC
          LIMIT $4"
    ))
    .bind(sellers)
    .bind(status.map(Status::token))
    .bind(before)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?
    .iter()
    .map(application)
    .collect()
}

/// What waits on one account: the applications its seller has to answer, and the approved ones it
/// has to pay for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Waiting {
    /// Sent to this seller, undecided, and still inside the time to decide.
    pub to_decide: i64,
    /// Sent by this account, approved, and still inside the time to pay.
    pub to_pay: i64,
}

/// Counts what waits on `account`, who sells as `seller` when they have a handle.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn waiting(
    conn: &mut PgConnection,
    account: &str,
    seller: Option<&str>,
    now: OffsetDateTime,
) -> Result<Waiting> {
    let row = sqlx::query(
        "SELECT count(*) FILTER (WHERE seller_handle = $2 AND status = 'applied' AND decide_by > $3)
                  AS to_decide,
                count(*) FILTER (WHERE buyer_account = $1 AND status = 'approved' AND pay_by > $3)
                  AS to_pay
           FROM p_trials.application
          WHERE buyer_account = $1 OR seller_handle = $2",
    )
    .bind(account)
    .bind(seller)
    .bind(now)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(Waiting {
        to_decide: row.try_get("to_decide").map_err(upstream)?,
        to_pay: row.try_get("to_pay").map_err(upstream)?,
    })
}

/// The applications an account sent, newest first.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn for_applicant(
    conn: &mut PgConnection,
    buyer: &str,
    limit: i64,
) -> Result<Vec<Application>> {
    sqlx::query(concat!(
        "SELECT ",
        columns!(),
        " FROM p_trials.application
          WHERE buyer_account = $1
          ORDER BY created_at DESC, id DESC
          LIMIT $2"
    ))
    .bind(buyer)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?
    .iter()
    .map(application)
    .collect()
}

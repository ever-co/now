// SPDX-License-Identifier: Apache-2.0
//! A client for Gauzy's manual time API (spec 041 FR-012).
//!
//! # What this crate is, and what it deliberately is not
//!
//! The calls a seller-level time feed needs — the refresh exchange, the organisation's employees,
//! the caller's own permissions, the employee's existing time over a window, and create, update and
//! soft-delete of a manual time log — typed, with Gauzy's answers sorted into the outcomes a writer
//! has to treat differently ([`GauzyError`]). It has **no Ever Now dependency**: Ever Ops is meant
//! to reuse it (off by default there), so nothing here knows about slots, records or a
//! database.
//!
//! It is also not where idempotency lives. Gauzy's create input has no external id, so Gauzy cannot
//! deduplicate a create, and a client cannot either — the caller's own key-to-time-log map is the
//! only thing that can (the Ever Now plugin's `p_gauzy.record`).
//!
//! # A seller's URL is a security boundary
//!
//! [`reach`] decides where a request may go: the URL judged parsed, address literals and every
//! resolved address checked against the private ranges, no redirects, no proxy. A reply is read to
//! at most [`MAX_BODY`] bytes, and an error carries only Gauzy's own Nest-shaped `message`, bounded
//! and stripped of control characters — never a raw body, which could be anything a misdirected
//! request reached.
//!
//! # Tokens never reach a log
//!
//! Every token travels as a [`Secret`], whose `Debug` prints a placeholder, and this crate has no
//! logging dependency at all — an error carries Gauzy's own message and a status, never a header
//! or a body this client sent.
//!
//! # Gauzy facts this client is written against
//!
//! Read from `ever-co/ever-gauzy` (`packages/core/src/lib/time-tracking/time-log/`, `auth/`,
//! `role-permission/`, `employee/`): `POST /api/timesheet/time-log` (`ALLOW_MANUAL_TIME`),
//! `PUT /api/timesheet/time-log/{id}` (`ALLOW_MODIFY_TIME`) and `DELETE /api/timesheet/time-log`
//! with `logIds` in the query (`ALLOW_DELETE_TIME`; soft unless `forceDelete`), all behind a user
//! JWT and the `Tenant-Id` header; logging time for an employee who is not the caller needs
//! `CHANGE_SELECTED_EMPLOYEE` (`ManagedEmployeeService.canManageEmployee`); `GET
//! /api/timesheet/time-log/conflict` lists an employee's logs over a window — the very query Gauzy
//! runs before it deletes overlapped time; `POST /api/auth/refresh-token` ROTATES the refresh
//! token, so the caller must keep the new one; `GET /api/role-permissions/me`; `GET /api/employee`.

#[cfg(feature = "fake")]
pub mod fake;
pub mod reach;

use core::fmt;
use core::time::Duration;
use std::collections::HashSet;

use serde::{Deserialize, Serialize};

pub use crate::reach::{Reach, Transport};

/// Gauzy's `TimeLogType.MANUAL`.
pub const LOG_TYPE_MANUAL: &str = "MANUAL";
/// The `TimeLogSourceEnum` value this product's time logs carry: `BROWSER`, Gauzy's `WEB_TIMER`.
/// Every Gauzy version accepts it, and Gauzy labels it as web time, which is what a sale made on the
/// web is. The connector finds its own logs by the ids it stored, never by this value, so a log of
/// another source is never mistaken for one of ours.
pub const TIME_LOG_SOURCE: &str = "BROWSER";
/// The permission a manual create needs.
pub const ALLOW_MANUAL_TIME: &str = "ALLOW_MANUAL_TIME";
/// The permission an update needs.
pub const ALLOW_MODIFY_TIME: &str = "ALLOW_MODIFY_TIME";
/// The permission a (soft) delete needs.
pub const ALLOW_DELETE_TIME: &str = "ALLOW_DELETE_TIME";
/// The permission to log time for an employee who is not the caller — the connector user logs
/// time for every mapped employee (FR-010).
pub const CHANGE_SELECTED_EMPLOYEE: &str = "CHANGE_SELECTED_EMPLOYEE";

/// The largest reply this client reads. Gauzy's answers here are a page of employees or a log id;
/// anything larger is not Gauzy answering these calls.
pub const MAX_BODY: usize = 1024 * 1024;
/// How much of an error reply is read for its message.
const ERROR_BODY: usize = 64 * 1024;
/// The longest piece of Gauzy's own wording an error keeps.
const MESSAGE_LIMIT: usize = 200;

/// The timeout every call made through a [`Transport`] has.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(20);

/// A token. Its `Debug` prints a placeholder, so a token cannot reach a log by way of an error, a
/// struct dump or a format string. Deserialises from a plain string, so a request body can carry
/// one without the token ever being an ordinary `String` field.
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    /// Wraps a token.
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The token itself, for the one place that sends it.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Secret(<redacted>)")
    }
}

/// A refresh exchange's answer: a fresh access token, and the refresh token that REPLACES the one
/// spent (Gauzy rotates it, so the old one must not be used again).
#[derive(Debug, Clone)]
pub struct TokenPair {
    /// The access token (a user JWT).
    pub access: Secret,
    /// The new refresh token.
    pub refresh: Secret,
}

/// One employee of the organisation, as the connection test lists them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Employee {
    /// Gauzy's employee UUID.
    pub id: String,
    /// The employee's name when Gauzy sends one.
    pub name: Option<String>,
}

/// How many employees one page of [`Client::list_employees`] asks Gauzy for.
pub const EMPLOYEE_PAGE: usize = 100;
/// How many employees [`Client::list_employees`] reads at most. A console draws every listed
/// employee in each mapping form, so the list is bounded; past it, the listing says it is not
/// complete, and the console takes a typed id for anyone else.
pub const EMPLOYEES_MAX: usize = 500;
/// How many pages [`Client::list_employees`] asks for at most, whatever each answers: a Gauzy with a
/// small page limit of its own still reaches [`EMPLOYEES_MAX`], and one that answers a page at a
/// time forever does not hold the caller.
pub const EMPLOYEE_PAGES: usize = 25;

/// The organisation's employees as far as they were read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmployeeList {
    /// The employees, in Gauzy's order, each once.
    pub employees: Vec<Employee>,
    /// Gauzy's own count of them, when it sends one.
    pub total: Option<usize>,
    /// Whether every employee Gauzy counts is in [`Self::employees`] (with no count: whether the
    /// last page read was a short one).
    pub complete: bool,
}

/// A time log Gauzy already holds for an employee, as the conflict listing answers it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExistingLog {
    /// Gauzy's time-log UUID.
    pub id: String,
    /// RFC 3339.
    pub started_at: String,
    /// RFC 3339, absent for a timer still running.
    #[serde(default)]
    pub stopped_at: Option<String>,
}

/// The body of a manual create or update.
///
/// `log_type` and `source` are always [`LOG_TYPE_MANUAL`] and [`TIME_LOG_SOURCE`]: a caller cannot
/// report time under another system's name through this crate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimeLogInput {
    /// The tenant (also sent as the `Tenant-Id` header).
    pub tenant_id: String,
    /// The organisation.
    pub organization_id: String,
    /// Whose time this is.
    pub employee_id: String,
    /// The project, when one is mapped.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// RFC 3339, UTC.
    pub started_at: String,
    /// RFC 3339, UTC.
    pub stopped_at: String,
    /// The log's description.
    pub description: String,
    /// The log's reason.
    pub reason: String,
    /// Always true for sold time.
    pub is_billable: bool,
    /// [`LOG_TYPE_MANUAL`].
    pub log_type: &'static str,
    /// [`TIME_LOG_SOURCE`].
    pub source: &'static str,
}

impl TimeLogInput {
    /// A manual, billable log under the Ever Now source.
    #[must_use]
    pub fn manual(
        tenant_id: impl Into<String>,
        organization_id: impl Into<String>,
        employee_id: impl Into<String>,
        project_id: Option<String>,
        (started_at, stopped_at): (String, String),
        description: impl Into<String>,
        reason: impl Into<String>,
    ) -> Self {
        Self {
            tenant_id: tenant_id.into(),
            organization_id: organization_id.into(),
            employee_id: employee_id.into(),
            project_id,
            started_at,
            stopped_at,
            description: description.into(),
            reason: reason.into(),
            is_billable: true,
            log_type: LOG_TYPE_MANUAL,
            source: TIME_LOG_SOURCE,
        }
    }
}

/// A time log as Gauzy answers a create or an update: its id is all a caller keeps.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TimeLog {
    /// Gauzy's time-log UUID.
    pub id: String,
}

/// How a Gauzy call failed — the outcomes a writer treats differently.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GauzyError {
    /// `5xx`, `408`, `429`, a timeout, or no connection at all: worth retrying later, unchanged.
    #[error("Gauzy is unavailable: {0}")]
    Unavailable(String),
    /// `401`: the token is not accepted. A writer refreshes once, then asks for new credentials.
    #[error("Gauzy did not accept the connector user's token")]
    Unauthorized,
    /// Any other `4xx` (and a redirect, which is never followed): Gauzy refused this request, with
    /// its own words. Retrying it unchanged would be refused again.
    #[error("Gauzy refused the request ({status}): {message}")]
    Rejected {
        /// The HTTP status.
        status: u16,
        /// Gauzy's message, bounded.
        message: String,
    },
    /// The address is one this client does not call ([`reach`]).
    #[error("{0}")]
    Blocked(String),
    /// A `2xx` whose body is not what Gauzy documents, or larger than [`MAX_BODY`].
    #[error("Gauzy answered something this client cannot read: {0}")]
    Unreadable(String),
}

/// The client. Cheap to clone; connections are pooled in its [`Transport`].
#[derive(Debug, Clone)]
pub struct Client {
    transport: Transport,
    base: reqwest::Url,
}

/// Whether `id` looks like the UUID Gauzy mints — the one value this client puts in a path.
fn is_gauzy_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

impl Client {
    /// A client for the Gauzy at `api_url` (its origin, with or without `/api`) over `transport`.
    ///
    /// # Errors
    /// [`GauzyError::Blocked`] with the sentence [`reach::check_url`] gives for a URL the transport's
    /// reach does not allow.
    pub fn new(api_url: &str, transport: &Transport) -> Result<Self, GauzyError> {
        let base = reach::check_url(api_url, transport.reach()).map_err(GauzyError::Blocked)?;
        Ok(Self {
            transport: transport.clone(),
            base,
        })
    }

    /// The base every route is joined to, ending in `/api`.
    #[must_use]
    pub fn api_base(&self) -> &str {
        self.base.as_str()
    }

    /// `{base}/api/{route}` — a path set on the parsed base, never a string appended to it.
    fn route(&self, route: &str) -> reqwest::Url {
        let mut url = self.base.clone();
        url.set_path(&format!("/api/{route}"));
        url
    }

    fn http(&self) -> &reqwest::Client {
        self.transport.http()
    }

    /// Exchanges a refresh token for a new access token and a NEW refresh token.
    ///
    /// # Errors
    /// [`GauzyError::Unauthorized`] when the refresh token is not accepted (it was revoked, already
    /// rotated, or belongs to nobody); the other variants as usual.
    pub async fn refresh(&self, refresh: &Secret) -> Result<TokenPair, GauzyError> {
        #[derive(Deserialize)]
        struct Answer {
            token: String,
            refresh_token: String,
        }
        let response = self
            .send(
                self.http()
                    .post(self.route("auth/refresh-token"))
                    .json(&serde_json::json!({ "refresh_token": refresh.expose() })),
            )
            .await?;
        let answer: Answer = read(response).await?;
        if answer.token.is_empty() || answer.refresh_token.is_empty() {
            // `rotateTokens` answers `null` when it cannot find the user, which is a refusal.
            return Err(GauzyError::Unauthorized);
        }
        Ok(TokenPair {
            access: Secret::new(answer.token),
            refresh: Secret::new(answer.refresh_token),
        })
    }

    /// The organisation's employees, as far as [`Self::list_employees`] reads them.
    ///
    /// # Errors
    /// As [`GauzyError`].
    pub async fn employees(
        &self,
        access: &Secret,
        tenant_id: &str,
        organization_id: &str,
    ) -> Result<Vec<Employee>, GauzyError> {
        Ok(self
            .list_employees(access, tenant_id, organization_id)
            .await?
            .employees)
    }

    /// The organisation's employees, page by page (Gauzy's `take` / `skip`), until Gauzy's own
    /// `total` is reached, a page comes back empty or adds nobody new, or [`EMPLOYEE_PAGES`] pages
    /// were read. Whether every employee Gauzy counts was read is [`EmployeeList::complete`].
    ///
    /// # Errors
    /// As [`GauzyError`].
    pub async fn list_employees(
        &self,
        access: &Secret,
        tenant_id: &str,
        organization_id: &str,
    ) -> Result<EmployeeList, GauzyError> {
        let mut employees: Vec<Employee> = Vec::new();
        // Ids already taken: one page may hold tens of thousands of entries (1 MiB), so a linear
        // scan per entry would be quadratic and never yield.
        let mut seen: HashSet<String> = HashSet::new();
        let mut total = None;
        // Whether the list ended by Gauzy's own account: an empty page, or a short one when Gauzy
        // sends no count.
        let mut ended = false;
        for _ in 0..EMPLOYEE_PAGES {
            let (page, counted) = self
                .employee_page(access, tenant_id, organization_id, employees.len())
                .await?;
            total = counted.or(total);
            let before = employees.len();
            let fetched = page.len();
            for employee in page {
                if employees.len() >= EMPLOYEES_MAX {
                    break;
                }
                if seen.insert(employee.id.clone()) {
                    employees.push(employee);
                }
            }
            if total.is_some_and(|total| employees.len() >= total) {
                break;
            }
            if fetched == 0 || (total.is_none() && fetched < EMPLOYEE_PAGE) {
                ended = true;
                break;
            }
            // A page that adds nobody is a Gauzy ignoring `skip`: it would answer it forever.
            if employees.len() == before || employees.len() >= EMPLOYEES_MAX {
                break;
            }
        }
        let mut complete = match total {
            Some(total) => employees.len() >= total,
            None => ended,
        };
        if employees.len() > EMPLOYEES_MAX {
            employees.truncate(EMPLOYEES_MAX);
            complete = false;
        }
        Ok(EmployeeList {
            employees,
            total,
            complete,
        })
    }

    async fn employee_page(
        &self,
        access: &Secret,
        tenant_id: &str,
        organization_id: &str,
        skip: usize,
    ) -> Result<(Vec<Employee>, Option<usize>), GauzyError> {
        #[derive(Deserialize)]
        struct Page {
            #[serde(default)]
            items: Vec<Row>,
            #[serde(default)]
            total: Option<usize>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Row {
            id: String,
            #[serde(default)]
            full_name: Option<String>,
        }
        let (take, skip) = (EMPLOYEE_PAGE.to_string(), skip.to_string());
        let response = self
            .send(
                Self::authed(self.http().get(self.route("employee")), access, tenant_id).query(&[
                    ("where[organizationId]", organization_id),
                    ("where[tenantId]", tenant_id),
                    ("take", take.as_str()),
                    ("skip", skip.as_str()),
                ]),
            )
            .await?;
        let page: Page = read(response).await?;
        Ok((
            page.items
                .into_iter()
                .map(|row| Employee {
                    id: row.id,
                    name: row.full_name.filter(|name| !name.trim().is_empty()),
                })
                .collect(),
            page.total,
        ))
    }

    /// The permissions the token's user holds, enabled ones only.
    ///
    /// # Errors
    /// As [`GauzyError`].
    pub async fn permissions(
        &self,
        access: &Secret,
        tenant_id: &str,
    ) -> Result<Vec<String>, GauzyError> {
        #[derive(Deserialize)]
        struct Row {
            permission: String,
            #[serde(default = "enabled_by_default")]
            enabled: bool,
        }
        // `findMePermissions` is typed as a bare array; a paginated wrapper is accepted too, so a
        // Gauzy that switches to its usual `{items, total}` does not read as "no permissions".
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Answer {
            Bare(Vec<Row>),
            Paged { items: Vec<Row> },
        }
        let response = self
            .send(Self::authed(
                self.http().get(self.route("role-permissions/me")),
                access,
                tenant_id,
            ))
            .await?;
        let rows = match read::<Answer>(response).await? {
            Answer::Bare(rows) | Answer::Paged { items: rows } => rows,
        };
        Ok(rows
            .into_iter()
            .filter(|row| row.enabled)
            .map(|row| row.permission)
            .collect())
    }

    /// The employee's time logs over `[start, end]` — every log Gauzy would treat as overlapping a
    /// manual write there, whoever wrote it (a desktop timer, a person, another integration).
    ///
    /// # Errors
    /// As [`GauzyError`].
    pub async fn time_logs_between(
        &self,
        access: &Secret,
        tenant_id: &str,
        organization_id: &str,
        employee_id: &str,
        (start, end): (&str, &str),
    ) -> Result<Vec<ExistingLog>, GauzyError> {
        let response = self
            .send(
                Self::authed(
                    self.http().get(self.route("timesheet/time-log/conflict")),
                    access,
                    tenant_id,
                )
                .query(&[
                    ("employeeId", employee_id),
                    ("organizationId", organization_id),
                    ("startDate", start),
                    ("endDate", end),
                ]),
            )
            .await?;
        read(response).await
    }

    /// Creates a manual time log.
    ///
    /// Gauzy resolves an overlap with the employee's existing logs by DELETING the overlapped
    /// time (`addManualTime`), so a caller must never send an interval that overlaps another of the
    /// same employee's — [`Self::time_logs_between`] is how a caller finds out.
    ///
    /// # Errors
    /// As [`GauzyError`].
    pub async fn create_time_log(
        &self,
        access: &Secret,
        input: &TimeLogInput,
    ) -> Result<TimeLog, GauzyError> {
        let response = self
            .send(
                Self::authed(
                    self.http().post(self.route("timesheet/time-log")),
                    access,
                    &input.tenant_id,
                )
                .json(input),
            )
            .await?;
        read(response).await
    }

    /// Replaces a time log's interval and fields.
    ///
    /// # Errors
    /// As [`GauzyError`]; [`GauzyError::Rejected`] for an id that is not a Gauzy UUID.
    pub async fn update_time_log(
        &self,
        access: &Secret,
        id: &str,
        input: &TimeLogInput,
    ) -> Result<TimeLog, GauzyError> {
        if !is_gauzy_id(id) {
            return Err(GauzyError::Rejected {
                status: 0,
                message: "a time-log id is a Gauzy UUID".to_owned(),
            });
        }
        let response = self
            .send(
                Self::authed(
                    self.http()
                        .put(self.route(&format!("timesheet/time-log/{id}"))),
                    access,
                    &input.tenant_id,
                )
                .json(input),
            )
            .await?;
        read(response).await
    }

    /// Soft-deletes a time log: Gauzy keeps the row (`forceDelete = false`).
    ///
    /// # Errors
    /// As [`GauzyError`].
    pub async fn delete_time_log(
        &self,
        access: &Secret,
        tenant_id: &str,
        organization_id: &str,
        id: &str,
    ) -> Result<(), GauzyError> {
        let response = self
            .send(
                Self::authed(
                    self.http().delete(self.route("timesheet/time-log")),
                    access,
                    tenant_id,
                )
                .query(&[
                    ("logIds[0]", id),
                    ("organizationId", organization_id),
                    ("tenantId", tenant_id),
                    ("forceDelete", "false"),
                ]),
            )
            .await?;
        // Drained within the bound, so a pooled connection is not left holding an unread body.
        let _ = body(response, MAX_BODY).await;
        Ok(())
    }

    fn authed(
        request: reqwest::RequestBuilder,
        access: &Secret,
        tenant_id: &str,
    ) -> reqwest::RequestBuilder {
        request
            .bearer_auth(access.expose())
            .header("Tenant-Id", tenant_id)
    }

    /// Sends, and sorts the status into [`GauzyError`]'s outcomes.
    async fn send(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, GauzyError> {
        let response = request.send().await.map_err(|error| {
            if let Some(refused) = refused_address(&error) {
                return GauzyError::Blocked(refused);
            }
            // `without_url`: a URL can carry a query this crate built, and an error is logged by
            // somebody. The kind of failure is what a reader needs.
            GauzyError::Unavailable(error.without_url().to_string())
        })?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        if status.is_redirection() {
            return Err(GauzyError::Rejected {
                status: status.as_u16(),
                message: "Gauzy answered with a redirect, which this connector does not follow"
                    .to_owned(),
            });
        }
        let raw = body(response, ERROR_BODY).await.unwrap_or_default();
        let message = gauzy_message(&String::from_utf8_lossy(&raw));
        Err(match status.as_u16() {
            401 => GauzyError::Unauthorized,
            // Too many requests and a request timeout are Gauzy asking for patience, not refusing.
            code @ (408 | 429) => GauzyError::Unavailable(format!("{code}: {message}")),
            code @ 400..=499 => GauzyError::Rejected {
                status: code,
                message,
            },
            code => GauzyError::Unavailable(format!("{code}: {message}")),
        })
    }
}

/// The sentence of a [`reach::RefusedAddress`] somewhere in a request error's causes.
fn refused_address(error: &reqwest::Error) -> Option<String> {
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(current) = cause {
        if let Some(refused) = current.downcast_ref::<reach::RefusedAddress>() {
            return Some(refused.to_string());
        }
        cause = current.source();
    }
    None
}

fn enabled_by_default() -> bool {
    true
}

/// A reply's bytes, at most `limit` of them: refused up front by `Content-Length`, and counted
/// chunk by chunk for a reply that does not say.
async fn body(mut response: reqwest::Response, limit: usize) -> Result<Vec<u8>, GauzyError> {
    let too_large = || GauzyError::Unreadable(format!("the reply is larger than {limit} bytes"));
    if response
        .content_length()
        .is_some_and(|length| usize::try_from(length).map_or(true, |length| length > limit))
    {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| GauzyError::Unavailable(error.without_url().to_string()))?
    {
        if bytes.len() + chunk.len() > limit {
            return Err(too_large());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn read<T: serde::de::DeserializeOwned>(
    response: reqwest::Response,
) -> Result<T, GauzyError> {
    let bytes = body(response, MAX_BODY).await?;
    serde_json::from_slice(&bytes).map_err(|error| GauzyError::Unreadable(unreadable(&error)))
}

/// What a reply that would not parse is called in a seller's console: the kind of error and where
/// — never `serde_json`'s own sentence, which quotes the strings it met in the body.
fn unreadable(error: &serde_json::Error) -> String {
    let kind = match error.classify() {
        serde_json::error::Category::Io => "an unreadable",
        serde_json::error::Category::Syntax => "a malformed",
        serde_json::error::Category::Data => "an unexpected",
        serde_json::error::Category::Eof => "a truncated",
    };
    format!(
        "{kind} reply (line {}, column {})",
        error.line(),
        error.column()
    )
}

/// Gauzy's own wording from an error body: Nest's `{"message": "…" | ["…", …]}` and nothing else,
/// bounded and stripped of control characters. A body of any other shape yields "no message" —
/// whatever a misdirected request reached is never echoed.
#[must_use]
pub fn gauzy_message(body: &str) -> String {
    let parsed = serde_json::from_str::<serde_json::Value>(body).ok();
    let text = match parsed.as_ref().and_then(|value| value.get("message")) {
        Some(serde_json::Value::String(message)) => message.clone(),
        Some(serde_json::Value::Array(messages)) => messages
            .iter()
            .filter_map(serde_json::Value::as_str)
            .collect::<Vec<_>>()
            .join("; "),
        _ => String::new(),
    };
    let clean: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if clean.is_empty() {
        return "no message".to_owned();
    }
    match clean.char_indices().nth(MESSAGE_LIMIT) {
        Some((cut, _)) => format!("{}…", &clean[..cut]),
        None => clean,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, reason = "a failed expect is the test failing")]

    use super::{Client, Reach, Secret, TimeLogInput, Transport, gauzy_message};

    #[test]
    fn a_secret_never_prints() {
        let secret = Secret::new("eyJhbGciOi.secret.value");
        assert_eq!(format!("{secret:?}"), "Secret(<redacted>)");
        // The control: the value is really in there, so the placeholder is hiding something.
        assert_eq!(secret.expose(), "eyJhbGciOi.secret.value");
        let parsed: Secret = serde_json::from_str("\"from-a-body\"").expect("a string");
        assert_eq!(parsed.expose(), "from-a-body");
    }

    #[test]
    fn the_api_base_is_normalised_with_or_without_the_api_segment() {
        let transport = Transport::new(Reach::PUBLIC).expect("a transport");
        for url in [
            "https://gauzy.example.test",
            "https://gauzy.example.test/",
            "https://gauzy.example.test/api",
            "https://gauzy.example.test/api/",
        ] {
            let client = Client::new(url, &transport).expect("a client");
            assert_eq!(client.api_base(), "https://gauzy.example.test/api", "{url}");
        }
        assert!(Client::new("ftp://gauzy.example.test", &transport).is_err());
    }

    #[test]
    fn only_a_nest_shaped_message_is_echoed_and_it_is_bounded() {
        assert_eq!(
            gauzy_message(r#"{"statusCode":400,"message":"Please select valid Date"}"#),
            "Please select valid Date"
        );
        assert_eq!(
            gauzy_message(r#"{"message":["employeeId must be a UUID","x"]}"#),
            "employeeId must be a UUID; x"
        );
        // A raw body — whatever a misdirected request reached — is never echoed.
        assert_eq!(
            gauzy_message("<html>internal admin: secret=42</html>"),
            "no message"
        );
        assert_eq!(gauzy_message(r#"{"error":"secret=42"}"#), "no message");
        assert_eq!(gauzy_message(""), "no message");
        assert_eq!(gauzy_message("{\"message\":\"a\\u0000b\\nc\"}"), "a b c");
        assert!(
            gauzy_message(&format!("{{\"message\":\"{}\"}}", "x".repeat(1_000)))
                .chars()
                .count()
                <= 201
        );
    }

    #[test]
    fn a_manual_input_is_billable_manual_and_ever_now_sourced() {
        let input = TimeLogInput::manual(
            "t",
            "o",
            "e",
            None,
            (
                "2026-10-01T00:00:00Z".to_owned(),
                "2026-10-01T01:00:00Z".to_owned(),
            ),
            "d",
            "r",
        );
        let body = serde_json::to_value(&input).expect("serialises");
        assert_eq!(body["logType"], "MANUAL");
        assert_eq!(body["source"], "BROWSER");
        assert_eq!(body["isBillable"], true);
        assert_eq!(body["employeeId"], "e");
        // No project mapped → the key is absent, not `null` (Gauzy validates it as a string).
        assert!(body.get("projectId").is_none());
    }
}

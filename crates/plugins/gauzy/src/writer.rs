// SPDX-License-Identifier: Apache-2.0
//! The idempotent writer: records become Gauzy time logs, once (spec 041 FR-007 – FR-011).
//!
//! # Once, and how
//!
//! Gauzy's create has no external id, so Gauzy cannot tell a retry from a second log. The record
//! row is the only thing that can: a create is issued **only for a row with no
//! `gauzy_time_log_id`, while that row is locked**, and the id Gauzy answers is stored in the same
//! transaction as the state change. A second pass, a restarted worker or a duplicate event finds
//! the id and makes no call at all. One connection's records are written by one pass at a time
//! (a transaction-scoped advisory lock), because the layout of an employee's day is planned from
//! what is in Gauzy, and two planners would plan the same free minutes twice.
//!
//! The residual window is the crash between Gauzy answering a create and the commit that stores
//! its id: that create is lost to the map and a retry makes a second log. Closing it needs Gauzy to
//! accept an idempotency key on create — one of the Gauzy CRs the spec tracks.
//!
//! A second, narrower window sits beside it: time somebody starts in Gauzy (a desktop timer) AFTER
//! the employee's day was listed and BEFORE the create lands is not in the listing, and Gauzy's
//! create then cuts it. The listing is made per employee-day, immediately before that day's
//! writes, so the window is the length of those few calls; closing it entirely needs Gauzy to
//! refuse an overlapping manual create instead of resolving it by deletion — a Gauzy change, like
//! the idempotency key.
//!
//! # Versions
//!
//! A higher version of a written record is a `PUT` of the new interval and minutes; a correction
//! to zero is a soft delete and the state `corrected_to_zero`; a lower or equal version never
//! reaches here (`store::upsert_draft` ignores it).
//!
//! # Failures (FR-011)
//!
//! - `5xx`, a timeout, no answer: the employee-day's records retry with backoff (two minutes,
//!   doubling to an hour); after a day of failures a record is parked with the last error.
//! - `401`: the token is refreshed ONCE (Gauzy rotates the refresh token, and the new one is sealed
//!   the moment it arrives); a second `401` sets the connection `needs_credentials` and publishes
//!   `gauzy.needs_credentials`, which the notify plugin mails to the owner. A refresh answered with
//!   `429`, `408`, `5xx` or nothing is Gauzy being busy, not the token being revoked: it backs off.
//! - Any other `4xx`: that record is parked with Gauzy's own words; the others continue.
//! - A credential no key of this deployment opens (the key changed without keeping the old one as
//!   `EVER_NOW_GAUZY_SECRET_KEY_PREVIOUS`) is `needs_credentials` too, with a sentence saying so. One
//!   connection's trouble never stops the pass for the others.
//!
//! # Tokens
//!
//! An access token is kept ([`Tokens`]) until a minute before the `exp` it carries, so a busy feed
//! refreshes once an hour, not once a tick — every refresh rotates the seller's refresh token.
//!
//! # Other people's time
//!
//! Before an employee-day is written, the employee's logs over that day are listed from Gauzy, and
//! every log this connection did not write is an obstacle: Gauzy deletes whatever a manual write
//! overlaps, and a seller's own timer time is not the connector's to delete.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Mutex, PoisonError};

use ever_now_core::{EverNowError, PendingEvent, Result};
use ever_now_db::OutboxWriter;
use ever_now_gauzy_client::{Client, ExistingLog, GauzyError, Secret, TimeLogInput, Transport};
use sqlx::{PgConnection, PgPool, Row as _};
use time::format_description::well_known::Rfc3339;
use time::{Date, Duration, OffsetDateTime};

use crate::layout::{Decision, Interval, Item, Shape, plan};
use crate::record::{WorkerKind, day_window, description};
use crate::seal::Keys;
use crate::store::{self, Connection, Mapping, Owner};
use crate::upstream;

/// The event a connection entering `needs_credentials` publishes, on `gauzy/{connection_id}`.
pub const NEEDS_CREDENTIALS: &str = "gauzy.needs_credentials";
/// How long a record retries a Gauzy that does not answer before it is parked.
pub const RETRY_FOR: Duration = Duration::DAY;

const FULL: &str = "this Gauzy employee's day has no room for these minutes (a day holds 1,440, \
                    and no two logs of one employee may overlap): map the parallel instances to \
                    more Gauzy employees";
const OVERLAP: &str = "this slot's window lands on minutes another record of the same Gauzy \
                       employee already holds, and Gauzy would delete one of them: map these \
                       workers to different Gauzy employees";
const BLOCKED: &str = "Gauzy already holds time of this employee during this slot that Ever Now did \
                       not write (a timer, or time entered by hand), and writing the slot would \
                       make Gauzy delete it. Move or remove that time in Gauzy, or map the worker \
                       to another employee, then retry";

/// What one write pass did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WriteReport {
    /// Time logs created.
    pub created: usize,
    /// Time logs updated (a higher version, or moved out of a slot's way).
    pub updated: usize,
    /// Time logs soft-deleted (corrections to zero).
    pub deleted: usize,
    /// Records parked with Gauzy's message.
    pub parked: usize,
    /// Records sent to `needs_mapping`.
    pub needs_mapping: usize,
    /// Records not written because Gauzy holds other time of the employee over them.
    pub blocked: usize,
    /// Records scheduled to retry.
    pub retried: usize,
    /// Connections that entered `needs_credentials`.
    pub needs_credentials: usize,
}

impl WriteReport {
    /// Whether the pass did nothing at all.
    #[must_use]
    pub fn is_idle(&self) -> bool {
        *self == Self::default()
    }
}

/// The wait before retry `attempts` (1-based): two minutes, doubling, at most an hour.
#[must_use]
pub fn backoff(attempts: i32) -> Duration {
    let doublings = u32::try_from(attempts.saturating_sub(1).clamp(0, 5)).unwrap_or(5);
    Duration::minutes((2_i64 << doublings).min(60))
}

/// How long before its `exp` a kept access token is refreshed anyway: a call is never made with a
/// token that could expire on the way.
const TOKEN_MARGIN: Duration = Duration::minutes(1);
/// How long an access token whose `exp` cannot be read is kept.
const TOKEN_UNREAD_LIFETIME: Duration = Duration::minutes(5);

/// The `exp` of a JWT-shaped access token, without verifying it — this is a cache lifetime, and
/// Gauzy verifies the token on every call.
fn expiry_of(token: &str) -> Option<OffsetDateTime> {
    use base64::Engine as _;
    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .ok()?;
    let claims: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    OffsetDateTime::from_unix_timestamp(claims.get("exp")?.as_i64()?).ok()
}

/// What a kept access token was issued for: the Gauzy it may be sent to, and the connection's
/// credential generation.
///
/// A reconnect keeps the connection's id (so its map and records carry over) while it replaces the
/// URL, the tenant and the credential. A token kept under the id alone would then be sent to
/// whatever Gauzy the connection names NOW — a reconnect to another host would hand that host the
/// old organisation's live token. So a token is only ever used against the URL, tenant and
/// organisation it was minted for, and only for the credential generation it came from:
/// `status_since` moves on every connect, disconnect and set-aside, and never on a rotation.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Binding {
    api_url: String,
    tenant_id: String,
    organization_id: String,
    since: OffsetDateTime,
}

impl Binding {
    fn of(connection: &Connection) -> Self {
        Self {
            api_url: connection.api_url.clone(),
            tenant_id: connection.tenant_id.clone(),
            organization_id: connection.organization_id.clone(),
            since: connection.status_since,
        }
    }
}

/// Access tokens kept between passes, per connection, until shortly before they expire — and only
/// for the Gauzy and the credential they were issued for ([`Binding`]).
#[derive(Debug, Default)]
pub struct Tokens {
    kept: Mutex<HashMap<String, (Secret, OffsetDateTime, Binding)>>,
}

impl Tokens {
    /// The kept token for `connection` as it stands now; a token kept for another URL, tenant,
    /// organisation or credential generation is no token (and is dropped).
    pub(crate) fn get(&self, connection: &Connection, now: OffsetDateTime) -> Option<Secret> {
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        let binding = Binding::of(connection);
        if kept
            .get(&connection.id)
            .is_some_and(|(_, _, bound)| *bound != binding)
        {
            kept.remove(&connection.id);
            return None;
        }
        kept.get(&connection.id)
            .filter(|(_, expires, _)| *expires - TOKEN_MARGIN > now)
            .map(|(token, _, _)| token.clone())
    }

    pub(crate) fn put(&self, connection: &Connection, token: &Secret, now: OffsetDateTime) {
        let expires = expiry_of(token.expose()).unwrap_or(now + TOKEN_UNREAD_LIFETIME);
        self.kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                connection.id.clone(),
                (token.clone(), expires, Binding::of(connection)),
            );
    }

    /// Drops the token kept for a connection — on a connect or a disconnect, besides the binding.
    pub fn forget(&self, connection_id: &str) {
        self.kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(connection_id);
    }
}

/// What the writer runs with, built once per process: the keys, the transport, the kept tokens.
#[derive(Debug)]
pub struct Context {
    /// The sealing keys.
    pub keys: Keys,
    /// The transport every call goes through.
    pub transport: Transport,
    /// The kept access tokens.
    pub tokens: Tokens,
}

impl Context {
    /// A context with no token kept yet.
    #[must_use]
    pub fn new(keys: Keys, transport: Transport) -> Self {
        Self {
            keys,
            transport,
            tokens: Tokens::default(),
        }
    }
}

/// A record as the writer reads it.
#[derive(Debug, Clone)]
struct Row {
    key: String,
    seller: String,
    slot_id: String,
    worker_kind: String,
    worker_ref: String,
    minutes: i32,
    version: i32,
    reason: String,
    window: Option<Interval>,
    state: String,
    gauzy_id: Option<String>,
    current: Option<Interval>,
    written_employee: Option<String>,
    next_at: OffsetDateTime,
}

/// The record columns the writer reads: a macro, so each statement stays a literal.
macro_rules! row_columns {
    () => {
        "record_key, seller_handle, slot_id, billing_day, billing_tz, worker_kind, worker_ref, \
         minutes, version, reason, window_start, window_end, state, gauzy_time_log_id, \
         started_at, stopped_at, written_employee_id, next_at"
    };
}

fn interval(start: Option<OffsetDateTime>, end: Option<OffsetDateTime>) -> Option<Interval> {
    match (start, end) {
        (Some(start), Some(end)) => Some(Interval { start, end }),
        _ => None,
    }
}

fn read_row(row: &sqlx::postgres::PgRow) -> Result<(Row, Date, String)> {
    Ok((
        Row {
            key: row.try_get("record_key").map_err(upstream)?,
            seller: row.try_get("seller_handle").map_err(upstream)?,
            slot_id: row.try_get("slot_id").map_err(upstream)?,
            worker_kind: row.try_get("worker_kind").map_err(upstream)?,
            worker_ref: row.try_get("worker_ref").map_err(upstream)?,
            minutes: row.try_get("minutes").map_err(upstream)?,
            version: row.try_get("version").map_err(upstream)?,
            reason: row.try_get("reason").map_err(upstream)?,
            window: interval(
                row.try_get("window_start").map_err(upstream)?,
                row.try_get("window_end").map_err(upstream)?,
            ),
            state: row.try_get("state").map_err(upstream)?,
            gauzy_id: row.try_get("gauzy_time_log_id").map_err(upstream)?,
            current: interval(
                row.try_get("started_at").map_err(upstream)?,
                row.try_get("stopped_at").map_err(upstream)?,
            ),
            written_employee: row.try_get("written_employee_id").map_err(upstream)?,
            next_at: row.try_get("next_at").map_err(upstream)?,
        },
        row.try_get("billing_day").map_err(upstream)?,
        row.try_get("billing_tz").map_err(upstream)?,
    ))
}

type Maps = HashMap<(String, String), Mapping>;

/// The employee a record belongs to: the one it was written under, else its mapping's.
fn employee_of(row: &Row, maps: &Maps) -> Option<String> {
    row.written_employee.clone().or_else(|| {
        maps.get(&(row.worker_kind.clone(), row.worker_ref.clone()))
            .map(|mapping| mapping.employee_id.clone())
    })
}

fn project_of(row: &Row, maps: &Maps, connection: &Connection) -> Option<String> {
    maps.get(&(row.worker_kind.clone(), row.worker_ref.clone()))
        .and_then(|mapping| mapping.project_id.clone())
        .or_else(|| connection.default_project_id.clone())
}

/// The connector user's session for one pass: an access token, refreshed at most once on a `401`.
struct Session<'a> {
    pool: &'a PgPool,
    context: &'a Context,
    client: Client,
    /// The connection as the pass read it: what a refreshed token is kept for.
    connection: Connection,
    access: Secret,
    now: OffsetDateTime,
    refreshed_on_401: bool,
}

pub(crate) enum Refresh {
    Done(Secret),
    /// The credential is not usable — with the sentence the connection is set aside with.
    Refused(String),
    Unavailable(String),
    /// The connection is not the one the caller's client was built for any more (a reconnect, a
    /// disconnect, a set-aside since it was read): nothing was spent, and nothing is sent.
    Changed,
}

const REFRESH_REFUSED: &str = "Gauzy did not accept the connector user's refresh token. Reconnect \
                               with a new one.";

/// The writer's refresh: on a connection of its own, the access token kept for `connection`. The
/// pass holds the planner lock ([`planner_lock`]) around it, so two refreshes never spend the same
/// refresh token.
async fn refresh(
    pool: &PgPool,
    context: &Context,
    client: &Client,
    connection: &Connection,
    now: OffsetDateTime,
) -> Result<Refresh> {
    let mut conn = pool.acquire().await.map_err(upstream)?;
    let refreshed = refresh_in(&mut conn, &context.keys, client, connection).await?;
    match &refreshed {
        Refresh::Done(access) => context.tokens.put(connection, access, now),
        Refresh::Refused(_) | Refresh::Changed => context.tokens.forget(&connection.id),
        Refresh::Unavailable(_) => {}
    }
    Ok(refreshed)
}

/// The refresh exchange on the stored credential, on `conn`: the rotated token is sealed the moment
/// Gauzy answers, before anything else. The caller holds the connection's planner lock around it.
///
/// `client` was built for `connection` as the caller read it. Connecting does not take the planner
/// lock, so the row is read again first: a credential stored by a reconnect since then belongs to
/// whatever Gauzy the row names now, and is never sent to the one this client calls
/// ([`Refresh::Changed`]).
pub(crate) async fn refresh_in(
    conn: &mut PgConnection,
    keys: &Keys,
    client: &Client,
    connection: &Connection,
) -> Result<Refresh> {
    let connection_id = connection.id.as_str();
    let now_stored = store::connection_by_id(conn, connection_id).await?;
    if !now_stored.is_some_and(|stored| Binding::of(&stored) == Binding::of(connection)) {
        return Ok(Refresh::Changed);
    }
    let credential = match store::open_credential(conn, keys, connection_id).await {
        Ok(credential) => credential,
        Err(EverNowError::Forbidden(sentence)) => return Ok(Refresh::Refused(sentence)),
        Err(other) => return Err(other),
    };
    match client.refresh(&credential).await {
        Ok(pair) => {
            // Gauzy revoked the token just spent: the new one is sealed before anything else, and
            // only into the row this client's Gauzy still owns (a reconnect may have re-pointed it).
            if !store::store_rotated_credential_bound(
                conn,
                &keys.current,
                connection,
                pair.refresh.expose(),
            )
            .await?
            {
                return Ok(Refresh::Changed);
            }
            Ok(Refresh::Done(pair.access))
        }
        Err(GauzyError::Unauthorized | GauzyError::Rejected { .. }) => {
            Ok(Refresh::Refused(REFRESH_REFUSED.to_owned()))
        }
        Err(
            GauzyError::Unavailable(why) | GauzyError::Unreadable(why) | GauzyError::Blocked(why),
        ) => Ok(Refresh::Unavailable(why)),
    }
}

/// What a write asks Gauzy for.
#[derive(Debug, Clone, Copy)]
enum Action {
    Create(Interval),
    Update(Interval),
    Delete,
}

impl Session<'_> {
    async fn once(
        &self,
        action: Action,
        row: &Row,
        input: &TimeLogInput,
    ) -> core::result::Result<Option<String>, GauzyError> {
        match action {
            Action::Create(_) => self
                .client
                .create_time_log(&self.access, input)
                .await
                .map(|log| Some(log.id)),
            Action::Update(_) => self
                .client
                .update_time_log(
                    &self.access,
                    row.gauzy_id.as_deref().unwrap_or_default(),
                    input,
                )
                .await
                .map(|log| Some(log.id)),
            Action::Delete => self
                .client
                .delete_time_log(
                    &self.access,
                    &input.tenant_id,
                    &input.organization_id,
                    row.gauzy_id.as_deref().unwrap_or_default(),
                )
                .await
                .map(|()| None),
        }
    }

    /// The single refresh a `401` earns per pass. `Ok(true)` when there is a new token to retry
    /// with; `Ok(false)` when the call's `401` stands.
    async fn after_401(&mut self) -> Result<core::result::Result<bool, GauzyError>> {
        if self.refreshed_on_401 {
            return Ok(Ok(false));
        }
        self.refreshed_on_401 = true;
        self.context.tokens.forget(&self.connection.id);
        match refresh(
            self.pool,
            self.context,
            &self.client,
            &self.connection,
            self.now,
        )
        .await?
        {
            Refresh::Done(access) => {
                self.access = access;
                Ok(Ok(true))
            }
            Refresh::Refused(_) => Ok(Ok(false)),
            Refresh::Unavailable(why) => Ok(Err(GauzyError::Unavailable(why))),
            // Reconnected mid-pass: nothing more goes to the Gauzy this pass was built for, and the
            // next pass reads the connection afresh.
            Refresh::Changed => Ok(Err(GauzyError::Unavailable(
                "the Gauzy connection changed during this pass".to_owned(),
            ))),
        }
    }

    /// One call, with the single refresh a `401` earns per pass.
    async fn call(
        &mut self,
        action: Action,
        row: &Row,
        input: &TimeLogInput,
    ) -> Result<core::result::Result<Option<String>, GauzyError>> {
        let first = self.once(action, row, input).await;
        if !matches!(first, Err(GauzyError::Unauthorized)) {
            return Ok(first);
        }
        Ok(match self.after_401().await? {
            Ok(true) => self.once(action, row, input).await,
            Ok(false) => first,
            Err(unavailable) => Err(unavailable),
        })
    }

    /// The employee's logs over `window`, with the same single refresh.
    async fn existing(
        &mut self,
        connection: &Connection,
        employee: &str,
        window: Interval,
    ) -> Result<core::result::Result<Vec<ExistingLog>, GauzyError>> {
        let stamp = |at: OffsetDateTime| at.format(&Rfc3339).unwrap_or_default();
        let span = (stamp(window.start), stamp(window.end));
        let first = self.list(connection, employee, &span).await;
        if !matches!(first, Err(GauzyError::Unauthorized)) {
            return Ok(first);
        }
        Ok(match self.after_401().await? {
            Ok(true) => self.list(connection, employee, &span).await,
            Ok(false) => first,
            Err(unavailable) => Err(unavailable),
        })
    }

    async fn list(
        &self,
        connection: &Connection,
        employee: &str,
        (start, end): &(String, String),
    ) -> core::result::Result<Vec<ExistingLog>, GauzyError> {
        self.client
            .time_logs_between(
                &self.access,
                &connection.tenant_id,
                &connection.organization_id,
                employee,
                (start, end),
            )
            .await
    }
}

/// Sets a connection `needs_credentials` and publishes the event the owner's mail comes from — once
/// per entry into the state, in one transaction. Only the connection period `connection` was read
/// in: a late refusal from the Gauzy a reconnect replaced never marks the new one.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn mark_needs_credentials(
    conn: &mut PgConnection,
    connection: &Connection,
    reason: &str,
) -> Result<bool> {
    let mut tx = sqlx::Acquire::begin(&mut *conn).await.map_err(upstream)?;
    let since: Option<OffsetDateTime> = sqlx::query_scalar(
        "UPDATE p_gauzy.connection
            SET status = 'needs_credentials', status_reason = $2, status_since = now(),
                updated_at = now()
          WHERE id = $1 AND status = 'active' AND status_since = $3
         RETURNING status_since",
    )
    .bind(&connection.id)
    .bind(reason)
    .bind(connection.status_since)
    .fetch_optional(&mut *tx)
    .await
    .map_err(upstream)?;
    let Some(since) = since else {
        tx.commit().await.map_err(upstream)?;
        return Ok(false);
    };
    let (workspace_id, account_id) = match &connection.owner {
        Owner::Workspace(id) => (Some(id.clone()), None),
        Owner::Account(id) => (None, Some(id.clone())),
    };
    OutboxWriter::append(
        &mut tx,
        &PendingEvent::new(
            format!("gauzy/{}", connection.id),
            NEEDS_CREDENTIALS,
            serde_json::json!({
                "connection_id": connection.id,
                "workspace_id": workspace_id,
                "account_id": account_id,
                "api_url": connection.api_url,
                "since": since.format(&Rfc3339).unwrap_or_default(),
            }),
        ),
    )
    .await
    .map_err(upstream)?;
    tx.commit().await.map_err(upstream)?;
    Ok(true)
}

async fn set_state(conn: &mut PgConnection, key: &str, state: &str, why: &str) -> Result<()> {
    sqlx::query(
        "UPDATE p_gauzy.record SET state = $2, last_error = $3, updated_at = now()
          WHERE record_key = $1",
    )
    .bind(key)
    .bind(state)
    .bind(why)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// Schedules retries for records Gauzy did not answer for, parking any that has tried for a day.
async fn back_off(
    conn: &mut PgConnection,
    keys: &[String],
    now: OffsetDateTime,
    why: &str,
) -> Result<usize> {
    let rows = sqlx::query(
        "SELECT record_key, attempts, COALESCE(first_failed_at, $2) AS since
           FROM p_gauzy.record WHERE record_key = ANY($1) AND state = 'pending'",
    )
    .bind(keys)
    .bind(now)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    for row in &rows {
        let key: String = row.try_get("record_key").map_err(upstream)?;
        let attempts: i32 = row.try_get::<i32, _>("attempts").map_err(upstream)? + 1;
        let since: OffsetDateTime = row.try_get("since").map_err(upstream)?;
        let give_up = now - since >= RETRY_FOR;
        sqlx::query(
            "UPDATE p_gauzy.record
                SET attempts = $2, first_failed_at = $3, next_at = $4, last_error = $5,
                    state = CASE WHEN $6 THEN 'parked' ELSE state END, updated_at = now()
              WHERE record_key = $1",
        )
        .bind(&key)
        .bind(attempts)
        .bind(since)
        .bind(now + backoff(attempts))
        .bind(if give_up {
            format!("Gauzy did not answer for a day: {why}")
        } else {
            why.to_owned()
        })
        .bind(give_up)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    }
    Ok(rows.len())
}

/// How one write ended.
enum Outcome {
    Done,
    Skipped,
    Parked,
    Retry(String),
    Credentials,
}

/// One planned write to one record, under that record's row lock (FR-007).
async fn apply(
    conn: &mut PgConnection,
    session: &mut Session<'_>,
    connection: &Connection,
    row: &Row,
    action: Action,
    employee: &str,
    project: Option<String>,
) -> Result<Outcome> {
    let mut tx = sqlx::Acquire::begin(&mut *conn).await.map_err(upstream)?;
    let locked = sqlx::query(
        "SELECT state, version, gauzy_time_log_id, started_at FROM p_gauzy.record
          WHERE record_key = $1 FOR UPDATE",
    )
    .bind(&row.key)
    .fetch_optional(&mut *tx)
    .await
    .map_err(upstream)?;
    // The plan was made from a read without the lock; if the row moved since, the next pass
    // plans again rather than this one acting on a stale picture.
    let unchanged = match &locked {
        Some(locked) => {
            locked.try_get::<String, _>("state").map_err(upstream)? == row.state
                && locked.try_get::<i32, _>("version").map_err(upstream)? == row.version
                && locked
                    .try_get::<Option<String>, _>("gauzy_time_log_id")
                    .map_err(upstream)?
                    == row.gauzy_id
                && locked
                    .try_get::<Option<OffsetDateTime>, _>("started_at")
                    .map_err(upstream)?
                    == row.current.map(|current| current.start)
        }
        None => false,
    };
    if !unchanged {
        tx.commit().await.map_err(upstream)?;
        return Ok(Outcome::Skipped);
    }
    let place = match action {
        Action::Create(place) | Action::Update(place) => Some(place),
        Action::Delete => row.current,
    };
    let stamp = |at: OffsetDateTime| at.format(&Rfc3339).unwrap_or_default();
    let input = TimeLogInput::manual(
        &connection.tenant_id,
        &connection.organization_id,
        employee,
        project,
        place.map_or_else(Default::default, |place| {
            (stamp(place.start), stamp(place.end))
        }),
        description(&row.seller, &row.slot_id),
        &row.reason,
    );
    let outcome = match session.call(action, row, &input).await? {
        Ok(id) => {
            record_written(&mut tx, row, action, id, place, employee).await?;
            Outcome::Done
        }
        Err(GauzyError::Unauthorized) => {
            tx.rollback().await.map_err(upstream)?;
            return Ok(Outcome::Credentials);
        }
        Err(GauzyError::Rejected { status, message }) => {
            let why = format!("Gauzy refused it ({status}): {message}");
            set_state(&mut tx, &row.key, "parked", &why).await?;
            Outcome::Parked
        }
        // The address now resolves somewhere this connector does not call: nothing is sent there,
        // and the seller is told why.
        Err(GauzyError::Blocked(why)) => {
            set_state(&mut tx, &row.key, "parked", &why).await?;
            Outcome::Parked
        }
        Err(GauzyError::Unavailable(why) | GauzyError::Unreadable(why)) => Outcome::Retry(why),
    };
    tx.commit().await.map_err(upstream)?;
    Ok(outcome)
}

/// Stores what Gauzy now holds, in the transaction that holds the row lock.
async fn record_written(
    tx: &mut PgConnection,
    row: &Row,
    action: Action,
    id: Option<String>,
    place: Option<Interval>,
    employee: &str,
) -> Result<()> {
    let state = if matches!(action, Action::Delete) {
        "corrected_to_zero"
    } else {
        "written"
    };
    sqlx::query(
        "UPDATE p_gauzy.record
            SET state = $2, gauzy_time_log_id = COALESCE($3, gauzy_time_log_id),
                started_at = $4, stopped_at = $5, written_version = version,
                written_minutes = minutes, written_employee_id = $6, attempts = 0,
                first_failed_at = NULL, last_error = NULL, updated_at = now()
          WHERE record_key = $1",
    )
    .bind(&row.key)
    .bind(state)
    .bind(id)
    .bind(place.map(|place| place.start))
    .bind(place.map(|place| place.end))
    .bind(employee)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    sqlx::query(
        "UPDATE p_gauzy.connection SET last_write_at = now()
          WHERE id = (SELECT connection_id FROM p_gauzy.record WHERE record_key = $1)",
    )
    .bind(&row.key)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// Everything one pass needs about one connection.
struct Pass<'a, 'b> {
    session: Session<'a>,
    connection: &'b Connection,
    maps: Maps,
    now: OffsetDateTime,
}

/// Whether the connection's pass goes on after a group.
enum Flow {
    Continue,
    Stop,
}

async fn write_group(
    conn: &mut PgConnection,
    pass: &mut Pass<'_, '_>,
    (employee, day, tz): (&str, Date, &str),
    report: &mut WriteReport,
) -> Result<Flow> {
    let Some((start, end)) = day_window(day, tz) else {
        return Ok(Flow::Continue);
    };
    let window = Interval { start, end };
    let rows = sqlx::query(concat!(
        "SELECT ",
        row_columns!(),
        " FROM p_gauzy.record
          WHERE connection_id = $1 AND billing_day = $2 AND billing_tz = $3
            AND hold_until IS NULL AND state IN ('pending', 'written')
          ORDER BY record_key"
    ))
    .bind(&pass.connection.id)
    .bind(day)
    .bind(tz)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    let mut members = Vec::new();
    for row in &rows {
        let (row, _, _) = read_row(row)?;
        if employee_of(&row, &pass.maps).as_deref() == Some(employee) {
            members.push(row);
        }
    }
    // One day is written as a whole: if any of it is waiting out a backoff, all of it waits.
    if members
        .iter()
        .any(|row| row.state == "pending" && row.next_at > pass.now)
    {
        return Ok(Flow::Continue);
    }
    let keys: Vec<String> = members.iter().map(|row| row.key.clone()).collect();
    let outside = held_elsewhere(conn, &pass.connection.id, employee, window, &keys).await?;
    let foreign = match foreign_time(conn, pass, employee, window, &members, report).await? {
        Ok(foreign) => foreign,
        Err(flow) => return Ok(flow),
    };
    let items: Vec<Item> = members
        .iter()
        .map(|row| Item {
            key: row.key.clone(),
            shape: row
                .window
                .map_or(Shape::Flow(i64::from(row.minutes)), Shape::Fixed),
            current: row.gauzy_id.as_ref().and(row.current),
            zero: row.minutes == 0,
        })
        .collect();
    let decisions = plan(window, &items, &outside, &foreign);
    execute(conn, pass, employee, &members, &decisions, report).await
}

/// The employee's time Gauzy holds over the window that this connection did not write — the
/// obstacles a write must not land on. `Err(flow)` when the listing could not
/// be made: then nothing of the day is written this pass, because a write made blind could delete
/// somebody's time.
async fn foreign_time(
    conn: &mut PgConnection,
    pass: &mut Pass<'_, '_>,
    employee: &str,
    window: Interval,
    members: &[Row],
    report: &mut WriteReport,
) -> Result<core::result::Result<Vec<Interval>, Flow>> {
    let pending: Vec<String> = members
        .iter()
        .filter(|member| member.state == "pending")
        .map(|member| member.key.clone())
        .collect();
    let logs = match pass
        .session
        .existing(pass.connection, employee, window)
        .await?
    {
        Ok(logs) => logs,
        Err(GauzyError::Unauthorized) => {
            let reason = "Gauzy did not accept the connector user's token, even after a \
                          refresh. Reconnect with a new refresh token.";
            if mark_needs_credentials(conn, pass.connection, reason).await? {
                report.needs_credentials += 1;
            }
            return Ok(Err(Flow::Stop));
        }
        Err(GauzyError::Rejected { status, message }) => {
            let why = format!(
                "Gauzy refused to list this employee's time ({status}): {message}. Without that \
                 list a write could delete time somebody else logged, so nothing is written"
            );
            for key in &pending {
                set_state(conn, key, "parked", &why).await?;
                report.parked += 1;
            }
            return Ok(Err(Flow::Continue));
        }
        Err(
            GauzyError::Unavailable(why) | GauzyError::Unreadable(why) | GauzyError::Blocked(why),
        ) => {
            report.retried += back_off(conn, &pending, pass.now, &why).await?;
            return Ok(Err(Flow::Continue));
        }
    };
    let ids: Vec<&str> = logs.iter().map(|log| log.id.as_str()).collect();
    let ours: Vec<String> = sqlx::query_scalar(
        "SELECT gauzy_time_log_id FROM p_gauzy.record
          WHERE connection_id = $1 AND gauzy_time_log_id = ANY($2)",
    )
    .bind(&pass.connection.id)
    .bind(ids.as_slice())
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(Ok(logs
        .iter()
        .filter(|log| !ours.contains(&log.id))
        .map(|log| foreign_interval(log, window))
        .collect()))
}

/// The part of the day a log somebody else wrote holds — and when it cannot be read, more rather
/// than less: an obstacle the writer over-estimates costs a record a wait, one it under-estimates
/// costs the seller their time.
///
/// - A start that does not parse: the whole day.
/// - No stop, a stop that does not parse, or a stop not after the start (a timer that has just
///   started): from the start to the end of the day — a running timer will go on.
fn foreign_interval(log: &ExistingLog, window: Interval) -> Interval {
    let parse = |text: &str| OffsetDateTime::parse(text, &Rfc3339).ok();
    let Some(start) = parse(&log.started_at) else {
        return window;
    };
    let start = start.clamp(window.start, window.end);
    match log.stopped_at.as_deref().and_then(parse) {
        Some(end) if end > start => Interval { start, end },
        _ => Interval {
            start,
            end: window.end,
        },
    }
}

/// What this employee holds in Gauzy around the window that is not one of the day's records.
async fn held_elsewhere(
    conn: &mut PgConnection,
    connection_id: &str,
    employee: &str,
    window: Interval,
    keys: &[String],
) -> Result<Vec<Interval>> {
    let rows = sqlx::query(
        "SELECT started_at, stopped_at FROM p_gauzy.record
          WHERE connection_id = $1 AND written_employee_id = $2
            AND gauzy_time_log_id IS NOT NULL AND state <> 'corrected_to_zero'
            AND started_at < $4 AND stopped_at > $3 AND NOT (record_key = ANY($5))",
    )
    .bind(connection_id)
    .bind(employee)
    .bind(window.start)
    .bind(window.end)
    .bind(keys)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            Ok(Interval {
                start: row.try_get("started_at").map_err(upstream)?,
                end: row.try_get("stopped_at").map_err(upstream)?,
            })
        })
        .collect()
}

/// Turns a plan into writes: deletes, then updates, then creates — so a slot that needs the place
/// a moved record is leaving is written only once that record has left it.
async fn execute(
    conn: &mut PgConnection,
    pass: &mut Pass<'_, '_>,
    employee: &str,
    members: &[Row],
    decisions: &[(String, Decision)],
    report: &mut WriteReport,
) -> Result<Flow> {
    let mut steps: Vec<(u8, &Row, Action)> = Vec::new();
    for (key, decision) in decisions {
        let Some(row) = members.iter().find(|row| &row.key == key) else {
            continue;
        };
        match (decision, row.gauzy_id.is_some()) {
            (Decision::Delete, true) => steps.push((0, row, Action::Delete)),
            // Corrected to zero before it was ever written: nothing to delete in Gauzy.
            (Decision::Delete, false) => {
                set_state(
                    conn,
                    &row.key,
                    "corrected_to_zero",
                    "corrected to zero before it was written",
                )
                .await?;
            }
            (Decision::Place(place), true)
                if row.state == "pending" || row.current != Some(*place) =>
            {
                steps.push((1, row, Action::Update(*place)));
            }
            (Decision::Place(place), false) => steps.push((2, row, Action::Create(*place))),
            (Decision::Full, _) if row.state == "pending" => {
                set_state(conn, &row.key, "needs_mapping", FULL).await?;
                report.needs_mapping += 1;
            }
            (Decision::Overlap, _) if row.state == "pending" => {
                set_state(conn, &row.key, "needs_mapping", OVERLAP).await?;
                report.needs_mapping += 1;
            }
            (Decision::Blocked, _) if row.state == "pending" => {
                set_state(conn, &row.key, "blocked_by_existing_time", BLOCKED).await?;
                report.blocked += 1;
            }
            _ => {}
        }
    }
    steps.sort_by_key(|(order, row, _)| (*order, row.key.clone()));
    let mut moved_cleanly = true;
    for (order, row, action) in steps {
        if order == 2 && !moved_cleanly {
            // A delete or a move did not happen, so the place a create was planned into may still
            // be held in Gauzy. The day is planned again on the next pass.
            break;
        }
        let project = project_of(row, &pass.maps, pass.connection);
        match apply(
            conn,
            &mut pass.session,
            pass.connection,
            row,
            action,
            employee,
            project,
        )
        .await?
        {
            Outcome::Done => match action {
                Action::Create(_) => report.created += 1,
                Action::Update(_) => report.updated += 1,
                Action::Delete => report.deleted += 1,
            },
            Outcome::Skipped => moved_cleanly &= order == 2,
            Outcome::Parked => {
                report.parked += 1;
                moved_cleanly &= order == 2;
            }
            Outcome::Retry(why) => {
                let pending: Vec<String> = members
                    .iter()
                    .filter(|member| member.state == "pending")
                    .map(|member| member.key.clone())
                    .collect();
                report.retried += back_off(conn, &pending, pass.now, &why).await?;
                return Ok(Flow::Continue);
            }
            Outcome::Credentials => {
                let reason = "Gauzy did not accept the connector user's token, even after a \
                              refresh. Reconnect with a new refresh token.";
                if mark_needs_credentials(conn, pass.connection, reason).await? {
                    report.needs_credentials += 1;
                }
                return Ok(Flow::Stop);
            }
        }
    }
    Ok(Flow::Continue)
}

/// One write pass over every connection with records due (or only those in `only`, for a test).
///
/// One connection's failure — storage, a credential, anything — is logged and the pass moves on
/// to the next; it never stops the others' writes.
///
/// # Errors
/// [`EverNowError::Upstream`] when the due connections cannot be read at all.
pub async fn write_pass(
    pool: &PgPool,
    context: &Context,
    now: OffsetDateTime,
    only: Option<&[&str]>,
) -> Result<WriteReport> {
    let mut conn = pool.acquire().await.map_err(upstream)?;
    // `next_at` is stamped by the database's clock where a mapping or a release makes a record due
    // (`now()`), and by this pass's clock where a retry is scheduled. Reading "due" against the
    // later of the two means neither clock running a little behind the other can leave a record
    // waiting a tick it does not owe.
    let now: OffsetDateTime = sqlx::query_scalar("SELECT GREATEST($1::TIMESTAMPTZ, now())")
        .bind(now)
        .fetch_one(&mut *conn)
        .await
        .map_err(upstream)?;
    let due: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT r.connection_id FROM p_gauzy.record r
           JOIN p_gauzy.connection c ON c.id = r.connection_id
          WHERE r.state = 'pending' AND r.hold_until IS NULL AND r.next_at <= $1
            AND c.status = 'active' AND ($2::TEXT[] IS NULL OR c.id = ANY($2))
          ORDER BY r.connection_id
          LIMIT 20",
    )
    .bind(now)
    .bind(only)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    drop(conn);
    let mut report = WriteReport::default();
    for connection_id in due {
        if let Err(error) = write_connection(pool, context, &connection_id, now, &mut report).await
        {
            tracing::warn!(connection = %connection_id, %error, "gauzy write failed for one connection; the others continue");
        }
    }
    Ok(report)
}

/// Takes the connection's planner lock in `tx`, without waiting: `false` when somebody holds it.
///
/// Transaction-scoped, so the commit or the rollback a dropped future leaves behind releases it.
/// The writer holds it for a whole pass; the console's employee read holds it around its refresh,
/// because Gauzy revokes a refresh token once it is spent and two refreshes must never race.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn planner_lock(tx: &mut PgConnection, connection_id: &str) -> Result<bool> {
    sqlx::query_scalar("SELECT pg_try_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("p_gauzy.connection:{connection_id}"))
        .fetch_one(&mut *tx)
        .await
        .map_err(upstream)
}

async fn write_connection(
    pool: &PgPool,
    context: &Context,
    connection_id: &str,
    now: OffsetDateTime,
    report: &mut WriteReport,
) -> Result<()> {
    // One planner per connection. Transaction-scoped, on its own connection: released by the
    // commit below, or by the rollback a dropped (cancelled) pass leaves behind.
    let mut guard = pool.acquire().await.map_err(upstream)?;
    let mut lock = sqlx::Acquire::begin(&mut *guard).await.map_err(upstream)?;
    if !planner_lock(&mut lock, connection_id).await? {
        return Ok(());
    }
    let mut conn = pool.acquire().await.map_err(upstream)?;
    let Some(connection) = store::connection_by_id(&mut conn, connection_id).await? else {
        return Ok(());
    };
    if connection.status != "active" {
        return Ok(());
    }
    let due = sqlx::query(concat!(
        "SELECT ",
        row_columns!(),
        " FROM p_gauzy.record
          WHERE connection_id = $1 AND state = 'pending' AND hold_until IS NULL AND next_at <= $2
          ORDER BY record_key LIMIT 200"
    ))
    .bind(connection_id)
    .bind(now)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?
    .iter()
    .map(read_row)
    .collect::<Result<Vec<_>>>()?;
    if due.is_empty() {
        return Ok(());
    }
    let client = Client::new(&connection.api_url, &context.transport)
        .map_err(|error| EverNowError::invalid(error.to_string()))?;
    let access = match context.tokens.get(&connection, now) {
        Some(kept) => kept,
        None => match refresh(pool, context, &client, &connection, now).await? {
            Refresh::Done(access) => access,
            Refresh::Refused(reason) => {
                if mark_needs_credentials(&mut conn, &connection, &reason).await? {
                    report.needs_credentials += 1;
                }
                return lock.commit().await.map_err(upstream);
            }
            Refresh::Unavailable(why) => {
                let keys: Vec<String> = due.iter().map(|(row, _, _)| row.key.clone()).collect();
                report.retried += back_off(&mut conn, &keys, now, &why).await?;
                return lock.commit().await.map_err(upstream);
            }
            // Reconnected since this pass read it: the next pass reads it afresh.
            Refresh::Changed => return lock.commit().await.map_err(upstream),
        },
    };
    let maps: Maps = store::mappings(&mut conn, connection_id)
        .await?
        .into_iter()
        .map(|mapping| {
            (
                (
                    mapping.worker_kind.token().to_owned(),
                    mapping.worker_ref.clone(),
                ),
                mapping,
            )
        })
        .collect();
    let groups = sort_into_days(&mut conn, &due, &maps, report).await?;
    let mut pass = Pass {
        session: Session {
            pool,
            context,
            client,
            connection: connection.clone(),
            access,
            now,
            refreshed_on_401: false,
        },
        connection: &connection,
        maps,
        now,
    };
    for (employee, day, tz) in &groups {
        if let Flow::Stop = write_group(&mut conn, &mut pass, (employee, *day, tz), report).await? {
            break;
        }
    }
    lock.commit().await.map_err(upstream)
}

/// The employee-days the due records fall on. A record with no employee waits in `needs_mapping`
/// (US1.2: never dropped); one in a zone this build cannot resolve is parked with that sentence.
async fn sort_into_days(
    conn: &mut PgConnection,
    due: &[(Row, Date, String)],
    maps: &Maps,
    report: &mut WriteReport,
) -> Result<BTreeSet<(String, Date, String)>> {
    let mut groups = BTreeSet::new();
    for (row, day, tz) in due {
        let Some(employee) = employee_of(row, maps) else {
            let kind = WorkerKind::parse(&row.worker_kind).map_or("worker", WorkerKind::token);
            let why = format!(
                "map the {kind} `{}` to a Gauzy employee; its records wait until then",
                row.worker_ref
            );
            set_state(conn, &row.key, "needs_mapping", &why).await?;
            report.needs_mapping += 1;
            continue;
        };
        if day_window(*day, tz).is_none() {
            let why = format!(
                "billing_tz `{tz}` is a named zone this build cannot resolve yet; it resolves UTC \
                 and fixed offsets until zone rules land with usage reports (spec 039)"
            );
            set_state(conn, &row.key, "parked", &why).await?;
            report.parked += 1;
            continue;
        }
        groups.insert((employee, *day, tz.clone()));
    }
    Ok(groups)
}

#[cfg(test)]
mod tests {
    use time::Duration;

    use super::backoff;

    #[test]
    fn backoff_doubles_from_two_minutes_to_an_hour() {
        assert_eq!(backoff(1), Duration::minutes(2));
        assert_eq!(backoff(2), Duration::minutes(4));
        assert_eq!(backoff(5), Duration::minutes(32));
        assert_eq!(backoff(6), Duration::minutes(60));
        assert_eq!(backoff(40), Duration::minutes(60));
    }
}

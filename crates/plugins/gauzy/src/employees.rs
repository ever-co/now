// SPDX-License-Identifier: Apache-2.0
//! The organisation's employees, read through a stored connection: what the console's mapping
//! picker lists (the connect answer lists them once, and a mapping is often made days later).
//!
//! # A read that can spend a token
//!
//! Gauzy lists employees to the connector user's access token, and an access token comes from a
//! refresh exchange that ROTATES the stored refresh token. So this read:
//!
//! - reuses an access token kept from an earlier read ([`Tokens`]) until shortly before it expires,
//!   and only for the Gauzy and the credential it was issued for — a reconnect to another host
//!   never receives the old one;
//! - refreshes under the connection's planner lock ([`planner_lock`]), taken without waiting, and
//!   seals the rotated token on that same database connection before the lock is released. The
//!   writer refreshes under the same lock, and Gauzy revokes a refresh token once it is spent: two
//!   refreshes racing would leave one side holding a revoked token, and the writer would set the
//!   connection aside as `needs_credentials` although nothing is wrong with it. While the writer
//!   holds it, the read answers [`ListError::Busy`] and the console falls back to a typed id. The
//!   lock and the database connection are let go before the listing itself, which can take Gauzy
//!   its full timeout per page;
//! - runs as a task of its own, so a caller that stops waiting (a page with a deadline, a closed
//!   socket) cannot cancel it between Gauzy rotating the token and the rotated one being sealed;
//! - runs at most [`READS_AT_ONCE`] at a time per process, answering [`ListError::Busy`] beyond
//!   that, so slow Gauzys cannot take the API's database pool;
//! - keeps the writer's rule for a credential Gauzy will not take: a refused refresh, or a `401`
//!   that survives one refresh, sets the connection `needs_credentials`, and the owner is mailed.
//!
//! Only an `active` connection is read. A disconnected one is the seller saying the feed is over,
//! and one waiting for new credentials would only be refused again.
//!
//! Gauzy's own words never reach the console from here: a refusal is a fixed sentence and its
//! status, since the page shows it to people who did not choose that Gauzy. Every call goes through
//! the deployment's one [`Transport`], so the stored URL is judged by `ever_now_gauzy_client::reach`
//! exactly as the writer's calls are.

use std::sync::Arc;

use ever_now_gauzy_client::{Client, EmployeeList, GauzyError, Secret, Transport};
use sqlx::PgPool;
use time::OffsetDateTime;

use crate::Settings;
use crate::seal::{Keys, missing_key_sentence};
use crate::store::{self, Connection};
use crate::writer::{Refresh, Tokens, mark_needs_credentials, planner_lock, refresh_in};

/// How many employee reads one process runs at once. Each holds one database connection at most,
/// and only while it refreshes; the rest of its time is spent waiting on Gauzy.
pub const READS_AT_ONCE: usize = 4;

/// Why the employees were not listed, each with the sentence the console shows beside the typed
/// employee id it falls back to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListError {
    /// The deployment has no `EVER_NOW_GAUZY_SECRET_KEY`, so the stored credential cannot be opened.
    NoKey(String),
    /// The connection is not `active`.
    NotActive(String),
    /// The writer holds the connection's lock, the connection changed under the read, or this
    /// process is already running [`READS_AT_ONCE`] reads.
    Busy(String),
    /// Gauzy did not accept the connector user's token; the connection is now `needs_credentials`.
    Credentials(String),
    /// Gauzy answered, and refused the listing (or the stored URL is one this client does not call).
    Refused(String),
    /// Gauzy did not answer, or answered something unreadable.
    Unavailable(String),
    /// The database failed.
    Storage(String),
}

const AFTER_REFRESH: &str = "Gauzy did not accept the connector user's token, even after a \
                             refresh. Reconnect with a new refresh token.";
const WRITER_BUSY: &str = "Ever Now is writing this feed's records to Gauzy right now, so the employee \
                           list was not read. Reload in a minute to pick from it.";
const READS_FULL: &str = "Ever Now is already reading several Gauzy employee lists, so this one was \
                          not read. Reload in a minute to pick from it.";
const CHANGED: &str = "this Gauzy connection changed while its employees were being read. Reload \
                       to read them again.";
const SILENT: &str = "Gauzy did not answer while its employees were being read. Reload in a \
                      minute to try again.";

fn storage(error: impl core::fmt::Display) -> ListError {
    ListError::Storage(error.to_string())
}

fn not_active(status: &str) -> ListError {
    ListError::NotActive(if status == "disabled" {
        "this Gauzy connection is disconnected, so its employees are not read. Reconnect it to \
         pick from Gauzy's list."
            .to_owned()
    } else {
        "Gauzy does not accept this connection's token, so its employees cannot be read. \
         Reconnect with a fresh refresh token."
            .to_owned()
    })
}

/// The employees of `connection`'s organisation, sorted by name (unnamed last), then id, with
/// whether that is all of them ([`EmployeeList::complete`]).
///
/// # Errors
/// [`ListError`], each variant with its sentence. Nothing but the rotated credential and, on a
/// refused one, the connection's state is ever written.
pub async fn list(
    pool: &PgPool,
    settings: &Settings,
    connection: &Connection,
    now: OffsetDateTime,
) -> Result<EmployeeList, ListError> {
    let Some(keys) = settings.keys.clone() else {
        return Err(ListError::NoKey(missing_key_sentence()));
    };
    if connection.status != "active" {
        return Err(not_active(&connection.status));
    }
    let permit = Arc::clone(&settings.employee_reads)
        .try_acquire_owned()
        .map_err(|_| ListError::Busy(READS_FULL.to_owned()))?;
    let pool = pool.clone();
    let transport = settings.transport.clone();
    let tokens = Arc::clone(&settings.tokens);
    let connection_id = connection.id.clone();
    // Its own task: dropping this future (the caller stopped waiting) leaves the read running to
    // its end, so a token Gauzy rotated is always sealed. The permit goes with it.
    tokio::spawn(async move {
        let _permit = permit;
        read(&pool, &keys, &transport, &tokens, &connection_id, now).await
    })
    .await
    .map_err(|error| ListError::Storage(format!("the employee read stopped: {error}")))?
}

async fn read(
    pool: &PgPool,
    keys: &Keys,
    transport: &Transport,
    tokens: &Tokens,
    connection_id: &str,
    now: OffsetDateTime,
) -> Result<EmployeeList, ListError> {
    // The connection as it stands now: the client is built from the URL the row holds at this
    // moment, and `fresh` checks again under the lock that it still does.
    let connection = {
        let mut conn = pool.acquire().await.map_err(storage)?;
        store::connection_by_id(&mut conn, connection_id)
            .await
            .map_err(storage)?
            .ok_or_else(|| not_active("disabled"))?
    };
    if connection.status != "active" {
        return Err(not_active(&connection.status));
    }
    let client = Client::new(&connection.api_url, transport)
        .map_err(|error| ListError::Refused(error.to_string()))?;
    let access = match tokens.get(&connection, now) {
        Some(kept) => kept,
        None => fresh(pool, keys, tokens, &client, &connection, now).await?,
    };
    let first = ask(&client, &access, &connection).await;
    let answer = if matches!(first, Err(GauzyError::Unauthorized)) {
        tokens.forget(&connection.id);
        let access = fresh(pool, keys, tokens, &client, &connection, now).await?;
        ask(&client, &access, &connection).await
    } else {
        first
    };
    let mut listed = match answer {
        Ok(listed) => listed,
        Err(GauzyError::Unauthorized) => {
            tokens.forget(&connection.id);
            set_aside(pool, &connection, AFTER_REFRESH).await?;
            return Err(ListError::Credentials(AFTER_REFRESH.to_owned()));
        }
        Err(GauzyError::Rejected { status, message }) => {
            tracing::warn!(connection = %connection.id, status, %message, "Gauzy refused the employee list");
            return Err(ListError::Refused(format!(
                "Gauzy refused to list the organisation's employees (status {status})."
            )));
        }
        // The reach rule's own sentence, not Gauzy's.
        Err(GauzyError::Blocked(sentence)) => return Err(ListError::Refused(sentence)),
        Err(GauzyError::Unavailable(why) | GauzyError::Unreadable(why)) => {
            tracing::warn!(connection = %connection.id, %why, "Gauzy did not list its employees");
            return Err(ListError::Unavailable(SILENT.to_owned()));
        }
    };
    listed.employees.sort_by(|a, b| {
        let name = |employee: &ever_now_gauzy_client::Employee| {
            employee.name.as_deref().map(str::to_lowercase)
        };
        match (name(a), name(b)) {
            (Some(left), Some(right)) => left.cmp(&right),
            (Some(_), None) => core::cmp::Ordering::Less,
            (None, Some(_)) => core::cmp::Ordering::Greater,
            (None, None) => core::cmp::Ordering::Equal,
        }
        .then_with(|| a.id.cmp(&b.id))
    });
    Ok(listed)
}

async fn ask(
    client: &Client,
    access: &Secret,
    connection: &Connection,
) -> Result<EmployeeList, GauzyError> {
    client
        .list_employees(access, &connection.tenant_id, &connection.organization_id)
        .await
}

/// A fresh access token from the stored credential: under the planner lock, on one database
/// connection, the credential is read, spent and its rotated successor sealed; the lock goes with
/// the commit, before any listing.
async fn fresh(
    pool: &PgPool,
    keys: &Keys,
    tokens: &Tokens,
    client: &Client,
    connection: &Connection,
    now: OffsetDateTime,
) -> Result<Secret, ListError> {
    let refreshed = {
        let mut guard = pool.acquire().await.map_err(storage)?;
        let mut lock = sqlx::Acquire::begin(&mut *guard).await.map_err(storage)?;
        if !planner_lock(&mut lock, &connection.id)
            .await
            .map_err(storage)?
        {
            return Err(ListError::Busy(WRITER_BUSY.to_owned()));
        }
        let refreshed = refresh_in(&mut lock, keys, client, connection)
            .await
            .map_err(storage)?;
        lock.commit().await.map_err(storage)?;
        refreshed
    };
    match refreshed {
        Refresh::Done(access) => {
            tokens.put(connection, &access, now);
            Ok(access)
        }
        Refresh::Refused(reason) => {
            tokens.forget(&connection.id);
            set_aside(pool, connection, &reason).await?;
            Err(ListError::Credentials(reason))
        }
        Refresh::Changed => Err(ListError::Busy(CHANGED.to_owned())),
        Refresh::Unavailable(why) => {
            tracing::warn!(connection = %connection.id, %why, "Gauzy did not answer a refresh");
            Err(ListError::Unavailable(SILENT.to_owned()))
        }
    }
}

async fn set_aside(pool: &PgPool, connection: &Connection, reason: &str) -> Result<(), ListError> {
    let mut conn = pool.acquire().await.map_err(storage)?;
    mark_needs_credentials(&mut conn, connection, reason)
        .await
        .map_err(storage)?;
    Ok(())
}

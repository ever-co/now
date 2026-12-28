// SPDX-License-Identifier: Apache-2.0
//! Connecting a seller's Gauzy, with the test call that proves the connection works (US1.1, FR-010).
//!
//! # The test call, and why it is made before anything is stored
//!
//! A connection that stores a token Gauzy will refuse is a backlog that only grows, discovered by a
//! seller whose timesheets stay empty. So a connect exchanges the refresh token, reads the
//! organisation's employees (the list the mapping is made from) and reads the connector user's
//! permissions — `ALLOW_MANUAL_TIME` to create, `ALLOW_MODIFY_TIME` to correct,
//! `ALLOW_DELETE_TIME` for a correction to zero, and `CHANGE_SELECTED_EMPLOYEE`, which Gauzy
//! requires to log time for an employee who is not the caller (`canManageEmployee`) — and only
//! then seals and stores the token Gauzy answered with. Gauzy ROTATES a refresh token on use, so
//! the one stored is the new one; the one the seller pasted is spent by the test either way.
//!
//! # The URL rule
//!
//! `ever_now_gauzy_client::reach`: `https` to a public address, judged on the parsed URL, and plain
//! `http` to loopback only on a development deployment. The address the test call reaches is
//! checked again on every connection the worker makes later.
//!
//! # One Gauzy per feed
//!
//! A reconnect keeps the connection's id, its employee map and its records, so it continues
//! without duplicates. That is only true for the SAME Gauzy organisation: the map holds that
//! organisation's employee ids and the records its time-log ids. A connect that names another
//! Gauzy (URL, tenant or organisation) is refused while the feed is live; after a disconnect it
//! starts the feed afresh — the map is cleared and the records are written into the new
//! organisation.

use ever_now_core::EverNowError;
use ever_now_gauzy_client::reach::check_url;
use ever_now_gauzy_client::{
    ALLOW_DELETE_TIME, ALLOW_MANUAL_TIME, ALLOW_MODIFY_TIME, CHANGE_SELECTED_EMPLOYEE, Client,
    Employee, GauzyError, Secret, Transport,
};
use sqlx::PgConnection;

use crate::seal::{CredentialKey, missing_key_sentence};
use crate::store::{self, Connection, ConnectionInput, Owner};

/// The permissions the connection test requires of the connector user.
pub const REQUIRED: [&str; 4] = [
    ALLOW_MANUAL_TIME,
    ALLOW_MODIFY_TIME,
    ALLOW_DELETE_TIME,
    CHANGE_SELECTED_EMPLOYEE,
];

/// What a seller enters to connect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectRequest {
    /// The Gauzy API URL.
    pub api_url: String,
    /// The tenant.
    pub tenant_id: String,
    /// The organisation.
    pub organization_id: String,
    /// The default project, if any.
    pub default_project_id: Option<String>,
    /// The connector user's refresh token. Never stored as given, never returned, never logged.
    pub refresh_token: Secret,
}

/// Why a connect was refused, each with the sentence a seller is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectError {
    /// The deployment has no `EVER_NOW_GAUZY_SECRET_KEY` (US1.3: fail closed).
    NoKey(String),
    /// The input is not usable as given (the URL rule included).
    Invalid(String),
    /// Gauzy answered, and said no.
    Refused(String),
    /// Gauzy did not answer.
    Unavailable(String),
    /// Another connect won a race, or the feed is live on another Gauzy.
    Conflict(String),
    /// The database failed.
    Storage(String),
}

/// What a successful connect returns: the stored connection and the employees to map to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connected {
    /// The connection, `active`.
    pub connection: Connection,
    /// The organisation's employees.
    pub employees: Vec<Employee>,
}

fn field(name: &str, value: &str, limit: usize) -> Result<String, ConnectError> {
    let value = value.trim();
    if value.is_empty() || value.len() > limit {
        return Err(ConnectError::Invalid(format!(
            "`{name}` must be given, at most {limit} characters"
        )));
    }
    Ok(value.to_owned())
}

fn refused(step: &str, error: GauzyError) -> ConnectError {
    match error {
        GauzyError::Unauthorized => ConnectError::Refused(format!(
            "Gauzy did not accept the connector user's token while {step}. Sign in to Gauzy as the \
             connector user and paste a fresh refresh token."
        )),
        GauzyError::Rejected { status, message } => ConnectError::Refused(format!(
            "Gauzy refused the test call while {step} ({status}): {message}"
        )),
        GauzyError::Blocked(sentence) => ConnectError::Invalid(sentence),
        GauzyError::Unavailable(why) | GauzyError::Unreadable(why) => {
            ConnectError::Unavailable(format!("Gauzy did not answer while {step}: {why}"))
        }
    }
}

/// The URL as a connection stores it: the parsed origin, so two spellings of one Gauzy compare
/// equal.
fn normalised(api_url: &str, transport: &Transport) -> Result<String, ConnectError> {
    let base = check_url(api_url, transport.reach()).map_err(ConnectError::Invalid)?;
    Ok(base.origin().ascii_serialization())
}

/// Whether `existing` points at another Gauzy than `input`.
fn another_gauzy(existing: &Connection, input: &ConnectionInput, transport: &Transport) -> bool {
    let stored = check_url(&existing.api_url, transport.reach())
        .map(|base| base.origin().ascii_serialization())
        .unwrap_or_default();
    stored != input.api_url
        || existing.tenant_id != input.tenant_id
        || existing.organization_id != input.organization_id
}

fn storage(error: EverNowError) -> ConnectError {
    match error {
        EverNowError::Conflict(sentence) => ConnectError::Conflict(sentence),
        other => ConnectError::Storage(other.to_string()),
    }
}

/// Connects (or reconnects) the owner's Gauzy: validates, runs the test call, seals and stores.
///
/// # Errors
/// [`ConnectError`], each variant carrying the sentence a seller is shown. Nothing is stored on any
/// error.
pub async fn connect(
    conn: &mut PgConnection,
    key: Option<&CredentialKey>,
    transport: &Transport,
    owner: &Owner,
    request: &ConnectRequest,
    by: &str,
) -> Result<Connected, ConnectError> {
    let Some(key) = key else {
        return Err(ConnectError::NoKey(missing_key_sentence()));
    };
    let input = ConnectionInput {
        api_url: normalised(&field("api_url", &request.api_url, 300)?, transport)?,
        tenant_id: field("tenant_id", &request.tenant_id, 100)?,
        organization_id: field("organization_id", &request.organization_id, 100)?,
        default_project_id: match request.default_project_id.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(project) => Some(field("default_project_id", project, 100)?),
        },
    };
    field("refresh_token", request.refresh_token.expose(), 4_096)?;
    let existing = store::connection_for(conn, owner).await.map_err(storage)?;
    let fresh_start = match &existing {
        Some(existing) if another_gauzy(existing, &input, transport) => {
            if existing.status != "disabled" {
                return Err(ConnectError::Conflict(
                    "this feed writes to another Gauzy organisation, and its employee map and \
                     records hold that organisation's ids. Disconnect it first: connecting a \
                     different Gauzy then starts the feed afresh, with a new map."
                        .to_owned(),
                ));
            }
            true
        }
        _ => false,
    };
    let client = Client::new(&input.api_url, transport)
        .map_err(|error| ConnectError::Invalid(error.to_string()))?;
    let pair = client
        .refresh(&request.refresh_token)
        .await
        .map_err(|error| refused("exchanging the refresh token", error))?;
    let employees = client
        .employees(&pair.access, &input.tenant_id, &input.organization_id)
        .await
        .map_err(|error| refused("reading the organisation's employees", error))?;
    let held = client
        .permissions(&pair.access, &input.tenant_id)
        .await
        .map_err(|error| refused("reading the connector user's permissions", error))?;
    let missing: Vec<&str> = REQUIRED
        .into_iter()
        .filter(|permission| !held.iter().any(|held| held == permission))
        .collect();
    if !missing.is_empty() {
        return Err(ConnectError::Refused(format!(
            "the connector user lacks {} in Gauzy: give its role those permissions, then connect \
             again with a fresh refresh token (the one entered was spent by this test)",
            missing.join(", ")
        )));
    }
    let mut tx = sqlx::Acquire::begin(&mut *conn)
        .await
        .map_err(|error| ConnectError::Storage(error.to_string()))?;
    let connection = store::save_connection(&mut tx, key, owner, &input, pair.refresh.expose(), by)
        .await
        .map_err(storage)?;
    if fresh_start {
        store::forget_gauzy(&mut tx, &connection.id)
            .await
            .map_err(storage)?;
    }
    tx.commit()
        .await
        .map_err(|error| ConnectError::Storage(error.to_string()))?;
    Ok(Connected {
        connection,
        employees,
    })
}

#[cfg(test)]
mod tests {
    use ever_now_gauzy_client::Reach;
    use ever_now_gauzy_client::reach::check_url;

    /// The reach rule, which `ever_now_gauzy_client::reach` owns — held to the same cases here,
    /// plus the private addresses a prefix check would let through.
    #[test]
    fn https_anywhere_and_http_only_to_loopback() {
        let allowed = |url: &str, reach: Reach| check_url(url, reach).is_ok();
        assert!(allowed("https://api.gauzy.example", Reach::PUBLIC));
        assert!(allowed("http://127.0.0.1:4100", Reach::WITH_LOOPBACK));
        assert!(allowed("http://localhost:4100/api", Reach::WITH_LOOPBACK));
        // The controls: plain http elsewhere, a loopback-looking prefix, no scheme, no host — and
        // loopback itself on a production reach.
        for reach in [Reach::PUBLIC, Reach::WITH_LOOPBACK] {
            assert!(!allowed("http://gauzy.example", reach));
            assert!(!allowed("http://127.0.0.1.evil.test/", reach));
            assert!(!allowed("gauzy.example", reach));
            assert!(!allowed("https://", reach));
            assert!(!allowed("https://10.0.0.1", reach));
        }
        assert!(!allowed("http://127.0.0.1:4100", Reach::PUBLIC));
    }
}

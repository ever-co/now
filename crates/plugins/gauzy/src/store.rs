// SPDX-License-Identifier: Apache-2.0
//! The connector's own rows: connections, the employee map, the records, the consumed outbox rows.
//!
//! Nothing here reads another plugin's tables (constitution I). An account's workspace is core
//! identity (`ever_now_auth`), and a slot reaches this plugin as [`crate::record::SlotFacts`] from
//! the composition root, which reads it through the auction plugin's store.

use ever_now_core::{EverNowError, Result};
use ever_now_gauzy_client::Secret;
use sqlx::{PgConnection, Row as _};
use time::OffsetDateTime;

use crate::record::{Draft, UsageAccepted, WorkerKind, usage_drafts};
use crate::seal::{CredentialKey, Keys};
use crate::upstream;

/// The states a record waits in for a person — the console's attention list, and what "retry"
/// and a mapping send back to the writer.
pub const WAITING: [&str; 3] = ["needs_mapping", "parked", "blocked_by_existing_time"];

/// Whose feed a connection is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Owner {
    /// A seller workspace's (managed by its owners and admins).
    Workspace(String),
    /// A seller account's that has no workspace (managed by the seller).
    Account(String),
}

impl Owner {
    fn columns(&self) -> (Option<&str>, Option<&str>) {
        match self {
            Self::Workspace(id) => (Some(id), None),
            Self::Account(id) => (None, Some(id)),
        }
    }
}

/// One connection, as every surface may see it — the credential is not a field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    /// The id (a ULID); the credential's AAD.
    pub id: String,
    /// Whose feed.
    pub owner: Owner,
    /// The Gauzy API URL.
    pub api_url: String,
    /// The Gauzy tenant.
    pub tenant_id: String,
    /// The Gauzy organisation.
    pub organization_id: String,
    /// The project a record goes to when its mapping names none.
    pub default_project_id: Option<String>,
    /// `active` | `needs_credentials` | `disabled`.
    pub status: String,
    /// Why it is not `active`.
    pub status_reason: Option<String>,
    /// When the status was last entered.
    pub status_since: OffsetDateTime,
    /// When a write last reached Gauzy.
    pub last_write_at: Option<OffsetDateTime>,
    /// Who connected it.
    pub created_by: String,
}

/// The connection columns every read selects: a macro, so each statement stays a literal.
macro_rules! connection_columns {
    () => {
        "id, workspace_id, account_id, api_url, tenant_id, organization_id, default_project_id, \
         status, status_reason, status_since, last_write_at, created_by"
    };
}

fn read_connection(row: &sqlx::postgres::PgRow) -> Result<Connection> {
    let workspace: Option<String> = row.try_get("workspace_id").map_err(upstream)?;
    let account: Option<String> = row.try_get("account_id").map_err(upstream)?;
    let owner = match (workspace, account) {
        (Some(id), None) => Owner::Workspace(id),
        (None, Some(id)) => Owner::Account(id),
        _ => {
            return Err(EverNowError::internal(
                "a Gauzy connection without exactly one owner",
            ));
        }
    };
    Ok(Connection {
        id: row.try_get("id").map_err(upstream)?,
        owner,
        api_url: row.try_get("api_url").map_err(upstream)?,
        tenant_id: row.try_get("tenant_id").map_err(upstream)?,
        organization_id: row.try_get("organization_id").map_err(upstream)?,
        default_project_id: row.try_get("default_project_id").map_err(upstream)?,
        status: row.try_get("status").map_err(upstream)?,
        status_reason: row.try_get("status_reason").map_err(upstream)?,
        status_since: row.try_get("status_since").map_err(upstream)?,
        last_write_at: row.try_get("last_write_at").map_err(upstream)?,
        created_by: row.try_get("created_by").map_err(upstream)?,
    })
}

/// The owner's connection, if it has one.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn connection_for(conn: &mut PgConnection, owner: &Owner) -> Result<Option<Connection>> {
    let (workspace, account) = owner.columns();
    let row = sqlx::query(concat!(
        "SELECT ",
        connection_columns!(),
        " FROM p_gauzy.connection
          WHERE ($1::TEXT IS NOT NULL AND workspace_id = $1)
             OR ($2::TEXT IS NOT NULL AND account_id = $2)"
    ))
    .bind(workspace)
    .bind(account)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.as_ref().map(read_connection).transpose()
}

/// One connection by id.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn connection_by_id(conn: &mut PgConnection, id: &str) -> Result<Option<Connection>> {
    let row = sqlx::query(concat!(
        "SELECT ",
        connection_columns!(),
        " FROM p_gauzy.connection WHERE id = $1"
    ))
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.as_ref().map(read_connection).transpose()
}

/// What a connect stores besides the credential.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionInput {
    /// The Gauzy API URL, already checked against the URL rule.
    pub api_url: String,
    /// The tenant.
    pub tenant_id: String,
    /// The organisation.
    pub organization_id: String,
    /// The default project.
    pub default_project_id: Option<String>,
}

/// Stores (or re-stores) the owner's connection as `active`, with `credential` sealed under `key`.
///
/// A reconnect keeps the row's id, so the map and every record — and with them the record-key to
/// time-log map that stops duplicates — carry over (spec edge case "disconnecting").
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure; [`EverNowError::Internal`] if sealing fails.
pub async fn save_connection(
    conn: &mut PgConnection,
    key: &CredentialKey,
    owner: &Owner,
    input: &ConnectionInput,
    credential: &str,
    by: &str,
) -> Result<Connection> {
    let id = match connection_for(conn, owner).await? {
        Some(existing) => existing.id,
        None => ulid::Ulid::new().to_string(),
    };
    let (ciphertext, nonce) = key.seal(&id, credential)?;
    let (workspace, account) = owner.columns();
    let row = sqlx::query(concat!(
        "INSERT INTO p_gauzy.connection
             (id, workspace_id, account_id, api_url, tenant_id, organization_id, default_project_id,
              credential_ciphertext, credential_nonce, credential_key_id, status, status_reason,
              status_since, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, 'active', NULL, now(), $11)
         ON CONFLICT (id) DO UPDATE SET
             api_url = EXCLUDED.api_url, tenant_id = EXCLUDED.tenant_id,
             organization_id = EXCLUDED.organization_id,
             default_project_id = EXCLUDED.default_project_id,
             credential_ciphertext = EXCLUDED.credential_ciphertext,
             credential_nonce = EXCLUDED.credential_nonce,
             credential_key_id = EXCLUDED.credential_key_id,
             status = 'active', status_reason = NULL, status_since = now(), updated_at = now()
         RETURNING ",
        connection_columns!(),
        ""
    ))
    .bind(&id)
    .bind(workspace)
    .bind(account)
    .bind(&input.api_url)
    .bind(&input.tenant_id)
    .bind(&input.organization_id)
    .bind(&input.default_project_id)
    .bind(&ciphertext)
    .bind(&nonce)
    .bind(key.id())
    .bind(by)
    .fetch_one(&mut *conn)
    .await
    .map_err(|error| match &error {
        // Two connects for an owner that had none raced, and the other one won the owner's
        // unique index: a conflict the caller can retry, not a storage failure.
        sqlx::Error::Database(database) if database.code().as_deref() == Some("23505") => {
            EverNowError::conflict(
                "another connect for this feed finished first; read the connection and try again",
            )
        }
        _ => upstream(error),
    })?;
    read_connection(&row)
}

/// Forgets everything a connection knew about the Gauzy organisation it pointed at: the employee
/// map (its ids are that organisation's) and every record's time-log id, so the records are written
/// afresh into the organisation it points at now. Called by a reconnect that changes the Gauzy —
/// only after a disconnect, which is the seller saying the old feed is over.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn forget_gauzy(conn: &mut PgConnection, connection_id: &str) -> Result<()> {
    sqlx::query("DELETE FROM p_gauzy.employee_map WHERE connection_id = $1")
        .bind(connection_id)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    sqlx::query(
        "UPDATE p_gauzy.record
            SET gauzy_time_log_id = NULL, started_at = NULL, stopped_at = NULL,
                written_version = NULL, written_minutes = NULL, written_employee_id = NULL,
                state = CASE WHEN minutes = 0 THEN 'corrected_to_zero' ELSE 'pending' END,
                attempts = 0, first_failed_at = NULL, last_error = NULL, next_at = now(),
                updated_at = now()
          WHERE connection_id = $1",
    )
    .bind(connection_id)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// The connection's credential, opened. Never leaves the plugin and the worker.
///
/// Opened with whichever of the deployment's keys sealed it (`credential_key_id`); one sealed under
/// the key being rotated out is re-sealed under the current key before it is returned.
///
/// # Errors
/// [`EverNowError::NotFound`] for an unknown connection; [`EverNowError::Forbidden`] with the console's
/// sentence when no key this deployment holds opens it — a key changed without keeping the old one,
/// or a row moved between connections.
pub async fn open_credential(
    conn: &mut PgConnection,
    keys: &Keys,
    connection_id: &str,
) -> Result<Secret> {
    let row = sqlx::query(
        "SELECT credential_ciphertext, credential_nonce, credential_key_id
           FROM p_gauzy.connection WHERE id = $1",
    )
    .bind(connection_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?
    .ok_or_else(|| EverNowError::not_found(format!("Gauzy connection `{connection_id}`")))?;
    let ciphertext: Vec<u8> = row.try_get("credential_ciphertext").map_err(upstream)?;
    let nonce: Vec<u8> = row.try_get("credential_nonce").map_err(upstream)?;
    let key_id: String = row.try_get("credential_key_id").map_err(upstream)?;
    let opened = keys
        .open(connection_id, &key_id, &ciphertext, &nonce)
        .map_err(EverNowError::forbidden)?;
    if opened.reseal {
        // Only over the ciphertext just opened: a reconnect since then stored a credential of its
        // own, which an old one must never overwrite.
        let (resealed, renonce) = keys
            .current
            .seal(connection_id, opened.credential.expose())?;
        sqlx::query(
            "UPDATE p_gauzy.connection
                SET credential_ciphertext = $2, credential_nonce = $3, credential_key_id = $4,
                    updated_at = now()
              WHERE id = $1 AND credential_ciphertext = $5",
        )
        .bind(connection_id)
        .bind(&resealed)
        .bind(&renonce)
        .bind(keys.current.id())
        .bind(&ciphertext)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    }
    Ok(opened.credential)
}

/// Re-seals the credential after Gauzy rotated it. Gauzy revokes the spent refresh token, so this
/// is written the moment the exchange answers, before any time log is.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn store_rotated_credential(
    conn: &mut PgConnection,
    key: &CredentialKey,
    connection_id: &str,
    credential: &str,
) -> Result<()> {
    let (ciphertext, nonce) = key.seal(connection_id, credential)?;
    sqlx::query(
        "UPDATE p_gauzy.connection
            SET credential_ciphertext = $2, credential_nonce = $3, credential_key_id = $4,
                updated_at = now()
          WHERE id = $1",
    )
    .bind(connection_id)
    .bind(&ciphertext)
    .bind(&nonce)
    .bind(key.id())
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// [`store_rotated_credential`], only while the row still names the Gauzy and connection period
/// the refresh ran for (`connection` as the caller read it). Connecting takes no lock, so a
/// reconnect to another Gauzy during the exchange must not receive this Gauzy's rotated token.
/// `false`: the row changed, nothing was written.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn store_rotated_credential_bound(
    conn: &mut PgConnection,
    key: &CredentialKey,
    connection: &Connection,
    credential: &str,
) -> Result<bool> {
    let (ciphertext, nonce) = key.seal(&connection.id, credential)?;
    let written = sqlx::query(
        "UPDATE p_gauzy.connection
            SET credential_ciphertext = $2, credential_nonce = $3, credential_key_id = $4,
                updated_at = now()
          WHERE id = $1 AND api_url = $5 AND tenant_id = $6 AND organization_id = $7
            AND status_since = $8",
    )
    .bind(&connection.id)
    .bind(&ciphertext)
    .bind(&nonce)
    .bind(key.id())
    .bind(&connection.api_url)
    .bind(&connection.tenant_id)
    .bind(&connection.organization_id)
    .bind(connection.status_since)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?
    .rows_affected();
    Ok(written == 1)
}

/// Stops new writes. The map and the records stay, so a reconnect continues without duplicates.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn disconnect(conn: &mut PgConnection, owner: &Owner) -> Result<Option<Connection>> {
    let Some(existing) = connection_for(conn, owner).await? else {
        return Ok(None);
    };
    let row = sqlx::query(concat!(
        "UPDATE p_gauzy.connection
            SET status = 'disabled', status_reason = 'disconnected in the console',
                status_since = now(), updated_at = now()
          WHERE id = $1
         RETURNING ",
        connection_columns!(),
        ""
    ))
    .bind(&existing.id)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)?;
    read_connection(&row).map(Some)
}

/// One mapping: a worker's time goes to this employee (and project).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mapping {
    /// The worker's kind.
    pub worker_kind: WorkerKind,
    /// The worker.
    pub worker_ref: String,
    /// The Gauzy employee.
    pub employee_id: String,
    /// The Gauzy project, else the connection's default.
    pub project_id: Option<String>,
}

/// Maps a worker, and sends its waiting `needs_mapping` records back to the writer.
///
/// Records already in Gauzy keep the employee they were written under: moving a written log
/// between employees is a delete and a create, which is the seller's call in Gauzy, not ours.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn put_mapping(
    conn: &mut PgConnection,
    connection_id: &str,
    mapping: &Mapping,
) -> Result<u64> {
    sqlx::query(
        "INSERT INTO p_gauzy.employee_map
             (connection_id, worker_kind, worker_ref, employee_id, project_id)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (connection_id, worker_kind, worker_ref) DO UPDATE SET
             employee_id = EXCLUDED.employee_id, project_id = EXCLUDED.project_id,
             updated_at = now()",
    )
    .bind(connection_id)
    .bind(mapping.worker_kind.token())
    .bind(&mapping.worker_ref)
    .bind(&mapping.employee_id)
    .bind(&mapping.project_id)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    let released = sqlx::query(
        "UPDATE p_gauzy.record
            SET state = 'pending', last_error = NULL, attempts = 0, first_failed_at = NULL,
                next_at = now(), updated_at = now()
          WHERE connection_id = $1 AND worker_kind = $2 AND worker_ref = $3
            AND state IN ('needs_mapping', 'blocked_by_existing_time')",
    )
    .bind(connection_id)
    .bind(mapping.worker_kind.token())
    .bind(&mapping.worker_ref)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(released.rows_affected())
}

/// Removes a worker's mapping, and returns what it was — `None` when the worker had none.
///
/// Only the map row goes. A record already in Gauzy keeps the employee it was written under (the
/// writer reads `written_employee_id` before the map), so a later version of it still corrects that
/// log; a record not yet written finds no employee on the next pass and waits in `needs_mapping`
/// until the worker is mapped again — never dropped (US1.2).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn remove_mapping(
    conn: &mut PgConnection,
    connection_id: &str,
    kind: WorkerKind,
    worker_ref: &str,
) -> Result<Option<Mapping>> {
    let row = sqlx::query(
        "DELETE FROM p_gauzy.employee_map
          WHERE connection_id = $1 AND worker_kind = $2 AND worker_ref = $3
         RETURNING employee_id, project_id",
    )
    .bind(connection_id)
    .bind(kind.token())
    .bind(worker_ref)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.map(|row| {
        Ok(Mapping {
            worker_kind: kind,
            worker_ref: worker_ref.to_owned(),
            employee_id: row.try_get("employee_id").map_err(upstream)?,
            project_id: row.try_get("project_id").map_err(upstream)?,
        })
    })
    .transpose()
}

/// Every mapping of a connection.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn mappings(conn: &mut PgConnection, connection_id: &str) -> Result<Vec<Mapping>> {
    let rows = sqlx::query(
        "SELECT worker_kind, worker_ref, employee_id, project_id FROM p_gauzy.employee_map
          WHERE connection_id = $1 ORDER BY worker_kind, worker_ref",
    )
    .bind(connection_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            let kind: String = row.try_get("worker_kind").map_err(upstream)?;
            Ok(Mapping {
                worker_kind: WorkerKind::parse(&kind)
                    .ok_or_else(|| EverNowError::internal("an unknown worker kind is stored"))?,
                worker_ref: row.try_get("worker_ref").map_err(upstream)?,
                employee_id: row.try_get("employee_id").map_err(upstream)?,
                project_id: row.try_get("project_id").map_err(upstream)?,
            })
        })
        .collect()
}

/// Stores a built record, or a higher version of one (FR-008).
///
/// **A lower or equal version changes nothing** — that is the whole of "v1 replayed after v2 is
/// ignored", and it is the `WHERE` below, not a read before the write. A higher version keeps the
/// row's Gauzy id, so the writer UPDATES the log rather than creating a second one; a correction to
/// zero of a record never written is settled here, with nothing to delete.
///
/// Returns whether the row changed.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn upsert_draft(
    conn: &mut PgConnection,
    connection_id: &str,
    draft: &Draft,
    hold_until: Option<OffsetDateTime>,
) -> Result<bool> {
    let (window_start, window_end) = draft.window.unzip();
    let changed = sqlx::query(
        "INSERT INTO p_gauzy.record AS r
             (record_key, connection_id, source, seller_handle, slot_id, billing_day, billing_tz,
              worker_kind, worker_ref, minutes, version, report_id, reason, window_start,
              window_end, state, hold_until)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15,
                 CASE WHEN $10 = 0 THEN 'corrected_to_zero' ELSE 'pending' END, $16)
         ON CONFLICT (record_key) DO UPDATE SET
             minutes = EXCLUDED.minutes, version = EXCLUDED.version,
             report_id = EXCLUDED.report_id, reason = EXCLUDED.reason,
             window_start = EXCLUDED.window_start, window_end = EXCLUDED.window_end,
             state = CASE
                 WHEN EXCLUDED.minutes = 0
                      AND (r.gauzy_time_log_id IS NULL OR r.state = 'corrected_to_zero')
                     THEN 'corrected_to_zero'
                 ELSE 'pending' END,
             -- A log corrected to zero was soft-deleted in Gauzy and cannot be updated back; a
             -- later non-zero version is a new log.
             gauzy_time_log_id = CASE WHEN r.state = 'corrected_to_zero' AND EXCLUDED.minutes > 0
                                      THEN NULL ELSE r.gauzy_time_log_id END,
             attempts = 0, first_failed_at = NULL, last_error = NULL, next_at = now(),
             updated_at = now()
         WHERE r.version < EXCLUDED.version",
    )
    .bind(&draft.record_key)
    .bind(connection_id)
    .bind(draft.source.token())
    .bind(&draft.seller_handle)
    .bind(&draft.slot_id)
    .bind(draft.billing_day)
    .bind(&draft.billing_tz)
    .bind(draft.worker_kind.token())
    .bind(&draft.worker_ref)
    .bind(draft.minutes)
    .bind(draft.version)
    .bind(&draft.report_id)
    .bind(&draft.reason)
    .bind(window_start)
    .bind(window_end)
    .bind(hold_until)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(changed.rows_affected() > 0)
}

/// A slot refunded in full after its records were built: each becomes a correction to zero.
///
/// A record still held, or never written, is settled here; a written one goes back to the writer,
/// which soft-deletes its log (FR-008). Idempotent: a second refund event finds nothing above zero.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn correct_slot_to_zero(conn: &mut PgConnection, slot_id: &str) -> Result<u64> {
    let changed = sqlx::query(
        "UPDATE p_gauzy.record
            SET version = version + 1, minutes = 0, hold_until = NULL,
                state = CASE WHEN gauzy_time_log_id IS NULL OR state = 'corrected_to_zero'
                             THEN 'corrected_to_zero' ELSE 'pending' END,
                attempts = 0, first_failed_at = NULL, last_error = NULL, next_at = now(),
                updated_at = now()
          WHERE slot_id = $1 AND source = 'ever_now_slot' AND minutes > 0",
    )
    .bind(slot_id)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(changed.rows_affected())
}

/// Stores one accepted usage version's records (Feature 039's `usage.accepted`), as one report.
///
/// Two rules a version-by-version upsert alone does not keep:
///
/// - **The key's slot is pinned at the report's first version.** The key names the pool a version
///   drew from first, and a later version can draw from another pool first; keyed afresh it would
///   be a second record of the same minutes. Every version of a report reuses the slot its first
///   stored version used.
/// - **A worker a newer version no longer names is corrected to zero.** A correction that moves an
///   engagement's minutes from one instance to another must take them off the first, or the day
///   is counted twice.
///
/// Returns how many records changed.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn apply_usage(
    conn: &mut PgConnection,
    connection_id: &str,
    owner_ref: &str,
    seller: &str,
    usage: &UsageAccepted,
) -> Result<usize> {
    let pinned: Option<String> = sqlx::query_scalar(
        "SELECT slot_id FROM p_gauzy.record
          WHERE connection_id = $1 AND report_id = $2 AND source = 'ever_now_usage'
          ORDER BY version, created_at LIMIT 1",
    )
    .bind(connection_id)
    .bind(&usage.report_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    let drafts = usage_drafts(owner_ref, seller, usage, pinned.as_deref());
    let mut changed = 0;
    for draft in &drafts {
        if upsert_draft(conn, connection_id, draft, None).await? {
            changed += 1;
        }
    }
    let named: Vec<&str> = drafts
        .iter()
        .map(|draft| draft.record_key.as_str())
        .collect();
    let dropped = sqlx::query(
        "UPDATE p_gauzy.record
            SET version = $3, minutes = 0,
                state = CASE WHEN gauzy_time_log_id IS NULL OR state = 'corrected_to_zero'
                             THEN 'corrected_to_zero' ELSE 'pending' END,
                attempts = 0, first_failed_at = NULL, last_error = NULL, next_at = now(),
                updated_at = now()
          WHERE connection_id = $1 AND report_id = $2 AND source = 'ever_now_usage'
            AND version < $3 AND NOT (record_key = ANY($4))",
    )
    .bind(connection_id)
    .bind(&usage.report_id)
    .bind(usage.version)
    .bind(named.as_slice())
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(changed + usize::try_from(dropped.rows_affected()).unwrap_or(usize::MAX))
}

/// Sends a connection's parked records — and the ones blocked by time Gauzy already held — back
/// to the writer (the console's "retry parked", once the seller fixed the cause in Gauzy).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn retry_parked(conn: &mut PgConnection, connection_id: &str) -> Result<u64> {
    let changed = sqlx::query(
        "UPDATE p_gauzy.record
            SET state = 'pending', attempts = 0, first_failed_at = NULL, last_error = NULL,
                next_at = now(), updated_at = now()
          WHERE connection_id = $1 AND state IN ('parked', 'blocked_by_existing_time')",
    )
    .bind(connection_id)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(changed.rows_affected())
}

/// One record the console lists because somebody has to act on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attention {
    /// The record key.
    pub record_key: String,
    /// `needs_mapping`, `parked` or `blocked_by_existing_time`.
    pub state: String,
    /// The worker's kind.
    pub worker_kind: String,
    /// The worker.
    pub worker_ref: String,
    /// The billing day, `YYYY-MM-DD`.
    pub billing_day: String,
    /// Minutes.
    pub minutes: i32,
    /// Why, in Gauzy's words or ours.
    pub reason: Option<String>,
}

/// A connection's state for the console (FR-014): counts, the backlog, and what needs a person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    /// The connection.
    pub connection: Connection,
    /// Records waiting to be written (held ones included).
    pub backlog: i64,
    /// Held until a buyer's refusal window closes.
    pub held: i64,
    /// In Gauzy and current.
    pub written: i64,
    /// Corrected to zero.
    pub corrected_to_zero: i64,
    /// Waiting for a mapping.
    pub needs_mapping: i64,
    /// Parked with a reason.
    pub parked: i64,
    /// Not written because Gauzy already holds other time of the employee over its window.
    pub blocked_by_existing_time: i64,
    /// One page of the records waiting for a person ([`WAITING`]), oldest first, at most
    /// [`WAITING_PAGE`].
    pub attention: Vec<Attention>,
    /// The cursor of the page before this one ([`WaitingCursor::Before`]), `None` on the first.
    pub attention_previous: Option<String>,
    /// The cursor of the page after this one ([`WaitingCursor::After`]), `None` on the last.
    pub attention_next: Option<String>,
    /// The mappings.
    pub mappings: Vec<Mapping>,
}

/// How many waiting records one page of the console's read lists.
pub const WAITING_PAGE: i64 = 50;

/// Where a page of the waiting list starts: after the row a cursor names, or before it.
///
/// A cursor is `{billing_day}|{record_key}` — the list's own order (`billing_day, record_key`), in
/// the row the caller already holds. Readable rather than opaque for the reason
/// `GET /v1/my/overview`'s are: it hides no query plan, and an integrator can see what it asks for.
/// The day is first and never holds a `|`, so a record key that does is still read whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WaitingCursor {
    /// The page whose rows come after this one.
    After(time::Date, String),
    /// The page whose rows come before this one.
    Before(time::Date, String),
}

impl WaitingCursor {
    /// `None` for a cursor that is not `{YYYY-MM-DD}|{record_key}`: a stale or hand-edited link is
    /// answered with the first page, not refused (the overview's rule).
    #[must_use]
    pub fn parse(raw: &str, after: bool) -> Option<Self> {
        let (day, key) = raw.split_once('|')?;
        if key.is_empty() {
            return None;
        }
        let day = time::Date::parse(
            day,
            time::macros::format_description!("[year]-[month]-[day]"),
        )
        .ok()?;
        Some(if after {
            Self::After(day, key.to_owned())
        } else {
            Self::Before(day, key.to_owned())
        })
    }
}

/// The cursor naming one listed record.
fn cursor_of(record: &Attention) -> String {
    format!("{}|{}", record.billing_day, record.record_key)
}

fn read_attention(row: &sqlx::postgres::PgRow) -> Result<Attention> {
    Ok(Attention {
        record_key: row.try_get("record_key").map_err(upstream)?,
        state: row.try_get("state").map_err(upstream)?,
        worker_kind: row.try_get("worker_kind").map_err(upstream)?,
        worker_ref: row.try_get("worker_ref").map_err(upstream)?,
        billing_day: row.try_get("day").map_err(upstream)?,
        minutes: row.try_get("minutes").map_err(upstream)?,
        reason: row.try_get("last_error").map_err(upstream)?,
    })
}

/// One page of the waiting list, oldest first. Keyset, not offset: a record written while somebody
/// pages leaves the list without shifting a row from one page onto the next.
async fn waiting_page(
    conn: &mut PgConnection,
    connection_id: &str,
    cursor: Option<&WaitingCursor>,
) -> Result<Vec<Attention>> {
    let (day, key, before) = match cursor {
        None => (None, None, false),
        Some(WaitingCursor::After(day, key)) => (Some(*day), Some(key.as_str()), false),
        Some(WaitingCursor::Before(day, key)) => (Some(*day), Some(key.as_str()), true),
    };
    // Two literal statements rather than one assembled: the direction decides the comparison AND
    // the order, and a page before a cursor is read newest-first, then turned around.
    let rows = if before {
        sqlx::query(
            "SELECT record_key, state, worker_kind, worker_ref, billing_day::TEXT AS day, minutes,
                    last_error
               FROM p_gauzy.record
              WHERE connection_id = $1 AND state = ANY($2)
                AND (billing_day, record_key) < ($3::DATE, $4::TEXT)
              ORDER BY billing_day DESC, record_key DESC LIMIT $5",
        )
    } else {
        sqlx::query(
            "SELECT record_key, state, worker_kind, worker_ref, billing_day::TEXT AS day, minutes,
                    last_error
               FROM p_gauzy.record
              WHERE connection_id = $1 AND state = ANY($2)
                AND ($3::DATE IS NULL OR (billing_day, record_key) > ($3::DATE, $4::TEXT))
              ORDER BY billing_day, record_key LIMIT $5",
        )
    }
    .bind(connection_id)
    .bind(WAITING.as_slice())
    .bind(day)
    .bind(key)
    .bind(WAITING_PAGE)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    let mut page = rows
        .iter()
        .map(read_attention)
        .collect::<Result<Vec<_>>>()?;
    if before {
        page.reverse();
    }
    Ok(page)
}

/// Whether any waiting record sorts before the first listed one, and after the last.
async fn beyond(
    conn: &mut PgConnection,
    connection_id: &str,
    page: &[Attention],
) -> Result<(Option<String>, Option<String>)> {
    let (Some(first), Some(last)) = (page.first(), page.last()) else {
        return Ok((None, None));
    };
    let row = sqlx::query(
        "SELECT
             EXISTS (SELECT 1 FROM p_gauzy.record
                      WHERE connection_id = $1 AND state = ANY($2)
                        AND (billing_day, record_key) < ($3::TEXT::DATE, $4::TEXT)) AS earlier,
             EXISTS (SELECT 1 FROM p_gauzy.record
                      WHERE connection_id = $1 AND state = ANY($2)
                        AND (billing_day, record_key) > ($5::TEXT::DATE, $6::TEXT)) AS later",
    )
    .bind(connection_id)
    .bind(WAITING.as_slice())
    .bind(&first.billing_day)
    .bind(&first.record_key)
    .bind(&last.billing_day)
    .bind(&last.record_key)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)?;
    let earlier: bool = row.try_get("earlier").map_err(upstream)?;
    let later: bool = row.try_get("later").map_err(upstream)?;
    Ok((
        earlier.then(|| cursor_of(first)),
        later.then(|| cursor_of(last)),
    ))
}

/// The console's read of one connection, with the first page of the waiting list.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn summary(conn: &mut PgConnection, connection: Connection) -> Result<Summary> {
    summary_page(conn, connection, None).await
}

/// The console's read of one connection, with the page of the waiting list `cursor` names.
///
/// A cursor whose page holds nothing — every record it pointed past was written since the link was
/// drawn — is answered with the first page: "nothing here" with no way back would strand a reader
/// who only followed the console's own link.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn summary_page(
    conn: &mut PgConnection,
    connection: Connection,
    cursor: Option<&WaitingCursor>,
) -> Result<Summary> {
    let counts = sqlx::query(
        "SELECT
             COUNT(*) FILTER (WHERE state = 'pending')                         AS backlog,
             COUNT(*) FILTER (WHERE state = 'pending' AND hold_until IS NOT NULL) AS held,
             COUNT(*) FILTER (WHERE state = 'written')                         AS written,
             COUNT(*) FILTER (WHERE state = 'corrected_to_zero')               AS zero,
             COUNT(*) FILTER (WHERE state = 'needs_mapping')                   AS needs_mapping,
             COUNT(*) FILTER (WHERE state = 'parked')                          AS parked,
             COUNT(*) FILTER (WHERE state = 'blocked_by_existing_time')        AS blocked
           FROM p_gauzy.record WHERE connection_id = $1",
    )
    .bind(&connection.id)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)?;
    let mut attention = waiting_page(conn, &connection.id, cursor).await?;
    if attention.is_empty() && cursor.is_some() {
        attention = waiting_page(conn, &connection.id, None).await?;
    }
    let (attention_previous, attention_next) = beyond(conn, &connection.id, &attention).await?;
    let mappings = mappings(conn, &connection.id).await?;
    Ok(Summary {
        backlog: counts.try_get("backlog").map_err(upstream)?,
        held: counts.try_get("held").map_err(upstream)?,
        written: counts.try_get("written").map_err(upstream)?,
        corrected_to_zero: counts.try_get("zero").map_err(upstream)?,
        needs_mapping: counts.try_get("needs_mapping").map_err(upstream)?,
        parked: counts.try_get("parked").map_err(upstream)?,
        blocked_by_existing_time: counts.try_get("blocked").map_err(upstream)?,
        connection,
        attention,
        attention_previous,
        attention_next,
        mappings,
    })
}

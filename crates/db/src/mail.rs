// SPDX-License-Identifier: Apache-2.0
//! The core's own writes to `mail_outbox` — the one fact about a queued mail that core owns.
//!
//! Plugins queue mail (the notify plugin, the auth flow) and a plugin delivers it (`mail-resend`
//! today), but "this row was sent" is the core outbox's marker: the statement that sets it lives
//! here rather than in whichever provider happens to be compiled in. A second provider marks a
//! row sent the same way, and a reader of a provider's manifest sees `DbReadCore` beside
//! `HttpOutbound` — not a core write hidden in a plugin.

use sqlx::PgConnection;

use crate::{DbError, DbResult};

/// Marks one `mail_outbox` row sent, at the **wall clock**.
///
/// `clock_timestamp()` and not `now()`: the caller holds the row lock across a network call that
/// may take seconds, and `now()` is the transaction's start — it would record the mail as sent
/// before the provider had been asked. The same distinction is what makes the delivery ledger's
/// backoff honest (a fifteen-second timeout followed by a fifteen-second rung measured from the
/// transaction's start is a zero-second rung).
///
/// Idempotent: a row already marked is left as it was.
///
/// # Errors
/// A storage failure.
pub async fn mark_mail_sent(conn: &mut PgConnection, id: i64) -> DbResult<()> {
    sqlx::query(
        "UPDATE mail_outbox SET sent_at = clock_timestamp() WHERE id = $1 AND sent_at IS NULL",
    )
    .bind(id)
    .execute(&mut *conn)
    .await
    .map_err(DbError::sql)?;
    Ok(())
}

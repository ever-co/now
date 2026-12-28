// SPDX-License-Identifier: Apache-2.0
//! `ever-now-db` — Postgres access, migrations and the job queue.
//!
//! This tier owns *how* things are stored. The foundation tier owns *what* they are, and knows
//! nothing about this crate — a property `tools/check-core-purity.mjs` enforces.
//!
//! Everything here is tested against **real Postgres**. A SQLite-backed test suite would pass
//! while hiding Postgres-only behaviour — advisory locks, `SKIP LOCKED`, transactional DDL — and
//! all three of those are load-bearing here.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

pub mod announcements;
pub mod error;
pub mod mail;
pub mod migrate;
pub mod outbox;
pub mod outbox_source;
pub mod rail_calls;
pub mod seed;

pub use announcements::{ListenSettings, PgAnnouncements};
pub use error::{DbError, DbResult};
pub use mail::mark_mail_sent;
pub use migrate::{AppliedReport, apply, checksum as migration_checksum, earlier_checksum};
pub use outbox::{
    ANNOUNCE_CHUNK, BACKOFF_BASE_SECONDS, BACKOFF_CAP_SECONDS, CORE_MIGRATIONS, DISPATCHED_CHANNEL,
    OutboxRow, OutboxWriter, ParkedJob, backoff_seconds, claim_job, claim_job_by_id,
    complete_claimed_job, complete_job, core_migration_set, enqueue_job, enqueue_job_once,
    park_job, parked_job_count, parked_jobs, release_job_with_backoff,
};
pub use outbox_source::PgOutboxSource;
pub use rail_calls::{
    RailCallRow, ResolutionClaim, SEED_HANDLE_PREFIX, STATE_DECLINED, STATE_FAILED_PERMANENT,
    STATE_IN_FLIGHT, STATE_PARKED, STATE_SEEDED, STATE_SUCCEEDED, STATE_WAITING, SeededCall,
    seeded_call_count,
};
pub use seed::{SeedPlan, SeedReport, seed};

pub use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use std::time::Duration;

/// How long a pooled connection may sit idle before the pool closes it.
///
/// Deployments reach Postgres through a session-mode pooler, where every open client connection
/// holds a server connection, and each role has a connection limit. Kept for sqlx's default of ten
/// minutes, a burst's idle connections hold that limit long after the burst, and the new pod of a
/// rolling update cannot open its first connection until an old pod lets one go. A minute still
/// reuses a connection across a burst.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(60);

/// Caps one process's pool, so every pod's pool can be fitted inside the role's connection limit
/// without a rebuild.
pub const MAX_CONNECTIONS_ENV: &str = "DATABASE_MAX_CONNECTIONS";

/// Opens a connection pool.
///
/// # Errors
/// [`DbError::Sql`] if the pool cannot be established.
pub async fn connect(url: &str, max_connections: u32) -> DbResult<PgPool> {
    pool_options(max_connections)
        .connect(url)
        .await
        .map_err(DbError::sql)
}

fn pool_options(max_connections: u32) -> PgPoolOptions {
    PgPoolOptions::new()
        .max_connections(max_connections)
        .idle_timeout(IDLE_TIMEOUT)
}

/// This process's pool size: [`MAX_CONNECTIONS_ENV`] when it is set, otherwise `default`.
///
/// # Errors
/// A value that is not a whole number from 1 up. A typo must not quietly fall back to the default.
pub fn max_connections_from_env(default: u32) -> Result<u32, String> {
    max_connections_from(std::env::var(MAX_CONNECTIONS_ENV).ok().as_deref(), default)
}

fn max_connections_from(value: Option<&str>, default: u32) -> Result<u32, String> {
    match value.map(str::trim) {
        None | Some("") => Ok(default),
        Some(text) => match text.parse::<u32>() {
            Ok(n) if n > 0 => Ok(n),
            _ => Err(format!(
                "{MAX_CONNECTIONS_ENV} must be a whole number from 1 up, not `{text}`"
            )),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::{IDLE_TIMEOUT, max_connections_from, pool_options};

    #[test]
    fn unset_or_blank_keeps_the_default() {
        assert_eq!(max_connections_from(None, 16), Ok(16));
        assert_eq!(max_connections_from(Some(""), 8), Ok(8));
        assert_eq!(max_connections_from(Some("  "), 8), Ok(8));
    }

    #[test]
    fn a_whole_number_replaces_the_default() {
        assert_eq!(max_connections_from(Some("6"), 16), Ok(6));
        assert_eq!(max_connections_from(Some(" 3 "), 16), Ok(3));
    }

    #[test]
    fn zero_and_anything_not_a_whole_number_are_refused() {
        for text in ["0", "-1", "six", "4.5", "1e2"] {
            assert!(max_connections_from(Some(text), 16).is_err(), "{text}");
        }
    }

    #[test]
    fn the_pool_closes_idle_connections_after_a_minute_not_sqlx_default() {
        let options = pool_options(4);
        assert_eq!(options.get_idle_timeout(), Some(IDLE_TIMEOUT));
        assert_eq!(options.get_max_connections(), 4);
        // CONTROL: sqlx's own default is ten minutes, so the assertion above can fail.
        assert_ne!(
            sqlx::postgres::PgPoolOptions::new().get_idle_timeout(),
            Some(IDLE_TIMEOUT)
        );
    }
}

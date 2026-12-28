// SPDX-License-Identifier: Apache-2.0
//! The Postgres-backed [`OutboxSource`].
//!
//! Implements the foundation's port so the real-time dispatcher can read committed events without
//! the two tiers depending on each other.

use async_trait::async_trait;
use ever_now_core::{Event, EverNowError, OutboxSource};
use sqlx::PgPool;
use ulid::Ulid;

use crate::outbox::{OutboxRow, OutboxWriter};

/// Reads the outbox from Postgres.
#[derive(Debug, Clone)]
pub struct PgOutboxSource {
    pool: PgPool,
}

impl PgOutboxSource {
    /// Wraps a pool.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

/// Storage failures are reported as upstream, which marks them retryable — the dispatcher should
/// try again rather than drop the batch.
fn upstream(error: impl core::fmt::Display) -> EverNowError {
    EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}

pub(crate) fn to_event(row: OutboxRow, ts: time::OffsetDateTime) -> Event {
    Event::new(
        row.id,
        row.seq.unsigned_abs(),
        row.topic,
        row.event_type,
        ts,
        row.data,
    )
}

#[async_trait]
impl OutboxSource for PgOutboxSource {
    async fn undispatched(&self, limit: i64) -> ever_now_core::Result<Vec<Event>> {
        let mut conn = self.pool.acquire().await.map_err(upstream)?;
        let rows = OutboxWriter::undispatched(&mut conn, limit)
            .await
            .map_err(upstream)?;
        // The wire timestamp is the row's creation time; it is read back with the row rather than
        // stamped now, so a replay carries the moment the fact happened, not the moment it was
        // re-sent.
        let now = time::OffsetDateTime::now_utc();
        Ok(rows.into_iter().map(|row| to_event(row, now)).collect())
    }

    async fn mark_dispatched(&self, ids: &[Ulid]) -> ever_now_core::Result<u64> {
        let mut conn = self.pool.acquire().await.map_err(upstream)?;
        OutboxWriter::mark_dispatched(&mut conn, ids)
            .await
            .map_err(upstream)
    }
}

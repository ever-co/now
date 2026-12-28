// SPDX-License-Identifier: Apache-2.0
//! The persistent twin of the fake's in-memory rail facts: `ever_now_rail_event`.
//!
//! The API writes a refund / dispute / payout fact here in the transaction that records the
//! delivery; the worker's existing `rail_outcomes_once` → `resolve_event_batch` path drains it,
//! byte for byte the same code the fake's facts go through. Reading is non-destructive and
//! acknowledgement happens only after the consumer's ledger transaction committed — the
//! contract's rule, kept.

use async_trait::async_trait;
use ever_now_core::{EverNowError, Rail, Result};
use ever_now_payments_api::{RailEvent, RailEventKind, RailOutcomes, RailRef};
use sqlx::{PgConnection, PgPool, Row as _};
use time::OffsetDateTime;
use tracing::warn;

fn upstream(error: impl core::fmt::Display) -> EverNowError {
    EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}

/// Writes one rail fact into the inbox. A redelivery (same `source_event`) is a no-op.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn record_fact(
    conn: &mut PgConnection,
    rail: &Rail,
    source_event: &str,
    event: &RailEvent,
) -> Result<bool> {
    let kind = serde_json::to_value(&event.kind).map_err(upstream)?;
    let inserted = sqlx::query(
        "INSERT INTO ever_now_rail_event (rail, reference, kind, occurred_at, raw, source_event)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (source_event) DO NOTHING RETURNING id",
    )
    .bind(rail.as_str())
    .bind(&event.reference.id)
    .bind(kind)
    .bind(event.occurred_at)
    .bind(&event.raw)
    .bind(source_event)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(inserted.is_some())
}

/// The db-backed `RailOutcomes` the worker drains beside (or instead of) the fake's.
#[derive(Debug, Clone)]
pub struct PgRailOutcomes {
    pool: PgPool,
    rail: Rail,
}

impl PgRailOutcomes {
    /// Presents the unacknowledged facts of one rail.
    #[must_use]
    pub fn new(pool: PgPool, rail: Rail) -> Self {
        Self { pool, rail }
    }
}

#[async_trait]
impl RailOutcomes for PgRailOutcomes {
    async fn pending(&self) -> Vec<RailEvent> {
        let rows = match sqlx::query(
            "SELECT reference, kind, occurred_at, raw FROM ever_now_rail_event
              WHERE rail = $1 AND acknowledged_at IS NULL ORDER BY id LIMIT 200",
        )
        .bind(self.rail.as_str())
        .fetch_all(&self.pool)
        .await
        {
            Ok(rows) => rows,
            Err(error) => {
                warn!(%error, "could not read the rail event inbox; facts stay pending");
                return Vec::new();
            }
        };
        rows.iter()
            .filter_map(|row| {
                let reference: String = row.try_get("reference").ok()?;
                let kind: serde_json::Value = row.try_get("kind").ok()?;
                let kind: RailEventKind = serde_json::from_value(kind).ok()?;
                let occurred_at: OffsetDateTime = row.try_get("occurred_at").ok()?;
                let raw: serde_json::Value = row.try_get("raw").ok()?;
                Some(RailEvent {
                    reference: RailRef::new(self.rail.clone(), reference),
                    kind,
                    occurred_at,
                    raw,
                })
            })
            .collect()
    }

    async fn acknowledge(&self, events: &[RailEvent]) {
        for event in events {
            let kind = match serde_json::to_value(&event.kind) {
                Ok(kind) => kind,
                Err(error) => {
                    warn!(%error, "could not encode a rail fact to acknowledge it");
                    continue;
                }
            };
            if let Err(error) = sqlx::query(
                "UPDATE ever_now_rail_event SET acknowledged_at = now()
                  WHERE rail = $1 AND reference = $2 AND kind = $3 AND acknowledged_at IS NULL",
            )
            .bind(self.rail.as_str())
            .bind(&event.reference.id)
            .bind(kind)
            .execute(&self.pool)
            .await
            {
                warn!(%error, reference = event.reference.id, "could not acknowledge a rail fact");
            }
        }
    }
}

// SPDX-License-Identifier: Apache-2.0
//! Deleting a conversation (D107; spec 021 FR030–FR031, FR110, FR112).
//!
//! # Two steps, and why the second has a deadline
//!
//! A delete hides the conversation at once: it becomes `deleting` and every read, list, stream and
//! context stops seeing it (FR030). That alone does not keep D107's promise that a deleted chat is
//! gone from backups within the rotation — a rotation only clears data that stops being backed up,
//! and a tombstoned row is copied into every new backup. So the live copy is purged before the next
//! backup runs (D107 binding constraint 2), and a [`DeletionReceiptRow`] records the request, the
//! policy it ran under and when the purge completed, with no content at all.
//!
//! # What the purge does not remove
//!
//! Model-attempt usage rows (`crate::attempts`): whether a delete removes them is not ruled, so they
//! are kept (FR112).

use ever_now_core::EverNowError;
use sqlx::Row as _;
use sqlx::postgres::PgRow;
use time::OffsetDateTime;

use crate::conversations::{RetentionPolicyRef, ScopeKind};
use crate::{unknown, upstream};

stored_enum! {
    /// Whether the purge behind a delete has finished.
    ReceiptStatus {
        /// Hidden, and the purge has not finished.
        Pending => "pending",
        /// The live copy is gone.
        Completed => "completed",
    }
}

/// A deletion receipt row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeletionReceiptRow {
    /// Opaque ULID.
    pub id: String,
    /// Always [`ScopeKind::Account`].
    pub scope_kind: ScopeKind,
    /// The account.
    pub scope_id: String,
    /// The conversation, by id only.
    pub conversation_id: String,
    /// Whether the purge has finished.
    pub status: ReceiptStatus,
    /// The retention policy the delete ran under, when history had one.
    pub retention_policy: Option<RetentionPolicyRef>,
    /// The audit id.
    pub audit_id: String,
    /// When the delete was asked for.
    pub requested_at: OffsetDateTime,
    /// When the purge finished.
    pub completed_at: Option<OffsetDateTime>,
}

impl DeletionReceiptRow {
    /// Reads a `SELECT * FROM p_assistant.deletion_receipt` row.
    ///
    /// # Errors
    /// [`EverNowError::Upstream`] for a column that cannot be read, [`EverNowError::Internal`] for a
    /// stored value outside its closed set.
    pub fn decode(row: &PgRow) -> Result<Self, EverNowError> {
        let scope_kind: String = row.try_get("scope_kind").map_err(upstream)?;
        let status: String = row.try_get("status").map_err(upstream)?;
        Ok(Self {
            id: row.try_get("id").map_err(upstream)?,
            scope_kind: ScopeKind::parse(&scope_kind)
                .ok_or_else(|| unknown("deletion_receipt.scope_kind", &scope_kind))?,
            scope_id: row.try_get("scope_id").map_err(upstream)?,
            conversation_id: row.try_get("conversation_id").map_err(upstream)?,
            status: ReceiptStatus::parse(&status)
                .ok_or_else(|| unknown("deletion_receipt.status", &status))?,
            retention_policy: RetentionPolicyRef::decode(row, "deletion_receipt")?,
            audit_id: row.try_get("audit_id").map_err(upstream)?,
            requested_at: row.try_get("requested_at").map_err(upstream)?,
            completed_at: row.try_get("completed_at").map_err(upstream)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::ReceiptStatus;

    #[test]
    fn the_spellings_round_trip_and_nothing_else_parses() {
        for status in ReceiptStatus::ALL {
            assert_eq!(ReceiptStatus::parse(status.as_str()), Some(*status));
        }
        assert_eq!(ReceiptStatus::parse("purged"), None);
    }
}

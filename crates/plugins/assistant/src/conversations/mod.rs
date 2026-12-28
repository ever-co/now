// SPDX-License-Identifier: Apache-2.0
//! Conversations and their messages (spec 021 FR016–FR032; D105, D107, D109).
//!
//! # These tables are history, so they wait for OG021-03
//!
//! A conversation's title and a message's body are chat text kept in the database. D107 ("History
//! still cannot ship") calls a history table shipped ahead of OG021-03's artifact a defect. So the
//! migration that creates these tables is held until that artifact exists: the Feature 012 policy
//! digest, or the approval of proposal P-021-01. Approving the spec 021 package alone does not
//! release it.
//!
//! # What a row may print
//!
//! A title and a message body are the account's own words, and D107 rules that no chat text reaches
//! a log. So the row types here implement `Debug` by hand and never print either: a `?row` in a
//! tracing call, a panic message or an error context shows the ids, the lengths and the digest, and
//! nothing a person wrote.

use core::fmt;

use ever_now_core::EverNowError;
use sqlx::Row as _;
use sqlx::postgres::PgRow;
use time::OffsetDateTime;

use crate::checks::{
    Refusal, chars_between, is_distinct_set, is_opaque_id, is_sha256_hex, require,
};
use crate::{unknown, upstream};

/// The longest title a conversation may carry, in characters.
pub const MAX_TITLE_CHARS: usize = 120;
/// The longest message a person may send, in characters (the protocol's `message.send` bound).
pub const MAX_USER_CONTENT_CHARS: usize = 20_000;
/// The most Feature 027 upload ids one message may carry (proposal P-021-15).
pub const MAX_ATTACHMENTS: usize = 4;
/// The shortest client idempotency key the protocol accepts.
pub const MIN_IDEMPOTENCY_KEY_CHARS: usize = 16;
/// The longest client idempotency key the protocol accepts.
pub const MAX_IDEMPOTENCY_KEY_CHARS: usize = 128;

stored_enum! {
    /// Whose conversation it is. D105: the assistant is sign-in only, so there is one kind.
    ScopeKind {
        /// A signed-in Feature 007 account.
        Account => "account",
    }
}

stored_enum! {
    /// Where a conversation is in its life.
    ConversationStatus {
        /// Current.
        Active => "active",
        /// Put aside by a new chat, not deleted (FR025).
        Archived => "archived",
        /// Deleted by its account and already absent from every read; the purge is under way.
        Deleting => "deleting",
        /// Purged. Terminal, and the id is never reused.
        Deleted => "deleted",
    }
}

impl ConversationStatus {
    /// Whether any read, list, stream or context may see a conversation in this state.
    #[must_use]
    pub const fn is_visible(self) -> bool {
        matches!(self, Self::Active | Self::Archived)
    }
}

stored_enum! {
    /// Who wrote a message. Tool and provider records are separate rows elsewhere.
    MessageRole {
        /// The account holder.
        User => "user",
        /// The assistant.
        Assistant => "assistant",
        /// A notice the product itself adds, such as a spend limit reached.
        SystemNotice => "system_notice",
    }
}

stored_enum! {
    /// How a message was produced. The v1 protocol has no voice value (D109: voice is Feature 028).
    MessageVia {
        /// Typed by the account, or answered by a model.
        Text => "text",
        /// Answered without a model: the deterministic degrade (FR045).
        Deterministic => "deterministic",
    }
}

stored_enum! {
    /// Which policy family a retention reference comes from. OG021-03 names Feature 012's; a
    /// D107-anchored source exists only if proposal P-021-01 is approved.
    RetentionPolicySource {
        /// A Feature 012 policy version and digest.
        Feature012 => "feature012",
    }
}

/// The retention policy a conversation's history runs under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetentionPolicyRef {
    /// The policy family.
    pub source: RetentionPolicySource,
    /// The policy version.
    pub version: String,
    /// The policy's SHA-256, lowercase hex.
    pub digest: String,
}

impl RetentionPolicyRef {
    /// Reads the three `retention_policy_*` columns, all present or all absent.
    pub(crate) fn decode(row: &PgRow, table: &str) -> Result<Option<Self>, EverNowError> {
        let source: Option<String> = row.try_get("retention_policy_source").map_err(upstream)?;
        let version: Option<String> = row.try_get("retention_policy_version").map_err(upstream)?;
        let digest: Option<String> = row.try_get("retention_policy_digest").map_err(upstream)?;
        match (source, version, digest) {
            (None, None, None) => Ok(None),
            (Some(source), Some(version), Some(digest)) => Ok(Some(Self {
                source: RetentionPolicySource::parse(&source)
                    .ok_or_else(|| unknown(&format!("{table}.retention_policy_source"), &source))?,
                version,
                digest,
            })),
            _ => Err(EverNowError::Internal(format!(
                "p_assistant.{table} holds a partial retention policy reference"
            ))),
        }
    }
}

/// A conversation row.
#[derive(Clone, PartialEq, Eq)]
pub struct ConversationRow {
    /// Opaque ULID.
    pub id: String,
    /// Always [`ScopeKind::Account`].
    pub scope_kind: ScopeKind,
    /// The account.
    pub scope_id: String,
    /// Where it is in its life.
    pub status: ConversationStatus,
    /// The label, if any. Never printed.
    pub title: Option<String>,
    /// The next durable sequence to hand out.
    pub next_sequence: i64,
    /// Whether history may be kept for it: `false` until OG021-03's artifact exists.
    pub history_available: bool,
    /// The retention policy history runs under; present exactly when `history_available`.
    pub retention_policy: Option<RetentionPolicyRef>,
    /// Created.
    pub created_at: OffsetDateTime,
    /// Last changed.
    pub updated_at: OffsetDateTime,
    /// When its delete was asked for.
    pub deleted_at: Option<OffsetDateTime>,
    /// Its deletion receipt, once deleting.
    pub deletion_receipt_id: Option<String>,
}

impl fmt::Debug for ConversationRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConversationRow")
            .field("id", &self.id)
            .field("scope_kind", &self.scope_kind)
            .field("status", &self.status)
            .field(
                "title_chars",
                &self.title.as_ref().map(|t| t.chars().count()),
            )
            .field("next_sequence", &self.next_sequence)
            .field("history_available", &self.history_available)
            .field("retention_policy", &self.retention_policy)
            .field("deleted_at", &self.deleted_at)
            .field("deletion_receipt_id", &self.deletion_receipt_id)
            .finish_non_exhaustive()
    }
}

impl ConversationRow {
    /// Reads a `SELECT * FROM p_assistant.conversation` row.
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
                .ok_or_else(|| unknown("conversation.scope_kind", &scope_kind))?,
            scope_id: row.try_get("scope_id").map_err(upstream)?,
            status: ConversationStatus::parse(&status)
                .ok_or_else(|| unknown("conversation.status", &status))?,
            title: row.try_get("title").map_err(upstream)?,
            next_sequence: row.try_get("next_sequence").map_err(upstream)?,
            history_available: row.try_get("history_available").map_err(upstream)?,
            retention_policy: RetentionPolicyRef::decode(row, "conversation")?,
            created_at: row.try_get("created_at").map_err(upstream)?,
            updated_at: row.try_get("updated_at").map_err(upstream)?,
            deleted_at: row.try_get("deleted_at").map_err(upstream)?,
            deletion_receipt_id: row.try_get("deletion_receipt_id").map_err(upstream)?,
        })
    }
}

/// A message row.
#[derive(Clone, PartialEq, Eq)]
pub struct MessageRow {
    /// Opaque ULID.
    pub id: String,
    /// Its conversation; scope is checked through the parent.
    pub conversation_id: String,
    /// Its durable sequence in the conversation.
    pub sequence: i64,
    /// Who wrote it.
    pub role: MessageRole,
    /// How it was produced.
    pub via: MessageVia,
    /// The normalized text. Never printed.
    pub content: String,
    /// SHA-256 of the content, lowercase hex.
    pub content_digest: String,
    /// The client's idempotency key, for a person's send.
    pub client_idempotency_key: Option<String>,
    /// Feature 027 upload ids, by value.
    pub attachment_ids: Vec<String>,
    /// The prompt policy that produced a model answer.
    pub prompt_policy_version: Option<String>,
    /// The retrieval snapshot an answer cited.
    pub retrieval_snapshot_id: Option<String>,
    /// The model attempts behind an answer.
    pub attempt_group_id: Option<String>,
    /// Created.
    pub created_at: OffsetDateTime,
}

impl fmt::Debug for MessageRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MessageRow")
            .field("id", &self.id)
            .field("conversation_id", &self.conversation_id)
            .field("sequence", &self.sequence)
            .field("role", &self.role)
            .field("via", &self.via)
            .field("content_chars", &self.content.chars().count())
            .field("content_digest", &self.content_digest)
            .field("attachments", &self.attachment_ids.len())
            .field("prompt_policy_version", &self.prompt_policy_version)
            .field("attempt_group_id", &self.attempt_group_id)
            .finish_non_exhaustive()
    }
}

impl MessageRow {
    /// Reads a `SELECT * FROM p_assistant.message` row.
    ///
    /// # Errors
    /// As [`ConversationRow::decode`].
    pub fn decode(row: &PgRow) -> Result<Self, EverNowError> {
        let role: String = row.try_get("role").map_err(upstream)?;
        let via: String = row.try_get("via").map_err(upstream)?;
        Ok(Self {
            id: row.try_get("id").map_err(upstream)?,
            conversation_id: row.try_get("conversation_id").map_err(upstream)?,
            sequence: row.try_get("sequence").map_err(upstream)?,
            role: MessageRole::parse(&role).ok_or_else(|| unknown("message.role", &role))?,
            via: MessageVia::parse(&via).ok_or_else(|| unknown("message.via", &via))?,
            content: row.try_get("content").map_err(upstream)?,
            content_digest: row.try_get("content_digest").map_err(upstream)?,
            client_idempotency_key: row.try_get("client_idempotency_key").map_err(upstream)?,
            attachment_ids: row.try_get("attachment_ids").map_err(upstream)?,
            prompt_policy_version: row.try_get("prompt_policy_version").map_err(upstream)?,
            retrieval_snapshot_id: row.try_get("retrieval_snapshot_id").map_err(upstream)?,
            attempt_group_id: row.try_get("attempt_group_id").map_err(upstream)?,
            created_at: row.try_get("created_at").map_err(upstream)?,
        })
    }
}

impl ConversationRow {
    /// Refuses, by constraint name, every row `p_assistant.conversation` would refuse — before the
    /// row is sent, so the database never logs a refused title (see [`crate::checks`]).
    ///
    /// The scope kind, the status, the policy source and a whole-or-absent policy are held by the
    /// types themselves and need no check here.
    ///
    /// # Errors
    /// The first [`Refusal`] the row earns.
    pub fn check(&self) -> Result<(), Refusal> {
        const T: &str = "conversation";
        let deleting_or_deleted = matches!(
            self.status,
            ConversationStatus::Deleting | ConversationStatus::Deleted
        );
        require(is_opaque_id(&self.id), T, "conversation_id_check")?;
        require(!self.scope_id.is_empty(), T, "conversation_scope_id_check")?;
        require(
            self.title
                .as_deref()
                .is_none_or(|title| chars_between(title, 0, MAX_TITLE_CHARS)),
            T,
            "conversation_title_check",
        )?;
        require(
            self.next_sequence >= 1,
            T,
            "conversation_next_sequence_check",
        )?;
        if let Some(policy) = &self.retention_policy {
            require(
                chars_between(&policy.version, 1, 128),
                T,
                "conversation_retention_policy_version_check",
            )?;
            require(
                is_sha256_hex(&policy.digest),
                T,
                "conversation_retention_policy_digest_check",
            )?;
        }
        require(
            self.history_available == self.retention_policy.is_some(),
            T,
            "conversation_history_needs_policy",
        )?;
        require(
            deleting_or_deleted == self.deleted_at.is_some(),
            T,
            "conversation_deleted_at_matches_status",
        )?;
        require(
            deleting_or_deleted || self.deletion_receipt_id.is_none(),
            T,
            "conversation_receipt_only_once_deleting",
        )?;
        require(
            self.status != ConversationStatus::Deleted || self.deletion_receipt_id.is_some(),
            T,
            "conversation_deleted_has_receipt",
        )?;
        require(
            self.status != ConversationStatus::Deleted || self.title.is_none(),
            T,
            "conversation_deleted_keeps_no_title",
        )?;
        require(
            self.updated_at >= self.created_at,
            T,
            "conversation_updated_after_created",
        )
    }
}

impl MessageRow {
    /// Refuses, by constraint name, every row `p_assistant.message` would refuse — before the row
    /// is sent, so the database never logs a refused message body (see [`crate::checks`]).
    ///
    /// The role and the provenance are held by their types, and an attachment id cannot be NULL in
    /// a `Vec<String>`.
    ///
    /// # Errors
    /// The first [`Refusal`] the row earns.
    pub fn check(&self) -> Result<(), Refusal> {
        const T: &str = "message";
        let user = self.role == MessageRole::User;
        require(is_opaque_id(&self.id), T, "message_id_check")?;
        require(self.sequence >= 1, T, "message_sequence_check")?;
        require(!self.content.is_empty(), T, "message_content_check")?;
        require(
            is_sha256_hex(&self.content_digest),
            T,
            "message_content_digest_check",
        )?;
        require(
            self.client_idempotency_key.as_deref().is_none_or(|key| {
                chars_between(key, MIN_IDEMPOTENCY_KEY_CHARS, MAX_IDEMPOTENCY_KEY_CHARS)
            }),
            T,
            "message_client_idempotency_key_check",
        )?;
        require(
            self.prompt_policy_version
                .as_deref()
                .is_none_or(|version| chars_between(version, 1, 128)),
            T,
            "message_prompt_policy_version_check",
        )?;
        require(
            self.retrieval_snapshot_id
                .as_deref()
                .is_none_or(is_opaque_id),
            T,
            "message_retrieval_snapshot_id_check",
        )?;
        require(
            !user || chars_between(&self.content, 0, MAX_USER_CONTENT_CHARS),
            T,
            "message_user_content_bounded",
        )?;
        require(
            user || self.client_idempotency_key.is_none(),
            T,
            "message_idempotency_is_a_user_send",
        )?;
        require(
            self.attachment_ids.len() <= MAX_ATTACHMENTS,
            T,
            "message_attachments_bounded",
        )?;
        require(
            is_distinct_set(&self.attachment_ids, is_opaque_id),
            T,
            "message_attachments_are_upload_ids",
        )?;
        require(
            user || self.attachment_ids.is_empty(),
            T,
            "message_attachments_are_user_only",
        )?;
        require(
            self.role != MessageRole::Assistant
                || self.via != MessageVia::Text
                || self.prompt_policy_version.is_some(),
            T,
            "message_model_output_names_its_prompt",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{ConversationStatus, MessageRole, MessageVia, ScopeKind};

    #[test]
    fn only_active_and_archived_conversations_are_visible() {
        let visible: Vec<_> = ConversationStatus::ALL
            .iter()
            .filter(|status| status.is_visible())
            .collect();
        assert_eq!(
            visible,
            [&ConversationStatus::Active, &ConversationStatus::Archived]
        );
    }

    #[test]
    fn the_spellings_round_trip_and_nothing_else_parses() {
        for kind in ScopeKind::ALL {
            assert_eq!(ScopeKind::parse(kind.as_str()), Some(*kind));
        }
        for status in ConversationStatus::ALL {
            assert_eq!(ConversationStatus::parse(status.as_str()), Some(*status));
        }
        for role in MessageRole::ALL {
            assert_eq!(MessageRole::parse(role.as_str()), Some(*role));
        }
        for via in MessageVia::ALL {
            assert_eq!(MessageVia::parse(via.as_str()), Some(*via));
        }
        // D105 and D109: neither the dropped guest scope nor a voice provenance exists here.
        assert_eq!(ScopeKind::parse("assistant_guest"), None);
        assert_eq!(MessageVia::parse("voice_transcript"), None);
        assert_eq!(ConversationStatus::parse("Active"), None);
    }
}

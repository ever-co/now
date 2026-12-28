// SPDX-License-Identifier: Apache-2.0
//! Model attempts: what the assistant records about a model call (spec 021 FR075, FR101, FR112).
//!
//! # Usage, never text
//!
//! D107 rules that what Ever Now records about a model call is usage data — model, tokens, cost — and
//! never chat text. These rows are that record: the model asked for, the host that served, the
//! privacy filters sent, token counts, integer cost and timing. There is no field for a prompt, an
//! answer or a provider's error body, and `retry_reason` / `ambiguity_class` are identifiers the
//! schema limits to `[a-z0-9_]`, so free text cannot be smuggled into them either.
//!
//! # Kept when a chat is deleted
//!
//! Whether deleting a chat also deletes its usage rows is not ruled (D107 "What this does NOT
//! decide"; FR112). Until it is, they stay: nothing here holds a foreign key to a conversation, so no
//! cascade from a conversation's delete can reach them.
//!
//! An attempt group still names its chat, by opaque id ([`AttemptGroupRow::conversation_id`]). That
//! is what keeps the question open: without it, the usage rows of a chat purged before the question
//! is ruled could never be found again, so a later "delete them too" could not be carried out for those
//! chats and the schema would have answered "no" for them. A message's `attempt_group_id` is no
//! substitute: it is purged with the message, and a failed or empty turn leaves no message at all.

use ever_now_core::EverNowError;
use sqlx::Row as _;
use sqlx::postgres::PgRow;
use time::OffsetDateTime;

use crate::budget::{CURRENCY, SCALE};
use crate::conversations::ScopeKind;
use crate::{unknown, upstream};

/// The `data_collection` preference every assistant request carries (D107 item 3).
pub const DATA_COLLECTION: &str = "deny";

stored_enum! {
    /// Which budget purpose an attempt group spends from. Split by purpose, not by model: the
    /// moderation screen never spends from the assistant's (D106 binding constraint 1).
    Purpose {
        /// The assistant.
        Assistant => "assistant",
    }
}

stored_enum! {
    /// How far a request got. Each phase survives a crash, so recovery knows whether a provider may
    /// already be billing for it.
    DispatchPhase {
        /// Nothing has left the process.
        NotSent => "not_sent",
        /// The request was being written.
        SendStarted => "send_started",
        /// The provider accepted it.
        ProviderAccepted => "provider_accepted",
        /// An answer is streaming.
        Streaming => "streaming",
        /// The provider's terminal event was seen.
        TerminalObserved => "terminal_observed",
        /// Billed usage has been read back and reconciled.
        UsageReconciled => "usage_reconciled",
    }
}

stored_enum! {
    /// How one provider attempt ended.
    AttemptOutcome {
        /// Not settled yet.
        Pending => "pending",
        /// An answer with content.
        Succeeded => "succeeded",
        /// A completion with no content: a failed attempt, never shown as a reply (D104).
        EmptyCompletion => "empty_completion",
        /// Any other failure; `retry_reason` says which.
        Failed => "failed",
        /// Cancelled by the person or the process.
        Cancelled => "cancelled",
    }
}

/// One assistant response request, whose attempts are ordered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttemptGroupRow {
    /// Opaque ULID.
    pub id: String,
    /// Always [`ScopeKind::Account`].
    pub scope_kind: ScopeKind,
    /// The account.
    pub scope_id: String,
    /// Always [`Purpose::Assistant`].
    pub purpose: Purpose,
    /// The chat this request served, by opaque id and never by foreign key, so it outlives the
    /// chat. Written when the group is created for a chat turn.
    pub conversation_id: Option<String>,
    /// Created.
    pub created_at: OffsetDateTime,
}

impl AttemptGroupRow {
    /// Reads a `SELECT * FROM p_assistant.attempt_group` row.
    ///
    /// # Errors
    /// [`EverNowError::Upstream`] for a column that cannot be read, [`EverNowError::Internal`] for a
    /// stored value outside its closed set.
    pub fn decode(row: &PgRow) -> Result<Self, EverNowError> {
        let scope_kind: String = row.try_get("scope_kind").map_err(upstream)?;
        let purpose: String = row.try_get("purpose").map_err(upstream)?;
        Ok(Self {
            id: row.try_get("id").map_err(upstream)?,
            scope_kind: ScopeKind::parse(&scope_kind)
                .ok_or_else(|| unknown("attempt_group.scope_kind", &scope_kind))?,
            scope_id: row.try_get("scope_id").map_err(upstream)?,
            purpose: Purpose::parse(&purpose)
                .ok_or_else(|| unknown("attempt_group.purpose", &purpose))?,
            conversation_id: row.try_get("conversation_id").map_err(upstream)?,
            created_at: row.try_get("created_at").map_err(upstream)?,
        })
    }
}

/// One provider attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelAttemptRow {
    /// Opaque ULID.
    pub id: String,
    /// Its group.
    pub attempt_group_id: String,
    /// Its place in the group, from 1.
    pub ordinal: i32,
    /// The routing policy that chose it.
    pub routing_policy_version: String,
    /// The exact pinned model id asked for — never a `~…-latest` alias (D104).
    pub requested_model: String,
    /// The model the response says answered.
    pub served_model: Option<String>,
    /// The host the response says served it (D104).
    pub served_provider: Option<String>,
    /// The quantisation, where the response reports one.
    pub served_quantization: Option<String>,
    /// Whether the request carried the zero-data-retention filter. Always `true` in a stored row.
    pub zero_data_retention: bool,
    /// How far it got.
    pub dispatch_phase: DispatchPhase,
    /// How it ended.
    pub outcome: AttemptOutcome,
    /// Why the next attempt was made, as an identifier.
    pub retry_reason: Option<String>,
    /// The ambiguity class of an attempt whose effect is uncertain, as an identifier.
    pub ambiguity_class: Option<String>,
    /// The provider's id for the attempt.
    pub provider_attempt_id: Option<String>,
    /// Prompt tokens, as billed.
    pub input_tokens: Option<i64>,
    /// Output tokens, as billed — reasoning included where the provider counts it there.
    pub output_tokens: Option<i64>,
    /// Reasoning tokens, where reported separately.
    pub reasoning_tokens: Option<i64>,
    /// The provider-reported cost, in integer USD micros.
    pub cost_micros: Option<i64>,
    /// Wall-clock time for the call.
    pub latency_ms: Option<i32>,
    /// Started.
    pub started_at: OffsetDateTime,
    /// Ended.
    pub ended_at: Option<OffsetDateTime>,
}

impl ModelAttemptRow {
    /// Reads a `SELECT * FROM p_assistant.model_attempt` row.
    ///
    /// # Errors
    /// As [`AttemptGroupRow::decode`], and [`EverNowError::Internal`] for a row whose privacy filters,
    /// currency or scale are not the assistant's — which the schema already refuses to store.
    pub fn decode(row: &PgRow) -> Result<Self, EverNowError> {
        let data_collection: String = row.try_get("data_collection").map_err(upstream)?;
        if data_collection != DATA_COLLECTION {
            return Err(unknown("model_attempt.data_collection", &data_collection));
        }
        let currency: String = row.try_get("currency").map_err(upstream)?;
        if currency != CURRENCY {
            return Err(unknown("model_attempt.currency", &currency));
        }
        let scale: String = row.try_get("scale").map_err(upstream)?;
        if scale != SCALE {
            return Err(unknown("model_attempt.scale", &scale));
        }
        let dispatch_phase: String = row.try_get("dispatch_phase").map_err(upstream)?;
        let outcome: String = row.try_get("outcome").map_err(upstream)?;
        Ok(Self {
            id: row.try_get("id").map_err(upstream)?,
            attempt_group_id: row.try_get("attempt_group_id").map_err(upstream)?,
            ordinal: row.try_get("ordinal").map_err(upstream)?,
            routing_policy_version: row.try_get("routing_policy_version").map_err(upstream)?,
            requested_model: row.try_get("requested_model").map_err(upstream)?,
            served_model: row.try_get("served_model").map_err(upstream)?,
            served_provider: row.try_get("served_provider").map_err(upstream)?,
            served_quantization: row.try_get("served_quantization").map_err(upstream)?,
            zero_data_retention: row.try_get("zero_data_retention").map_err(upstream)?,
            dispatch_phase: DispatchPhase::parse(&dispatch_phase)
                .ok_or_else(|| unknown("model_attempt.dispatch_phase", &dispatch_phase))?,
            outcome: AttemptOutcome::parse(&outcome)
                .ok_or_else(|| unknown("model_attempt.outcome", &outcome))?,
            retry_reason: row.try_get("retry_reason").map_err(upstream)?,
            ambiguity_class: row.try_get("ambiguity_class").map_err(upstream)?,
            provider_attempt_id: row.try_get("provider_attempt_id").map_err(upstream)?,
            input_tokens: row.try_get("input_tokens").map_err(upstream)?,
            output_tokens: row.try_get("output_tokens").map_err(upstream)?,
            reasoning_tokens: row.try_get("reasoning_tokens").map_err(upstream)?,
            cost_micros: row.try_get("cost_micros").map_err(upstream)?,
            latency_ms: row.try_get("latency_ms").map_err(upstream)?,
            started_at: row.try_get("started_at").map_err(upstream)?,
            ended_at: row.try_get("ended_at").map_err(upstream)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{AttemptOutcome, DispatchPhase, Purpose};

    #[test]
    fn the_spellings_round_trip_and_nothing_else_parses() {
        for phase in DispatchPhase::ALL {
            assert_eq!(DispatchPhase::parse(phase.as_str()), Some(*phase));
        }
        for outcome in AttemptOutcome::ALL {
            assert_eq!(AttemptOutcome::parse(outcome.as_str()), Some(*outcome));
        }
        assert_eq!(Purpose::ALL, &[Purpose::Assistant]);
        // D106 binding constraint 1: moderation is never a purpose the assistant's budget knows.
        assert_eq!(Purpose::parse("moderation"), None);
        assert_eq!(AttemptOutcome::parse("ambiguous"), None);
    }
}

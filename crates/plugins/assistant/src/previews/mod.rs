// SPDX-License-Identifier: Apache-2.0
//! Action previews (D108; spec 021 FR051–FR059, FR114–FR118).
//!
//! # A preview is not the change
//!
//! The assistant only prepares. A preview is the server-built before and after of a change the
//! person then confirms with a click on the web — typed chat never counts as consent — and
//! executing it belongs to the action layer, which the preview records only by the run id it
//! produced. It is single-use: `consumed_at` is set once, when the Confirm claims it.
//!
//! # What the risk class is judged by
//!
//! The fields that change, not the route (D108 binding constraint 2). [`HIGHER_RISK_PATHS`] are
//! the fields D108 items 3 and 4 put in the higher class; any one of them makes the whole preview
//! higher risk, and [`BUYER_PAY_PATHS`] must also carry what buyers will pay. The schema holds both
//! rules as CHECKs over the stored `changes`, so a writer that forgot cannot store the preview.
//!
//! # What a row may print
//!
//! `changes` carries the before and after of profile text and of the private access details
//! buyers use (D108 binding constraint 6), so [`ActionPreviewRow`]'s `Debug` prints neither it nor
//! `impacts`.

use core::fmt;

use ever_now_core::EverNowError;
use sqlx::Row as _;
use sqlx::postgres::PgRow;
use time::OffsetDateTime;

use crate::checks::{
    Refusal, chars_between, is_distinct_set, is_opaque_id, is_sha256_hex, require,
};
use crate::conversations::ScopeKind;
use crate::{unknown, upstream};

/// The most changes one preview may list.
pub const MAX_CHANGES: usize = 100;
/// The most impact lines one preview may carry.
pub const MAX_IMPACTS: usize = 20;
/// The longest impact line, in characters.
pub const MAX_IMPACT_CHARS: usize = 300;
/// The longest changed-field path, in characters, its leading `/` included.
pub const MAX_PATH_CHARS: usize = 256;
/// The most capabilities one preview may require.
pub const MAX_CAPABILITIES: usize = 32;

/// The only side-effect class a preview may describe: a non-money write.
pub const SIDE_EFFECT_CLASS: &str = "non_money_write";

/// The only surface a preview is confirmed on (FR054).
pub const CONFIRMATION_SURFACE: &str = "web";

/// Fields whose change makes a preview higher risk (D108 items 3 and 4).
pub const HIGHER_RISK_PATHS: &[&str] = &[
    "/floor_minor",
    "/escrow",
    "/access_endpoint",
    "/access_docs_url",
    "/access_notes",
];

/// Fields whose change must show what buyers will pay (D108 item 3, binding constraint 3).
pub const BUYER_PAY_PATHS: &[&str] = &["/floor_minor", "/escrow"];

stored_enum! {
    /// D108's two risk classes.
    RiskClass {
        /// Profile text and links, block length, start delay, concurrency, pause and resume.
        Normal => "normal",
        /// The floor, paid-after-work, and the buyer-facing changes.
        Higher => "higher",
    }
}

stored_enum! {
    /// Whether the change can be taken back.
    Reversibility {
        /// Another change restores it.
        Reversible => "reversible",
        /// It cannot be undone, but its effect can be compensated.
        Compensatable => "compensatable",
        /// It cannot be taken back — a relay message or a review (D108 binding constraint 7).
        Final => "final",
    }
}

stored_enum! {
    /// Where a preview is in its life.
    PreviewStatus {
        /// Waiting for the person.
        Prepared => "prepared",
        /// Confirmed, and the run it produced is recorded.
        Confirmed => "confirmed",
        /// Not confirmed in time.
        Expired => "expired",
        /// A newer preview of the same action replaced it.
        Superseded => "superseded",
        /// Refused.
        Denied => "denied",
    }
}

stored_enum! {
    /// When the buyer-pay figure applies (D9 §1: a reset applies to the next auction, or to the
    /// open one only while it has no bids).
    BuyerPayApplies {
        /// The next auction.
        NextAuction => "next_auction",
        /// The open auction, which has no bids yet, and the next.
        OpenAuctionAndNext => "open_auction_and_next",
    }
}

/// What buyers will pay after the change, from the canonical fee quote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuyerPayQuote {
    /// The canonical quote it came from.
    pub quote_ref: String,
    /// ISO 4217.
    pub currency: String,
    /// The buyer's total, in minor units.
    pub buyer_total_minor: i64,
    /// When it applies.
    pub applies_to: BuyerPayApplies,
}

/// An action preview row.
#[derive(Clone, PartialEq, Eq)]
pub struct ActionPreviewRow {
    /// Opaque ULID, never chosen by a model.
    pub id: String,
    /// Always [`ScopeKind::Account`].
    pub scope_kind: ScopeKind,
    /// The account; must be the caller's at every use.
    pub scope_id: String,
    /// The conversation it was prepared in.
    pub conversation_id: String,
    /// The message it was prepared for.
    pub message_id: String,
    /// The exact action id.
    pub action_id: String,
    /// The action's contract version.
    pub contract_version: i32,
    /// The action manifest's SHA-256.
    pub manifest_digest: String,
    /// The normalized input schema's SHA-256.
    pub input_schema_digest: String,
    /// The normalized input's SHA-256.
    pub input_fingerprint_sha256: String,
    /// The target's SHA-256 when the preview was built.
    pub target_binding_digest: String,
    /// The target generation, when one is bound (proposal P-021-10).
    pub expected_target_generation: Option<i64>,
    /// The policy version it was built under.
    pub policy_version_id: String,
    /// The capabilities the change needs.
    pub required_capabilities: Vec<String>,
    /// Judged by the fields that change.
    pub risk_class: RiskClass,
    /// Whether it can be taken back.
    pub reversibility: Reversibility,
    /// What buyers will pay, for a floor or paid-after-work change.
    pub buyer_pay_quote: Option<BuyerPayQuote>,
    /// The before/after list. Never printed.
    pub changes: serde_json::Value,
    /// The impact lines. Never printed.
    pub impacts: serde_json::Value,
    /// Where it is in its life.
    pub status: PreviewStatus,
    /// When it stops being confirmable.
    pub expires_at: OffsetDateTime,
    /// When the Confirm claimed it.
    pub consumed_at: Option<OffsetDateTime>,
    /// The run the Confirm produced.
    pub confirmed_action_run_id: Option<String>,
    /// Created.
    pub created_at: OffsetDateTime,
}

impl fmt::Debug for ActionPreviewRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ActionPreviewRow")
            .field("id", &self.id)
            .field("conversation_id", &self.conversation_id)
            .field("action_id", &self.action_id)
            .field("contract_version", &self.contract_version)
            .field("risk_class", &self.risk_class)
            .field("reversibility", &self.reversibility)
            .field("status", &self.status)
            .field("expires_at", &self.expires_at)
            .field("consumed_at", &self.consumed_at)
            .field("confirmed_action_run_id", &self.confirmed_action_run_id)
            .finish_non_exhaustive()
    }
}

impl ActionPreviewRow {
    /// Reads a `SELECT * FROM p_assistant.action_preview` row.
    ///
    /// # Errors
    /// [`EverNowError::Upstream`] for a column that cannot be read, [`EverNowError::Internal`] for a
    /// stored value outside its closed set or a partial buyer-pay quote.
    pub fn decode(row: &PgRow) -> Result<Self, EverNowError> {
        let side_effect: String = row.try_get("side_effect_class").map_err(upstream)?;
        if side_effect != SIDE_EFFECT_CLASS {
            return Err(unknown("action_preview.side_effect_class", &side_effect));
        }
        let surface: String = row.try_get("confirmation_surface").map_err(upstream)?;
        if surface != CONFIRMATION_SURFACE {
            return Err(unknown("action_preview.confirmation_surface", &surface));
        }
        let scope_kind: String = row.try_get("scope_kind").map_err(upstream)?;
        let risk: String = row.try_get("risk_class").map_err(upstream)?;
        let reversibility: String = row.try_get("reversibility").map_err(upstream)?;
        let status: String = row.try_get("status").map_err(upstream)?;
        let quote_ref: Option<String> = row.try_get("buyer_pay_quote_ref").map_err(upstream)?;
        let currency: Option<String> = row.try_get("buyer_pay_currency").map_err(upstream)?;
        let total: Option<i64> = row.try_get("buyer_pay_total_minor").map_err(upstream)?;
        let applies: Option<String> = row.try_get("buyer_pay_applies_to").map_err(upstream)?;
        let buyer_pay_quote = match (quote_ref, currency, total, applies) {
            (None, None, None, None) => None,
            (Some(quote_ref), Some(currency), Some(buyer_total_minor), Some(applies)) => {
                Some(BuyerPayQuote {
                    quote_ref,
                    currency,
                    buyer_total_minor,
                    applies_to: BuyerPayApplies::parse(&applies)
                        .ok_or_else(|| unknown("action_preview.buyer_pay_applies_to", &applies))?,
                })
            }
            _ => {
                return Err(EverNowError::Internal(
                    "p_assistant.action_preview holds a partial buyer-pay quote".to_owned(),
                ));
            }
        };
        Ok(Self {
            id: row.try_get("id").map_err(upstream)?,
            scope_kind: ScopeKind::parse(&scope_kind)
                .ok_or_else(|| unknown("action_preview.scope_kind", &scope_kind))?,
            scope_id: row.try_get("scope_id").map_err(upstream)?,
            conversation_id: row.try_get("conversation_id").map_err(upstream)?,
            message_id: row.try_get("message_id").map_err(upstream)?,
            action_id: row.try_get("action_id").map_err(upstream)?,
            contract_version: row.try_get("contract_version").map_err(upstream)?,
            manifest_digest: row.try_get("manifest_digest").map_err(upstream)?,
            input_schema_digest: row.try_get("input_schema_digest").map_err(upstream)?,
            input_fingerprint_sha256: row.try_get("input_fingerprint_sha256").map_err(upstream)?,
            target_binding_digest: row.try_get("target_binding_digest").map_err(upstream)?,
            expected_target_generation: row
                .try_get("expected_target_generation")
                .map_err(upstream)?,
            policy_version_id: row.try_get("policy_version_id").map_err(upstream)?,
            required_capabilities: row.try_get("required_capabilities").map_err(upstream)?,
            risk_class: RiskClass::parse(&risk)
                .ok_or_else(|| unknown("action_preview.risk_class", &risk))?,
            reversibility: Reversibility::parse(&reversibility)
                .ok_or_else(|| unknown("action_preview.reversibility", &reversibility))?,
            buyer_pay_quote,
            changes: row.try_get("changes").map_err(upstream)?,
            impacts: row.try_get("impacts").map_err(upstream)?,
            status: PreviewStatus::parse(&status)
                .ok_or_else(|| unknown("action_preview.status", &status))?,
            expires_at: row.try_get("expires_at").map_err(upstream)?,
            consumed_at: row.try_get("consumed_at").map_err(upstream)?,
            confirmed_action_run_id: row.try_get("confirmed_action_run_id").map_err(upstream)?,
            created_at: row.try_get("created_at").map_err(upstream)?,
        })
    }
}

/// `action_id ~ '^[a-z][a-z0-9]*(\.[a-z][a-z0-9_]*)+$'`: dotted, lowercase, two segments at least.
fn is_action_id(value: &str) -> bool {
    let mut segments = value.split('.');
    let segment = |text: &str, underscore: bool| {
        let mut bytes = text.bytes();
        bytes.next().is_some_and(|first| first.is_ascii_lowercase())
            && bytes.all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || (underscore && byte == b'_')
            })
    };
    let head = segments.next().is_some_and(|first| segment(first, false));
    let mut tail = 0_usize;
    head && segments.all(|next| {
        tail += 1;
        segment(next, true)
    }) && tail >= 1
}

/// A capability name: `^[a-z][a-z0-9_.:-]{1,127}$`.
fn is_capability(value: &str) -> bool {
    let mut bytes = value.bytes();
    value.len() >= 2
        && value.len() <= 128
        && bytes.next().is_some_and(|first| first.is_ascii_lowercase())
        && bytes.all(|byte| {
            byte.is_ascii_lowercase()
                || byte.is_ascii_digit()
                || matches!(byte, b'_' | b'.' | b':' | b'-')
        })
}

/// The `changes` contract: an array of 1 to 100 objects, each with `path`, `before` and `after`,
/// and each `path` a string of at most 256 characters beginning with `/`.
///
/// Stricter than the CHECK in two corners the contract never allows: a nested array, and a `path`
/// that is an array of strings. The CHECK's lax JSON path unwraps both and accepts them. Refusing
/// more than the database is safe; refusing less is what this module exists to prevent.
fn changes_have_their_shape(changes: &serde_json::Value) -> bool {
    changes.as_array().is_some_and(|items| {
        (1..=MAX_CHANGES).contains(&items.len())
            && items.iter().all(|item| {
                item.as_object().is_some_and(|change| {
                    change.contains_key("before")
                        && change.contains_key("after")
                        && change
                            .get("path")
                            .and_then(serde_json::Value::as_str)
                            .is_some_and(|path| {
                                path.starts_with('/') && chars_between(path, 1, MAX_PATH_CHARS)
                            })
                })
            })
    })
}

/// The `impacts` contract: an array of 1 to 20 strings, each 1 to 300 characters.
fn impacts_have_their_shape(impacts: &serde_json::Value) -> bool {
    impacts.as_array().is_some_and(|items| {
        (1..=MAX_IMPACTS).contains(&items.len())
            && items.iter().all(|item| {
                item.as_str()
                    .is_some_and(|line| chars_between(line, 1, MAX_IMPACT_CHARS))
            })
    })
}

/// Whether any change in the list is to one of `paths`.
fn changes_any_of(changes: &serde_json::Value, paths: &[&str]) -> bool {
    changes.as_array().is_some_and(|items| {
        items.iter().any(|item| {
            item.get("path")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|path| paths.contains(&path))
        })
    })
}

/// The table every refusal here names.
const T: &str = "action_preview";

impl ActionPreviewRow {
    /// Refuses, by constraint name, every row `p_assistant.action_preview` would refuse — before the
    /// row is sent, so the database never logs a refused `changes` list, whose before and after can
    /// be an access endpoint that carries a key (D108 binding constraint 6; see [`crate::checks`]).
    ///
    /// The scope kind, the side-effect class, the risk class, the reversibility, the status, the
    /// confirmation surface and a whole-or-absent buyer-pay quote are held by the types themselves.
    ///
    /// # Errors
    /// The first [`Refusal`] the row earns.
    pub fn check(&self) -> Result<(), Refusal> {
        self.check_columns()?;
        self.check_rules()
    }

    /// The single-column CHECKs.
    fn check_columns(&self) -> Result<(), Refusal> {
        require(is_opaque_id(&self.id), T, "action_preview_id_check")?;
        require(
            !self.scope_id.is_empty(),
            T,
            "action_preview_scope_id_check",
        )?;
        require(
            chars_between(&self.action_id, 3, 128) && is_action_id(&self.action_id),
            T,
            "action_preview_action_id_check",
        )?;
        require(
            self.contract_version >= 1,
            T,
            "action_preview_contract_version_check",
        )?;
        for (digest, constraint) in [
            (
                &self.manifest_digest,
                "action_preview_manifest_digest_check",
            ),
            (
                &self.input_schema_digest,
                "action_preview_input_schema_digest_check",
            ),
            (
                &self.input_fingerprint_sha256,
                "action_preview_input_fingerprint_sha256_check",
            ),
            (
                &self.target_binding_digest,
                "action_preview_target_binding_digest_check",
            ),
        ] {
            require(is_sha256_hex(digest), T, constraint)?;
        }
        require(
            self.expected_target_generation
                .is_none_or(|generation| generation >= 1),
            T,
            "action_preview_expected_target_generation_check",
        )?;
        require(
            is_opaque_id(&self.policy_version_id),
            T,
            "action_preview_policy_version_id_check",
        )?;
        require(
            (1..=MAX_CAPABILITIES).contains(&self.required_capabilities.len()),
            T,
            "action_preview_required_capabilities_check",
        )?;
        if let Some(quote) = &self.buyer_pay_quote {
            require(
                is_opaque_id(&quote.quote_ref),
                T,
                "action_preview_buyer_pay_quote_ref_check",
            )?;
            require(
                quote.currency.len() == 3
                    && quote.currency.bytes().all(|byte| byte.is_ascii_uppercase()),
                T,
                "action_preview_buyer_pay_currency_check",
            )?;
            require(
                quote.buyer_total_minor >= 0,
                T,
                "action_preview_buyer_pay_total_minor_check",
            )?;
        }
        require(
            self.confirmed_action_run_id
                .as_deref()
                .is_none_or(is_opaque_id),
            T,
            "action_preview_confirmed_action_run_id_check",
        )
    }

    /// The table-level CHECKs: shapes, the D108 rules and the lifecycle.
    fn check_rules(&self) -> Result<(), Refusal> {
        require(
            changes_have_their_shape(&self.changes),
            T,
            "action_preview_changes_shape",
        )?;
        require(
            impacts_have_their_shape(&self.impacts),
            T,
            "action_preview_impacts_shape",
        )?;
        require(
            is_distinct_set(&self.required_capabilities, is_capability),
            T,
            "action_preview_capabilities_shape",
        )?;
        require(
            self.risk_class == RiskClass::Higher
                || !changes_any_of(&self.changes, HIGHER_RISK_PATHS),
            T,
            "action_preview_higher_risk_fields",
        )?;
        require(
            self.buyer_pay_quote.is_some() || !changes_any_of(&self.changes, BUYER_PAY_PATHS),
            T,
            "action_preview_floor_carries_quote",
        )?;
        require(
            (self.status == PreviewStatus::Confirmed) == self.confirmed_action_run_id.is_some(),
            T,
            "action_preview_confirmed_names_run",
        )?;
        require(
            self.status != PreviewStatus::Confirmed || self.consumed_at.is_some(),
            T,
            "action_preview_confirmed_was_consumed",
        )?;
        require(
            self.expires_at > self.created_at,
            T,
            "action_preview_expires_after_creation",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{BUYER_PAY_PATHS, HIGHER_RISK_PATHS, PreviewStatus, Reversibility, RiskClass};

    #[test]
    fn every_buyer_pay_field_is_also_a_higher_risk_field() {
        for path in BUYER_PAY_PATHS {
            assert!(HIGHER_RISK_PATHS.contains(path), "{path}");
        }
        assert!(!HIGHER_RISK_PATHS.contains(&"/bio"));
    }

    #[test]
    fn the_spellings_round_trip_and_nothing_else_parses() {
        for risk in RiskClass::ALL {
            assert_eq!(RiskClass::parse(risk.as_str()), Some(*risk));
        }
        for reversibility in Reversibility::ALL {
            assert_eq!(
                Reversibility::parse(reversibility.as_str()),
                Some(*reversibility)
            );
        }
        for status in PreviewStatus::ALL {
            assert_eq!(PreviewStatus::parse(status.as_str()), Some(*status));
        }
        // D108 names two classes; anything a later step might add is a ruling, not a spelling.
        assert_eq!(RiskClass::parse("sensitive"), None);
        assert_eq!(PreviewStatus::parse("confirming"), None);
    }
}

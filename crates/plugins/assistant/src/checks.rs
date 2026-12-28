// SPDX-License-Identifier: Apache-2.0
//! The schema's constraints, checked in Rust before a row is written.
//!
//! # Why the database is only the backstop
//!
//! When Postgres refuses a row for a `CHECK` or `NOT NULL` constraint, the error it writes to the
//! **server log** carries `DETAIL: Failing row contains (…)`: every column of the refused row, each
//! clipped to 64 bytes. For `p_assistant.message` that is the first 64 bytes of what a person typed.
//! For `p_assistant.conversation` it is the title. For `p_assistant.action_preview` it is the
//! `changes` list, whose before and after can be a buyer-facing access endpoint that carries a key.
//! Cluster `pg` is shared with Gauzy production, and nothing in this repository can change what
//! that cluster logs. D107 item 4 rules no chat text in any log, and D108 binding constraint 6 keeps
//! access details unpublished.
//!
//! So every row written to those three tables is checked here first, against exactly what their
//! constraints refuse, and a writer that fails the check never sends the row. The database keeps
//! every constraint as the backstop that should never fire. `tests/checks.rs` holds the two sides
//! together: each constraint on those tables is refused by the same name on both sides, for the
//! same row, and the test fails if the schema gains a constraint this side does not check.
//!
//! A [`Refusal`] names the table and the constraint and nothing else, so it can be logged, returned
//! or turned into a [`EverNowError`] without carrying a value.
//!
//! **What a writer must do:** call `check()` on the row it is about to INSERT or UPDATE
//! ([`crate::conversations::ConversationRow::check`], [`crate::conversations::MessageRow::check`],
//! [`crate::previews::ActionPreviewRow::check`]) and send nothing if it refuses. Never log a
//! `sqlx::Error` with `{:?}` either: its `Debug` prints the same `DETAIL` the server logs, while
//! its `Display` (which [`crate::upstream`] uses) prints the message only.

use ever_now_core::EverNowError;

/// A row that a `p_assistant` constraint would refuse, named by that constraint and nothing else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("p_assistant.{table} would refuse this row: {constraint}")]
pub struct Refusal {
    /// The table the row is for.
    pub table: &'static str,
    /// The constraint's name in the schema, exactly as Postgres would report it.
    pub constraint: &'static str,
}

impl From<Refusal> for EverNowError {
    fn from(refusal: Refusal) -> Self {
        Self::Invalid(refusal.to_string())
    }
}

/// Refuses with `constraint` on `table` unless `holds`.
pub(crate) const fn require(
    holds: bool,
    table: &'static str,
    constraint: &'static str,
) -> Result<(), Refusal> {
    if holds {
        Ok(())
    } else {
        Err(Refusal { table, constraint })
    }
}

/// `value ~ '^[0-9A-HJKMNP-TV-Z]{26}$'`: an opaque ULID in its canonical spelling.
pub(crate) fn is_opaque_id(value: &str) -> bool {
    value.len() == 26
        && value.bytes().all(|byte| {
            matches!(
                byte,
                b'0'..=b'9'
                    | b'A'..=b'H'
                    | b'J'
                    | b'K'
                    | b'M'
                    | b'N'
                    | b'P'..=b'T'
                    | b'V'..=b'Z'
            )
        })
}

/// `value ~ '^[a-f0-9]{64}$'`: a SHA-256 in lowercase hex.
pub(crate) fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// `char_length(value) BETWEEN min AND max`. Postgres counts characters, not bytes, as `chars` does.
pub(crate) fn chars_between(value: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&value.chars().count())
}

/// `p_assistant.is_distinct_set(items, pattern)`: no repeat, and every item matches.
pub(crate) fn is_distinct_set(items: &[String], matches: impl Fn(&str) -> bool) -> bool {
    let mut seen = std::collections::BTreeSet::new();
    items
        .iter()
        .all(|item| matches(item) && seen.insert(item.as_str()))
}

#[cfg(test)]
mod tests {
    use super::{Refusal, chars_between, is_distinct_set, is_opaque_id, is_sha256_hex};

    #[test]
    fn an_opaque_id_is_the_canonical_ulid_alphabet_and_nothing_else() {
        assert!(is_opaque_id("01K4D3H2F9Q7A6M5N4P3R2S1TV"));
        for bad in [
            "01K4D3H2F9Q7A6M5N4P3R2S1T",   // 25
            "01K4D3H2F9Q7A6M5N4P3R2S1TVX", // 27
            "01k4d3h2f9q7a6m5n4p3r2s1tv",  // lowercase
            "01K4D3H2F9Q7A6M5N4P3R2S1TI",  // I is not in the alphabet
            "01K4D3H2F9Q7A6M5N4P3R2S1TL",  // nor L
            "01K4D3H2F9Q7A6M5N4P3R2S1TO",  // nor O
            "01K4D3H2F9Q7A6M5N4P3R2S1TU",  // nor U
            "01K4D3H2F9Q7A6M5N4P3R2S1TÉ",  // 26 characters, 27 bytes
        ] {
            assert!(!is_opaque_id(bad), "{bad}");
        }
    }

    #[test]
    fn a_digest_is_64_lowercase_hex_digits() {
        assert!(is_sha256_hex(&"0af9".repeat(16)));
        assert!(!is_sha256_hex(&"0AF9".repeat(16)));
        assert!(!is_sha256_hex(&"a".repeat(63)));
        assert!(!is_sha256_hex(&"g".repeat(64)));
    }

    #[test]
    fn lengths_are_counted_in_characters() {
        assert!(chars_between(&"é".repeat(120), 1, 120));
        assert!(!chars_between(&"é".repeat(121), 1, 120));
        assert!(!chars_between("", 1, 120));
    }

    #[test]
    fn a_distinct_set_refuses_a_repeat_and_a_bad_item() {
        let ok = |item: &str| item.starts_with('a');
        assert!(is_distinct_set(&[], ok));
        assert!(is_distinct_set(&["a1".into(), "a2".into()], ok));
        assert!(!is_distinct_set(&["a1".into(), "a1".into()], ok));
        assert!(!is_distinct_set(&["a1".into(), "b".into()], ok));
    }

    #[test]
    fn a_refusal_names_the_constraint_and_carries_no_value() {
        let refusal = Refusal {
            table: "message",
            constraint: "message_user_content_bounded",
        };
        assert_eq!(
            refusal.to_string(),
            "p_assistant.message would refuse this row: message_user_content_bounded"
        );
    }
}

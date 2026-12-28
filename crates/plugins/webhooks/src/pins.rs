// SPDX-License-Identifier: Apache-2.0
//! **Per-endpoint version pins** (spec 033 FR-002, OP-033-4).
//!
//! # What a pin buys
//!
//! An integrator writes a handler against a shape and keeps it for years. Within a version only
//! additive changes are allowed; a removal or a change of meaning is a new version. An endpoint may
//! pin a type to a version (`event_versions: {"time.slot_won": 2}`), and the day that type moves on,
//! the pinned endpoint goes on being posted the version it pinned — for [`OVERLAP_DAYS`] days from
//! the first time a newer version was written — while every unpinned endpoint gets the new one at
//! once. Both versions are therefore live in that window, each to the endpoints that asked for it.
//! After it, the pin lapses and the endpoint is posted what is written.
//!
//! # The window starts when the newer version is first WRITTEN, not on a date in the code
//!
//! A version's release is its first row, whenever the deployment that writes it goes out; a date
//! typed into the catalogue would shorten the window by every day a deploy was delayed. So the
//! fan-out records, per type and version, the commit time of the earliest row it ever addressed
//! (`p_webhooks.version_first_seen`), and a pin holds while the event was committed within
//! [`OVERLAP_DAYS`] of the first row of any version newer than the pin.
//!
//! # Decided once, at the fan-out, and stored on the delivery
//!
//! Which version an endpoint is posted is decided when the delivery is addressed and written on its
//! row (`p_webhooks.delivery.schema_version`); every attempt posts that version. So the eighth
//! attempt of one delivery is byte-identical to the first (A3) even when the overlap ends between
//! them or the endpoint's pins are changed between them; a changed pin applies to the events
//! addressed after it.
//!
//! # One delivery per event, whatever the pin
//!
//! The pinned endpoint gets its version INSTEAD of the current one, never beside it: both would
//! carry the same body `id`, and a receiver deduping on that `id` (FR-001) would act on whichever
//! arrived first — the shape it cannot read as often as the one it can.
//!
//! # How an older shape is made
//!
//! Every version is written at the newest; a pinned body is converted DOWN, one version at a time,
//! by each newer version's [`Schema::downgrade`] — or, when it has none, by keeping only the fields
//! the older schema declares, which is exactly the older shape while every version is a strict
//! superset of the one before (`contracts/events/validate-events.cjs` refuses any that is not).
//! `schema_version` is set to the pinned version.
//!
//! # A copy a version introduced is not posted in an older shape
//!
//! Some versions add a RECIPIENT, not only fields: a refund was told to its payer alone until
//! version 2 added the seller's copy on `seller/{handle}` (spec 033 FR-013). Converted down, that
//! copy is the version 1 shape — the payer and the sum, no slot, no sale, no seller — and an
//! endpoint pinned to version 1 would be told that some account was refunded with nothing to say it
//! was its own sale's refund. So while the pin holds, the copy is withheld from that endpoint
//! ([`withholds`]); the payer's copy is posted as before, converted, and once the pin lapses the
//! endpoint is posted what is written, the seller's copy included (spec 033).

use std::collections::BTreeMap;

use serde_json::Value;
use time::{Duration, OffsetDateTime};

use crate::catalogue::{Entry, Schema};

/// How long an older version is posted to the endpoints pinned to it after a newer version is
/// first written (OP-033-4).
pub const OVERLAP_DAYS: i64 = 90;

/// An endpoint's pins: event type to the version it is posted.
pub type Pins = BTreeMap<String, u32>;

/// The types whose copy on a seller's topic a version introduced, and that version (see "A copy a
/// version introduced is not posted in an older shape").
pub const SELLER_COPIES_SINCE: &[(&str, u32)] = &[
    ("money.refund_started", 2),
    ("money.refund_settled", 2),
    ("money.refund_failed", 2),
];

/// Whether an event of `event_type` on `topic`, which the fan-out would post to an endpoint at
/// `posted` (its pin, while the pin holds; `None`, as written), is withheld from that endpoint: a
/// seller's copy the pinned version predates.
#[must_use]
pub fn withholds(topic: &str, event_type: &str, posted: Option<u32>) -> bool {
    topic.starts_with("seller/")
        && posted.is_some_and(|pin| {
            SELLER_COPIES_SINCE
                .iter()
                .any(|&(copied, since)| copied == event_type && pin < since)
        })
}

/// Refuses pins the catalogue cannot honour: a type it does not list, or a version of it that was
/// never published. The sentence names the first offending pin.
///
/// # Errors
/// A sentence for the integrator.
pub fn validate(catalogue: &[Entry], pins: &Pins) -> Result<(), String> {
    for (event_type, &version) in pins {
        let Some(entry) = catalogue
            .iter()
            .find(|entry| entry.event_type == event_type)
        else {
            return Err(format!(
                "`{event_type}` is not an event type this API publishes, so there is nothing to pin"
            ));
        };
        if entry.schema(version).is_none() {
            let published: Vec<String> = entry
                .schemas
                .iter()
                .map(|schema| schema.version.to_string())
                .collect();
            return Err(format!(
                "`{event_type}` has no version {version}; the published versions are {}",
                published.join(", ")
            ));
        }
    }
    Ok(())
}

/// Reads stored pins (`p_webhooks.endpoint.event_versions`). Anything that is not a whole positive
/// number is ignored rather than trusted: the route validated every pin before storing it.
#[must_use]
pub fn from_json(value: &Value) -> Pins {
    value
        .as_object()
        .map(|pins| {
            pins.iter()
                .filter_map(|(event_type, version)| {
                    let version = u32::try_from(version.as_u64()?).ok()?;
                    (version > 0).then(|| (event_type.clone(), version))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The version a body says it was written at; a body written before versions existed is 1.
#[must_use]
pub fn written(data: &Value) -> u32 {
    data.get("schema_version")
        .and_then(Value::as_u64)
        .and_then(|version| u32::try_from(version).ok())
        .unwrap_or(1)
}

/// Whether a pin to `pinned` still holds for an event written at `written` and committed at
/// `committed_at`, when a version newer than the pin was first written at `first_newer`: the
/// event is newer than the pin, and committed inside the overlap.
#[must_use]
pub fn holds(
    pinned: u32,
    written: u32,
    committed_at: OffsetDateTime,
    first_newer: OffsetDateTime,
) -> bool {
    pinned < written && committed_at < first_newer + Duration::days(OVERLAP_DAYS)
}

/// `data`, written at its own version, in version `to`'s shape — or `None` when there is nothing to
/// convert (`to` is not older) or the catalogue cannot make that shape (an unknown type or version).
#[must_use]
pub fn convert(catalogue: &[Entry], event_type: &str, data: &Value, to: u32) -> Option<Value> {
    let entry = catalogue
        .iter()
        .find(|entry| entry.event_type == event_type)?;
    let from = written(data);
    if to >= from {
        return None;
    }
    let mut body = data.clone();
    for version in (to.checked_add(1)?..=from).rev() {
        let newer = entry.schema(version)?;
        let older = entry.schema(version.checked_sub(1)?)?;
        body = down(newer, older, &body)?;
    }
    if let Some(object) = body.as_object_mut() {
        object.insert("schema_version".to_owned(), Value::from(to));
    }
    Some(body)
}

/// One step down: `newer`'s converter, or `older`'s declared fields.
fn down(newer: &Schema, older: &Schema, body: &Value) -> Option<Value> {
    if let Some(convert) = newer.downgrade {
        return Some(convert(body));
    }
    let schema: Value = serde_json::from_str(older.json).ok()?;
    let declared = schema.get("properties")?.as_object()?;
    let object = body.as_object()?;
    Some(Value::Object(
        object
            .iter()
            .filter(|(name, _)| declared.contains_key(name.as_str()))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use time::{Duration, OffsetDateTime};

    use super::{
        OVERLAP_DAYS, Pins, SELLER_COPIES_SINCE, convert, from_json, holds, validate, withholds,
    };
    use crate::catalogue::CATALOGUE;

    fn pins(event_type: &str, version: u32) -> Pins {
        [(event_type.to_owned(), version)].into_iter().collect()
    }

    #[test]
    fn a_pin_must_name_a_published_version_of_a_catalogued_type() {
        assert!(validate(CATALOGUE, &pins("time.slot_won", 1)).is_ok());
        assert!(validate(CATALOGUE, &pins("time.slot_won", 2)).is_ok());
        let unknown = validate(CATALOGUE, &pins("time.slot_won", 3)).expect_err("no v3");
        assert!(unknown.contains("published versions are 1, 2"), "{unknown}");
        assert!(validate(CATALOGUE, &pins("nobody.publishes", 1)).is_err());
        assert_eq!(
            from_json(&json!({"time.slot_won": 1, "bad": "x", "zero": 0})),
            pins("time.slot_won", 1)
        );
    }

    /// The real catalogue's own case: `time.slot_won` v2 is a superset of v1, so the v1 shape is
    /// the v2 body without what v1 does not declare.
    #[test]
    fn a_v2_body_in_v1_s_shape_drops_what_v1_does_not_declare() {
        let written = json!({
            "schema_version": 2, "sale": "s", "seller": "ana", "buyer": "b", "amount_minor": 1,
            "currency": "USD", "escrow": false, "slot": {"start": "x", "end": "y"},
            "slot_id": "01J", "sale_type": "buy_now",
        });
        let v1 = convert(CATALOGUE, "time.slot_won", &written, 1).expect("converted");
        assert_eq!(v1["schema_version"], 1);
        assert_eq!(v1["sale"], "s");
        assert!(v1.get("slot_id").is_none(), "{v1}");
        assert!(v1.get("sale_type").is_none(), "{v1}");
        // The controls: nothing to convert to the version written, or for a type nobody publishes.
        assert!(convert(CATALOGUE, "time.slot_won", &written, 2).is_none());
        assert!(convert(CATALOGUE, "nobody.publishes", &written, 1).is_none());
    }

    #[test]
    fn a_pin_holds_for_ninety_days_from_the_newer_version_s_first_row() {
        let first = OffsetDateTime::UNIX_EPOCH + Duration::days(1_000);
        let inside = first + Duration::days(OVERLAP_DAYS) - Duration::seconds(1);
        assert!(holds(1, 2, inside, first));
        // The controls: past the overlap, and a pin at or above what was written.
        assert!(!holds(1, 2, first + Duration::days(OVERLAP_DAYS), first));
        assert!(!holds(2, 2, inside, first));
    }

    /// A seller's refund copy is withheld from an endpoint posted a
    /// version that predates it, and from nothing else.
    #[test]
    fn a_seller_copy_is_withheld_only_in_a_shape_that_predates_it() {
        for &(event_type, since) in SELLER_COPIES_SINCE {
            // Every type named here is published, at the version named.
            let entry = CATALOGUE
                .iter()
                .find(|entry| entry.event_type == event_type)
                .unwrap_or_else(|| panic!("{event_type} is not catalogued"));
            assert!(entry.schema(since).is_some(), "{event_type} v{since}");
            assert!(withholds("seller/ana", event_type, Some(since - 1)));
            // The controls: the payer's copy, a pin at the version, and a pin that has lapsed.
            assert!(!withholds("money/01J", event_type, Some(since - 1)));
            assert!(!withholds("seller/ana", event_type, Some(since)));
            assert!(!withholds("seller/ana", event_type, None));
        }
        assert!(!withholds("seller/ana", "time.slot_won", Some(1)));
    }
}

// SPDX-License-Identifier: Apache-2.0
//! Ever Pay's webhook deliveries: proving one came from Ever Pay, and saying what it is about.
//!
//! Ever Pay signs every delivery twice — Standard Webhooks headers (`webhook-id`,
//! `webhook-timestamp`, `webhook-signature`) and its own Stripe-style mirror,
//! `Ever-Pay-Signature: t=<unix>,v1=<hex HMAC-SHA256(secret, "<t>.<body>")>`. This verifies the
//! mirror, inside a **five-minute** window, comparing in constant time; a header may carry several
//! `v1` values during a secret rotation and any one matching is enough.
//!
//! As with every rail, a verified delivery is **a hint to go and look**: the handler reads the
//! object back before it acts.

use std::collections::BTreeMap;

use ever_now_core::Rail;
use ever_now_payments_api::{
    Notification, NotificationError, NotificationKind, RailEventKind, RailRef,
};
use hmac::{Hmac, Mac};
use serde_json::Value;
use sha2::Sha256;
use subtle::ConstantTimeEq as _;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// The signature header, lower-cased as the verifier receives header names.
pub const SIGNATURE_HEADER: &str = "ever-pay-signature";

/// How far a delivery's timestamp may be from now, either way.
pub const TOLERANCE_SECONDS: i64 = 300;

/// The most `v1=` values one header may make the verifier try.
const MAX_CANDIDATES: usize = 8;

type HmacSha256 = Hmac<Sha256>;

/// The `Ever-Pay-Signature` value for `body` at `timestamp` — what Ever Pay sends, and what the
/// tests sign with.
#[must_use]
pub fn sign(secret: &str, timestamp: i64, body: &[u8]) -> String {
    // HMAC accepts a key of any length, so the `else` is unreachable.
    let Ok(mut mac) = HmacSha256::new_from_slice(secret.as_bytes()) else {
        return String::new();
    };
    mac.update(timestamp.to_string().as_bytes());
    mac.update(b".");
    mac.update(body);
    format!(
        "t={timestamp},v1={}",
        hex::encode(mac.finalize().into_bytes())
    )
}

/// Verifies a `Ever-Pay-Signature` header over the raw body.
///
/// # Errors
/// [`NotificationError::Unverified`] for a missing or malformed header, a timestamp outside the
/// window, or no matching signature — and nothing about the body may then be trusted.
pub fn verify(
    secret: &str,
    header: &str,
    body: &[u8],
    now: OffsetDateTime,
) -> Result<(), NotificationError> {
    let mut timestamp: Option<i64> = None;
    let mut candidates: Vec<Vec<u8>> = Vec::new();
    for part in header.split(',') {
        match part.trim().split_once('=') {
            Some(("t", value)) => timestamp = value.parse().ok(),
            // A rotation carries two or three; a header with dozens is not one we owe a check to.
            Some(("v1", value)) if candidates.len() < MAX_CANDIDATES => {
                if let Ok(bytes) = hex::decode(value) {
                    candidates.push(bytes);
                }
            }
            _ => {}
        }
    }
    let timestamp = timestamp
        .ok_or_else(|| NotificationError::Unverified("signature has no timestamp".to_owned()))?;
    if now.unix_timestamp().abs_diff(timestamp) > TOLERANCE_SECONDS.unsigned_abs() {
        return Err(NotificationError::Unverified(
            "signature outside the five-minute window".to_owned(),
        ));
    }
    if candidates.is_empty() {
        return Err(NotificationError::Unverified(
            "signature has no v1 value".to_owned(),
        ));
    }
    // The MAC once; each candidate compared to it in constant time.
    let Ok(mut mac) = HmacSha256::new_from_slice(secret.as_bytes()) else {
        return Err(NotificationError::Unverified("unusable secret".to_owned()));
    };
    mac.update(timestamp.to_string().as_bytes());
    mac.update(b".");
    mac.update(body);
    let expected = mac.finalize().into_bytes();
    for candidate in &candidates {
        if bool::from(expected[..].ct_eq(candidate.as_slice())) {
            return Ok(());
        }
    }
    Err(NotificationError::Unverified(
        "signature does not match".to_owned(),
    ))
}

fn text<'a>(value: &'a Value, path: &[&str]) -> Option<&'a str> {
    let mut at = value;
    for key in path {
        at = at.get(key)?;
    }
    at.as_str()
}

/// What a verified Ever Pay event is about, in the contract's vocabulary.
///
/// | Ever Pay event | Notification | reference |
/// |---|---|---|
/// | `charge.failed` | `Capture(CaptureFailed)` | the flow (`flow_…`) — a slot's block was declined |
/// | `charge.succeeded` of a capture | `CaptureSucceeded` | the flow — the slot's money landed |
/// | `dispute.opened` / `dispute.closed` | `Dispute(…)` | the disputed charge (`chg_…`) / the dispute (`dp_…`) |
/// | `payee.connected` / `.restricted` / `.disconnected` | `PayeeUpdated` | the payee (`pye_…`) |
/// | `payer.payment_method_saved` | `HostedCompleted` | the payer (`pyr_…`) |
/// | anything else | `Unhandled(type)` | — recorded and answered, never retried |
///
/// The flow is named from the event's snapshot (`data.object.flow`), which Ever Pay includes only
/// for an endpoint created with `include_snapshot: true`; a thin event names the charge instead.
///
/// `charge.refunded` and `payout.mirrored` are deliberately `Unhandled`: this rail answers a refund
/// with its settled status in the call itself (Ever Pay records it at once), and a direct pipe's
/// payouts are the seller's provider's own schedule — neither is a fact an Ever Now movement waits for.
///
/// # Errors
/// [`NotificationError::Malformed`] when the body is not an Ever Pay event.
pub fn notification(rail: &Rail, body: &[u8]) -> Result<Notification, NotificationError> {
    let event: Value = serde_json::from_slice(body)
        .map_err(|error| NotificationError::Malformed(format!("not JSON: {error}")))?;
    if text(&event, &["object"]) != Some("event") {
        return Err(NotificationError::Malformed(
            "not an Ever Pay event".to_owned(),
        ));
    }
    let event_id = text(&event, &["id"])
        .ok_or_else(|| NotificationError::Malformed("event has no id".to_owned()))?
        .to_owned();
    let kind = text(&event, &["type"])
        .ok_or_else(|| NotificationError::Malformed("event has no type".to_owned()))?
        .to_owned();
    let occurred_at = text(&event, &["created"])
        .and_then(|at| OffsetDateTime::parse(at, &Rfc3339).ok())
        .ok_or_else(|| NotificationError::Malformed("event has no created instant".to_owned()))?;
    let related = text(&event, &["related_object", "id"]).map(str::to_owned);
    let object = event
        .get("data")
        .and_then(|d| d.get("object"))
        .cloned()
        .unwrap_or(Value::Null);
    let flow = text(&object, &["flow"]).map(str::to_owned);
    let metadata: BTreeMap<String, String> = object
        .get("metadata")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_owned())))
                .collect()
        })
        .unwrap_or_default();
    let reference = |id: Option<String>| id.map(|id| RailRef::new(rail.clone(), id));
    let amount_minor = object
        .get("amount")
        .and_then(|a| a.get("minor"))
        .and_then(Value::as_i64);

    let (kind, reference) = match kind.as_str() {
        // A charge failing on a sale's flow — the slot's block declined when the slot started, or
        // its capture refused — is a fact about the capture Ever Now already booked. The handler
        // reads the flow back before it believes it (`checkout::notifications::capture_fact`).
        "charge.failed" => (
            NotificationKind::Capture(RailEventKind::CaptureFailed {
                reason: text(&object, &["failure", "code"])
                    .unwrap_or("charge_failed")
                    .to_owned(),
            }),
            reference(flow.or(related)),
        ),
        // The close is announced BEFORE its capture (Ever Pay books the final checkpoint, closes,
        // then captures), so the money fact is the capture's own event, not `flow.closed`.
        "charge.succeeded" if matches!(text(&object, &["kind"]), Some("capture" | "charge")) => (
            NotificationKind::CaptureSucceeded,
            reference(flow.or(related)),
        ),
        // Ever Pay's dispute names the disputed CHARGE (`charge`), not its flow.
        "dispute.opened" => (
            NotificationKind::Dispute(RailEventKind::DisputeOpened {
                amount: ever_now_core::Money::from_minor(
                    amount_minor.unwrap_or(0),
                    ever_now_core::Currency::Usd,
                ),
            }),
            reference(text(&object, &["charge"]).map(str::to_owned).or(related)),
        ),
        // `{id, outcome}` only: `won | lost | withdrawn`. Upheld = decided against the merchant.
        "dispute.closed" => (
            NotificationKind::Dispute(RailEventKind::DisputeClosed {
                upheld: text(&object, &["outcome"]) == Some("lost"),
            }),
            reference(related),
        ),
        "payee.connected" | "payee.restricted" | "payee.disconnected" => {
            (NotificationKind::PayeeUpdated, reference(related))
        }
        "payer.payment_method_saved" => (NotificationKind::HostedCompleted, reference(related)),
        other => (
            NotificationKind::Unhandled(other.to_owned()),
            reference(related),
        ),
    };
    Ok(Notification {
        event_id,
        kind,
        reference,
        hosted: None,
        occurred_at,
        metadata,
        raw: object,
    })
}

#[cfg(test)]
mod tests {
    use super::{notification, sign, verify};
    use ever_now_core::Rail;
    use ever_now_payments_api::{NotificationError, NotificationKind, RailEventKind};
    use time::{Duration, OffsetDateTime};

    const SECRET: &str = "whsec_test_secret";

    fn now() -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap()
    }

    /// A known-good vector, computed outside this crate (Python's `hmac` over the same bytes) —
    /// and the key is the secret's raw bytes, `whsec_` prefix included, exactly as Ever Pay's
    /// `ever_pay_signature` keys it (the Standard Webhooks header decodes the base64 part instead).
    #[test]
    fn the_signature_matches_an_independent_vector() {
        assert_eq!(
            sign(SECRET, 1_800_000_000, br#"{"a":1}"#),
            "t=1800000000,v1=f91cfd3779a6991427a8fb8e0746a734265b52c3b729acdc3a15746491dc0c16"
        );
    }

    #[test]
    fn a_fresh_signature_verifies_and_every_tampering_is_refused() {
        let body = br#"{"object":"event"}"#;
        let header = sign(SECRET, now().unix_timestamp(), body);
        verify(SECRET, &header, body, now()).expect("the control: a genuine delivery verifies");

        // A different body, a different secret, a stale or future timestamp: all refused.
        assert!(verify(SECRET, &header, br#"{"object":"evil"}"#, now()).is_err());
        assert!(verify("whsec_other", &header, body, now()).is_err());
        assert!(verify(SECRET, &header, body, now() + Duration::seconds(301)).is_err());
        assert!(verify(SECRET, &header, body, now() - Duration::seconds(301)).is_err());
        // Inside the window either way is fine.
        assert!(verify(SECRET, &header, body, now() + Duration::seconds(299)).is_ok());
        // Malformed headers.
        assert!(matches!(
            verify(SECRET, "v1=00", body, now()),
            Err(NotificationError::Unverified(_))
        ));
        assert!(
            verify(
                SECRET,
                &format!("t={}", now().unix_timestamp()),
                body,
                now()
            )
            .is_err()
        );
        assert!(verify(SECRET, "", body, now()).is_err());
    }

    #[test]
    fn a_rotation_header_with_several_signatures_verifies_on_any_one() {
        let body = b"{}";
        let good = sign(SECRET, now().unix_timestamp(), body);
        let v1 = good.split("v1=").nth(1).unwrap();
        let header = format!(
            "t={},v1={},v1={v1}",
            now().unix_timestamp(),
            "00".repeat(32)
        );
        verify(SECRET, &header, body, now()).unwrap();
    }

    fn event(kind: &str, related: &str, object: &serde_json::Value) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "id": "evt_1",
            "object": "event",
            "type": kind,
            "created": "2026-11-06T12:00:00.000000000Z",
            "livemode": false,
            "related_object": { "id": related, "type": "x", "url": "/v1/x" },
            "data": { "object": object },
        }))
        .unwrap()
    }

    #[test]
    fn events_map_to_the_contract_vocabulary() {
        let rail = Rail::new("ever-pay").unwrap();
        let failed = notification(
            &rail,
            &event(
                "charge.failed",
                "chg_1",
                &serde_json::json!({
                    "kind": "authorize", "status": "failed", "flow": "flow_9",
                    "failure": { "code": "card_declined", "next_action_url": null },
                    "metadata": { "ever_now_slot": "s1" },
                }),
            ),
        )
        .unwrap();
        // A declined slot is a fact about the capture Ever Now booked, routed to the
        // inbox the worker resolves — not a checkout payment nobody holds.
        assert_eq!(
            failed.kind,
            NotificationKind::Capture(RailEventKind::CaptureFailed {
                reason: "card_declined".into()
            })
        );
        assert_eq!(failed.reference.unwrap().id, "flow_9");
        assert_eq!(
            failed.metadata.get("ever_now_slot").map(String::as_str),
            Some("s1")
        );
        assert_eq!(failed.event_id, "evt_1");

        let connected = notification(
            &rail,
            &event("payee.connected", "pye_1", &serde_json::json!({})),
        )
        .unwrap();
        assert_eq!(connected.kind, NotificationKind::PayeeUpdated);
        assert_eq!(connected.reference.unwrap().id, "pye_1");

        let captured = notification(
            &rail,
            &event(
                "charge.succeeded",
                "chg_3",
                &serde_json::json!({ "kind": "capture", "flow": "flow_3" }),
            ),
        )
        .unwrap();
        assert_eq!(captured.kind, NotificationKind::CaptureSucceeded);
        assert_eq!(captured.reference.unwrap().id, "flow_3");
        // Controls: an authorization succeeding is not money taken, and the close itself is
        // announced before its capture, so neither may read as one.
        let authorized = notification(
            &rail,
            &event(
                "charge.succeeded",
                "chg_4",
                &serde_json::json!({ "kind": "authorize", "flow": "flow_3" }),
            ),
        )
        .unwrap();
        assert_eq!(
            authorized.kind,
            NotificationKind::Unhandled("charge.succeeded".into())
        );
        let closed = notification(
            &rail,
            &event("flow.closed", "flow_3", &serde_json::json!({})),
        )
        .unwrap();
        assert_eq!(
            closed.kind,
            NotificationKind::Unhandled("flow.closed".into())
        );

        let refunded = notification(
            &rail,
            &event("charge.refunded", "chg_1", &serde_json::json!({})),
        )
        .unwrap();
        assert_eq!(
            refunded.kind,
            NotificationKind::Unhandled("charge.refunded".into())
        );
    }

    #[test]
    fn disputes_are_read_in_ever_pay_s_own_shapes() {
        let rail = Rail::new("ever-pay").unwrap();
        // Ever Pay's own shapes — `dispute.opened` names the charge, `dispute.closed`
        // carries only `{id, outcome}`.
        let dispute = notification(
            &rail,
            &event(
                "dispute.opened",
                "dp_1",
                &serde_json::json!({
                    "id": "dp_1", "object": "dispute", "charge": "chg_7", "payee": "pye_1",
                    "payer": "pyr_1", "amount": { "amount": "5.54", "currency": "USD", "minor": 554 },
                    "evidence_due_at": null,
                }),
            ),
        )
        .unwrap();
        assert!(matches!(
            dispute.kind,
            NotificationKind::Dispute(RailEventKind::DisputeOpened { amount }) if amount.minor() == 554
        ));
        assert_eq!(dispute.reference.unwrap().id, "chg_7");
        for (outcome, upheld) in [("lost", true), ("won", false), ("withdrawn", false)] {
            let closed = notification(
                &rail,
                &event(
                    "dispute.closed",
                    "dp_1",
                    &serde_json::json!({ "id": "dp_1", "outcome": outcome }),
                ),
            )
            .unwrap();
            assert_eq!(
                closed.kind,
                NotificationKind::Dispute(RailEventKind::DisputeClosed { upheld }),
                "{outcome}"
            );
        }
    }

    #[test]
    fn a_body_that_is_not_an_event_is_malformed() {
        let rail = Rail::new("ever-pay").unwrap();
        assert!(matches!(
            notification(&rail, b"not json"),
            Err(NotificationError::Malformed(_))
        ));
        assert!(matches!(
            notification(&rail, br#"{"object":"flow","id":"flow_1"}"#),
            Err(NotificationError::Malformed(_))
        ));
    }
}

// SPDX-License-Identifier: Apache-2.0
//! Notification verification and routing — pure functions over raw bytes.
//!
//! # Why hand-rolled and not `async-stripe-webhook`
//!
//! D67 pins one release candidate deliberately; a second rc crate for a forty-line algorithm is
//! audit surface in the money path. And the parser it would give — typed `Event` objects — is
//! exactly what this design does **not** want: the handlers read `id`, `type`, the object id and
//! its metadata from the raw JSON and then **inspect the object at the rail** rather than trust
//! the payload's shape. A delivery is a hint to go and look.
//!
//! # The scheme
//!
//! ```text
//! Stripe-Signature: t=<unix seconds>,v1=<hex>[,v1=<hex>…][,v0=…]
//! expected = HMAC-SHA256(secret, "<t>.<raw body>")
//! accept iff ANY v1 == expected (constant time)  AND  |now − t| ≤ TOLERANCE
//! ```
//!
//! Several `v1` values appear during a secret rotation; each is checked against a fresh MAC and
//! any match accepts. The compare is `Mac::verify_slice`, which is constant-time by construction —
//! a hand-written `==` over hex strings would leak the position of the first differing byte.

use std::collections::BTreeMap;

use ever_now_core::{Currency, Money, Rail};
use ever_now_payments_api::{
    Notification, NotificationError, NotificationKind, RailEventKind, RailRef,
};
use hmac::{Hmac, Mac as _};
use sha2::Sha256;
use time::OffsetDateTime;

/// How far a delivery's timestamp may sit from `now`. Stripe's own recommendation.
pub const TOLERANCE_SECONDS: i64 = 300;

type HmacSha256 = Hmac<Sha256>;

/// Verifies a `Stripe-Signature` header against the raw body.
///
/// # Errors
/// [`NotificationError::Unverified`] for a missing or malformed header, a timestamp outside the
/// tolerance, or no `v1` that matches. The reason names WHICH check failed, and never quotes the
/// body or a signature.
pub fn verify_signature(
    secret: &str,
    header: Option<&str>,
    body: &[u8],
    now: OffsetDateTime,
) -> Result<(), NotificationError> {
    let header = header
        .ok_or_else(|| NotificationError::Unverified("no Stripe-Signature header".to_owned()))?;
    let mut timestamp: Option<i64> = None;
    let mut candidates: Vec<Vec<u8>> = Vec::new();
    for part in header.split(',') {
        let Some((key, value)) = part.trim().split_once('=') else {
            continue;
        };
        match key {
            "t" => {
                timestamp = Some(value.parse().map_err(|_| {
                    NotificationError::Unverified("Stripe-Signature `t` is not a number".to_owned())
                })?);
            }
            "v1" => match hex::decode(value) {
                Ok(bytes) => candidates.push(bytes),
                Err(_) => {
                    return Err(NotificationError::Unverified(
                        "Stripe-Signature `v1` is not hex".to_owned(),
                    ));
                }
            },
            // `v0` and anything else Stripe adds later: ignored, as Stripe documents.
            _ => {}
        }
    }
    let timestamp = timestamp
        .ok_or_else(|| NotificationError::Unverified("Stripe-Signature has no `t`".to_owned()))?;
    if candidates.is_empty() {
        return Err(NotificationError::Unverified(
            "Stripe-Signature has no `v1`".to_owned(),
        ));
    }
    // The tolerance is checked BEFORE the MAC, so a replayed old delivery is refused for being
    // old — the more useful reason — rather than for its (valid) signature.
    let skew = (now.unix_timestamp() - timestamp).abs();
    if skew > TOLERANCE_SECONDS {
        return Err(NotificationError::Unverified(format!(
            "Stripe-Signature timestamp is {skew}s from now (tolerance {TOLERANCE_SECONDS}s)"
        )));
    }
    let accepted = candidates.iter().any(|candidate| {
        let Ok(mut mac) = HmacSha256::new_from_slice(secret.as_bytes()) else {
            return false;
        };
        mac.update(timestamp.to_string().as_bytes());
        mac.update(b".");
        mac.update(body);
        mac.verify_slice(candidate).is_ok()
    });
    if accepted {
        Ok(())
    } else {
        Err(NotificationError::Unverified(
            "no Stripe-Signature `v1` matches this body".to_owned(),
        ))
    }
}

/// Signs a body the way Stripe does — for tests that deliver a real-shaped event to the route
/// without the Stripe CLI, and for nothing else.
#[must_use]
pub fn sign_for_test(secret: &str, timestamp: i64, body: &[u8]) -> String {
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes())
        .unwrap_or_else(|_| unreachable!("HMAC accepts a key of any length"));
    mac.update(timestamp.to_string().as_bytes());
    mac.update(b".");
    mac.update(body);
    format!(
        "t={timestamp},v1={}",
        hex::encode(mac.finalize().into_bytes())
    )
}

/// The fields a delivery is routed on, read from the raw JSON and nothing else.
struct Parsed {
    event_id: String,
    event_type: String,
    created: Option<i64>,
    object: serde_json::Value,
}

fn parse(body: &[u8]) -> Result<Parsed, NotificationError> {
    let value: serde_json::Value = serde_json::from_slice(body)
        .map_err(|error| NotificationError::Malformed(format!("body is not JSON: {error}")))?;
    let event_id = value
        .get("id")
        .and_then(serde_json::Value::as_str)
        .filter(|id| id.starts_with("evt_"))
        .ok_or_else(|| NotificationError::Malformed("no event `id`".to_owned()))?
        .to_owned();
    let event_type = value
        .get("type")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| NotificationError::Malformed("no event `type`".to_owned()))?
        .to_owned();
    let created = value.get("created").and_then(serde_json::Value::as_i64);
    let object = value
        .pointer("/data/object")
        .cloned()
        .ok_or_else(|| NotificationError::Malformed("no `data.object`".to_owned()))?;
    Ok(Parsed {
        event_id,
        event_type,
        created,
        object,
    })
}

fn text<'a>(object: &'a serde_json::Value, key: &str) -> Option<&'a str> {
    object.get(key).and_then(serde_json::Value::as_str)
}

fn metadata_of(object: &serde_json::Value) -> BTreeMap<String, String> {
    object
        .get("metadata")
        .and_then(serde_json::Value::as_object)
        .map(|map| {
            map.iter()
                .filter_map(|(key, value)| value.as_str().map(|v| (key.clone(), v.to_owned())))
                .collect()
        })
        .unwrap_or_default()
}

/// Routes a verified body: what it is about, and which object.
///
/// Reads only what routing needs. The amount on a dispute is taken from the payload because the
/// contract's `DisputeOpened` carries one and there is no rail call for it yet — it is recorded,
/// not acted on (the dispute path is a product decision, per the worker).
///
/// # Errors
/// [`NotificationError::Malformed`] when the body is not an event.
#[expect(
    clippy::too_many_lines,
    reason = "one match from Stripe's event-type strings to the contract's vocabulary; the value \
              of the table is that every type this build handles is readable in one place"
)]
pub fn route(
    rail: &Rail,
    body: &[u8],
    now: OffsetDateTime,
) -> Result<Notification, NotificationError> {
    let parsed = parse(body)?;
    let object = &parsed.object;
    let object_id = text(object, "id").map(str::to_owned);
    let reference_of = |id: Option<String>| id.map(|id| RailRef::new(rail.clone(), id));
    let reason_of = |key: &str| text(object, key).unwrap_or("unknown").to_owned();

    let (kind, reference, hosted) = match parsed.event_type.as_str() {
        "payment_intent.amount_capturable_updated" => {
            (NotificationKind::HoldPlaced, reference_of(object_id), None)
        }
        "payment_intent.succeeded" => (
            NotificationKind::CaptureSucceeded,
            reference_of(object_id),
            None,
        ),
        "payment_intent.payment_failed" => (
            NotificationKind::PaymentFailed,
            reference_of(object_id),
            None,
        ),
        "payment_intent.canceled" => (NotificationKind::Cancelled, reference_of(object_id), None),
        // The page names the payment it produced; the handler acts on the PAYMENT.
        "checkout.session.completed" => (
            NotificationKind::HostedCompleted,
            reference_of(text(object, "payment_intent").map(str::to_owned)),
            reference_of(object_id),
        ),
        "refund.created" | "refund.updated" | "charge.refund.updated" => {
            let kind = match text(object, "status") {
                Some("succeeded") => NotificationKind::Refund(RailEventKind::RefundSettled),
                Some("failed" | "canceled") => {
                    NotificationKind::Refund(RailEventKind::RefundFailed {
                        reason: reason_of("failure_reason"),
                    })
                }
                // Pending is not a terminal fact; recorded, not resolved.
                other => NotificationKind::Unhandled(format!(
                    "{}:{}",
                    parsed.event_type,
                    other.unwrap_or("no-status")
                )),
            };
            (kind, reference_of(object_id), None)
        }
        "refund.failed" => (
            NotificationKind::Refund(RailEventKind::RefundFailed {
                reason: reason_of("failure_reason"),
            }),
            reference_of(object_id),
            None,
        ),
        "charge.dispute.created" => {
            let amount = object
                .get("amount")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            (
                NotificationKind::Dispute(RailEventKind::DisputeOpened {
                    amount: Money::from_minor(amount, Currency::Usd),
                }),
                reference_of(object_id),
                None,
            )
        }
        "charge.dispute.closed" => (
            NotificationKind::Dispute(RailEventKind::DisputeClosed {
                upheld: text(object, "status") == Some("lost"),
            }),
            reference_of(object_id),
            None,
        ),
        "account.updated" => (
            NotificationKind::PayeeUpdated,
            reference_of(object_id),
            None,
        ),
        "payout.paid" => (
            NotificationKind::Payout(RailEventKind::PayoutSettled),
            reference_of(object_id),
            None,
        ),
        "payout.failed" => (
            NotificationKind::Payout(RailEventKind::PayoutFailed {
                reason: reason_of("failure_message"),
            }),
            reference_of(object_id),
            None,
        ),
        other => (
            NotificationKind::Unhandled(other.to_owned()),
            reference_of(object_id),
            None,
        ),
    };

    let occurred_at = parsed
        .created
        .and_then(|seconds| OffsetDateTime::from_unix_timestamp(seconds).ok())
        .unwrap_or(now);
    Ok(Notification {
        event_id: parsed.event_id,
        kind,
        reference,
        hosted,
        occurred_at,
        metadata: metadata_of(object),
        raw: parsed.object,
    })
}

#[cfg(test)]
mod tests {
    use ever_now_core::Rail;
    use ever_now_payments_api::{NotificationError, NotificationKind, RailEventKind};
    use time::OffsetDateTime;

    use super::{TOLERANCE_SECONDS, route, sign_for_test, verify_signature};

    const SECRET: &str = "whsec_test_only_not_a_real_secret";

    fn now() -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_800_000_000).expect("a valid instant")
    }

    fn body() -> Vec<u8> {
        br#"{"id":"evt_1","object":"event","type":"payment_intent.amount_capturable_updated","created":1800000000,"data":{"object":{"id":"pi_1","object":"payment_intent","status":"requires_capture","metadata":{"checkout_id":"01J"}}}}"#.to_vec()
    }

    /// The verifier accepts a payload signed in-test with the same primitive — and every way it
    /// can be wrong is refused: one flipped body byte, a stale timestamp, a wrong secret.
    #[test]
    fn a_correctly_signed_body_verifies_and_every_tamper_is_refused() {
        let body = body();
        let ts = now().unix_timestamp();
        let header = sign_for_test(SECRET, ts, &body);
        verify_signature(SECRET, Some(&header), &body, now()).expect("verifies");

        // One byte flipped in the body.
        let mut tampered = body.clone();
        tampered[10] ^= 0x01;
        assert!(matches!(
            verify_signature(SECRET, Some(&header), &tampered, now()),
            Err(NotificationError::Unverified(_))
        ));
        // Stale: 301 s old is refused, 300 s is not.
        let stale = now() + time::Duration::seconds(TOLERANCE_SECONDS + 1);
        assert!(verify_signature(SECRET, Some(&header), &body, stale).is_err());
        let edge = now() + time::Duration::seconds(TOLERANCE_SECONDS);
        verify_signature(SECRET, Some(&header), &body, edge).expect("inside the tolerance");
        // Wrong secret.
        assert!(verify_signature("whsec_other", Some(&header), &body, now()).is_err());
        // No header, no `t`, no `v1`.
        assert!(verify_signature(SECRET, None, &body, now()).is_err());
        assert!(verify_signature(SECRET, Some("v1=00"), &body, now()).is_err());
        assert!(verify_signature(SECRET, Some(&format!("t={ts}")), &body, now()).is_err());
    }

    /// During a secret rotation Stripe sends several `v1` values; any match accepts, and a
    /// header whose only `v1`s are wrong is still refused.
    #[test]
    fn a_rotated_secret_is_accepted_through_the_second_v1() {
        let body = body();
        let ts = now().unix_timestamp();
        let old = sign_for_test("whsec_old", ts, &body);
        let new = sign_for_test(SECRET, ts, &body);
        let new_v1 = new.split(",v1=").nth(1).expect("a v1");
        let rotated = format!("{old},v1={new_v1},v0=deadbeef");
        verify_signature(SECRET, Some(&rotated), &body, now()).expect("the second v1 matches");
        // The control: two wrong v1s are two wrong v1s.
        let wrong = format!("{old},v1={}", "ab".repeat(32));
        assert!(verify_signature(SECRET, Some(&wrong), &body, now()).is_err());
    }

    #[test]
    fn deliveries_are_routed_by_type_and_never_by_trusting_their_status() {
        let rail = Rail::new("stripe").expect("valid");
        let notification = route(&rail, &body(), now()).expect("routes");
        assert_eq!(notification.event_id, "evt_1");
        assert_eq!(notification.kind, NotificationKind::HoldPlaced);
        assert_eq!(
            notification.reference.as_ref().map(|r| r.id.as_str()),
            Some("pi_1")
        );
        assert_eq!(
            notification.metadata.get("checkout_id").map(String::as_str),
            Some("01J")
        );

        let session = br#"{"id":"evt_2","type":"checkout.session.completed","data":{"object":{"id":"cs_1","payment_intent":"pi_9","metadata":{}}}}"#;
        let notification = route(&rail, session, now()).expect("routes");
        assert_eq!(notification.kind, NotificationKind::HostedCompleted);
        assert_eq!(
            notification.reference.as_ref().map(|r| r.id.as_str()),
            Some("pi_9")
        );
        assert_eq!(
            notification.hosted.as_ref().map(|r| r.id.as_str()),
            Some("cs_1")
        );

        let refund = br#"{"id":"evt_3","type":"refund.updated","data":{"object":{"id":"re_1","status":"failed","failure_reason":"expired_or_canceled_card"}}}"#;
        let notification = route(&rail, refund, now()).expect("routes");
        assert!(matches!(
            notification.kind,
            NotificationKind::Refund(RailEventKind::RefundFailed { ref reason }) if reason == "expired_or_canceled_card"
        ));

        let unknown =
            br#"{"id":"evt_4","type":"customer.created","data":{"object":{"id":"cus_1"}}}"#;
        let notification = route(&rail, unknown, now()).expect("routes");
        assert_eq!(
            notification.kind,
            NotificationKind::Unhandled("customer.created".to_owned())
        );

        // Not an event at all.
        assert!(matches!(
            route(&rail, b"{\"id\":\"pi_1\"}", now()),
            Err(NotificationError::Malformed(_))
        ));
    }
}

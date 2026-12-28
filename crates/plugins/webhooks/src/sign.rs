// SPDX-License-Identifier: Apache-2.0
//! Standard Webhooks signing — the part an integrator verifies with somebody else's library.
//!
//! # Why this follows a published standard rather than inventing a header
//!
//! The point of signing is that the receiver can check it, and the receiver is not us. Every
//! bespoke scheme makes an integrator write crypto against our prose, which is how a verification
//! step ends up being skipped in production by somebody in a hurry. `standardwebhooks.com` has
//! libraries in a dozen languages, and `webhooks.spec.ts` verifies a real delivery with one of
//! them rather than with this file — a signature only our own code can check is not a signature,
//! it is a checksum.
//!
//! # The shape, exactly
//!
//! ```text
//! webhook-id:        msg_01J...            the delivery's own id
//! webhook-timestamp: 1757779200            seconds, not millis
//! webhook-signature: v1,<base64 HMAC>      space-separated list; v1 is HMAC-SHA256
//! ```
//!
//! and the signed content is `{id}.{timestamp}.{payload}` with literal dots. The id and the
//! timestamp are in the signature for the two attacks the payload alone does not stop: replaying
//! a captured delivery, and pointing a delivery meant for one event at another.
//!
//! # Why the secret is base64 after a `whsec_` prefix
//!
//! The prefix is what lets a leaked secret be recognised in a log or a paste — the same reason
//! every other secret in this product carries one. The bytes after it are the key; a verifier that
//! hashed the prefixed STRING would get a different answer from every off-the-shelf library, so
//! the prefix is stripped before decoding and that is worth stating because it is the one detail
//! an implementation gets wrong.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use ever_now_core::{EverNowError, Result};
use hmac::{Hmac, Mac as _};
use rand::TryRngCore as _;
use sha2::Sha256;

/// The prefix every signing secret carries, so a leak is recognisable on sight.
pub const SECRET_PREFIX: &str = "whsec_";

/// How far a delivery's timestamp may be from the verifier's clock before it is a replay.
///
/// Five minutes each way is what the standard's own libraries default to. It is stated here
/// because the SENDER has to stay inside it too: a delivery signed and then sat on for ten minutes
/// by a retry ladder would be refused by a correct receiver, which is why the ladder re-signs on
/// every attempt rather than storing one signature.
pub const TOLERANCE_SECONDS: i64 = 300;

/// Mints a signing secret: `whsec_` and 32 random bytes, base64.
///
/// # Errors
/// [`EverNowError::Internal`] when the OS entropy source fails — which is not a case to paper over
/// with a weaker key.
pub fn mint_secret() -> Result<String> {
    let mut bytes = [0_u8; 32];
    rand::rngs::OsRng
        .try_fill_bytes(&mut bytes)
        .map_err(|error| {
            EverNowError::Internal(format!("no OS entropy for a webhook secret: {error}"))
        })?;
    Ok(format!("{SECRET_PREFIX}{}", BASE64.encode(bytes)))
}

/// The `webhook-signature` header value for one delivery.
///
/// `id` is the delivery's id and `timestamp` is whole seconds. Both go into the signed content, so
/// a receiver that checks the signature has also checked that this body was signed for THIS
/// delivery at THIS time.
///
/// # Errors
/// [`EverNowError::Invalid`] when the secret is not a `whsec_` base64 key — a caller handing one in
/// has a configuration problem, not a crypto problem, and the difference is worth a sentence.
pub fn sign(secret: &str, id: &str, timestamp: i64, payload: &str) -> Result<String> {
    let key = secret_bytes(secret)?;
    let signed = format!("{id}.{timestamp}.{payload}");
    // `new_from_slice` only fails for a key length no HMAC accepts, and HMAC-SHA256 accepts every
    // length — so this cannot fail for a key that decoded at all.
    let mut mac = Hmac::<Sha256>::new_from_slice(&key)
        .map_err(|error| EverNowError::Internal(format!("hmac key: {error}")))?;
    mac.update(signed.as_bytes());
    Ok(format!("v1,{}", BASE64.encode(mac.finalize().into_bytes())))
}

/// The key bytes behind a `whsec_` secret.
fn secret_bytes(secret: &str) -> Result<Vec<u8>> {
    let encoded = secret.strip_prefix(SECRET_PREFIX).ok_or_else(|| {
        EverNowError::invalid(format!(
            "a webhook secret starts with `{SECRET_PREFIX}` — this one does not"
        ))
    })?;
    BASE64
        .decode(encoded)
        .map_err(|error| EverNowError::invalid(format!("a webhook secret is base64: {error}")))
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        reason = "assertions in tests are the point"
    )]

    use super::{SECRET_PREFIX, mint_secret, sign};

    /// The standard's own worked example, so this file is checked against the specification rather
    /// than against itself. Any off-the-shelf verifier produces this signature for these inputs.
    #[test]
    fn it_matches_the_standard_webhooks_worked_example() {
        let secret = "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw";
        let id = "msg_p5jXN8AQM9LWM0D4loKWxJek";
        let timestamp = 1_614_265_330_i64;
        let payload = r#"{"test": 2432232314}"#;
        let signature = sign(secret, id, timestamp, payload).expect("sign");
        assert_eq!(
            signature, "v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE=",
            "the signature does not match the published example — an integrator's library will \
             reject every delivery this product sends"
        );
    }

    #[test]
    fn the_id_and_the_timestamp_are_in_the_signature() {
        // Both are in the signed content for an attack the payload alone does not stop: replaying
        // a captured delivery, and pointing one meant for a different event at this one. If either
        // stopped mattering, a receiver could not tell those apart and neither could this test.
        let secret = "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw";
        let payload = r#"{"a":1}"#;
        let base = sign(secret, "msg_a", 1, payload).expect("sign");
        assert_ne!(base, sign(secret, "msg_b", 1, payload).expect("sign"));
        assert_ne!(base, sign(secret, "msg_a", 2, payload).expect("sign"));
        // And the payload, obviously — the control that the other two mean anything.
        assert_ne!(base, sign(secret, "msg_a", 1, r#"{"a":2}"#).expect("sign"));
    }

    /// Every vector in the shared SDK conformance file is exactly what this signer produces.
    ///
    /// The TypeScript client's verifier is tested against the same file
    /// (`packages/runtime/api-client/test/webhooks.test.ts`), so the signer and the verifier are
    /// held to one set of bytes rather than each to its own reading of the standard.
    #[test]
    fn every_shared_sdk_vector_is_what_this_signs() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../contracts/developer/sdk-conformance.json"
        ))
        .expect("the shared conformance file is JSON");
        let vectors = fixture
            .pointer("/webhooks/vectors")
            .and_then(serde_json::Value::as_array)
            .expect("a vector list");
        assert!(vectors.len() >= 3, "only {} vectors", vectors.len());
        for vector in vectors {
            let text = |key: &str| {
                vector
                    .get(key)
                    .and_then(serde_json::Value::as_str)
                    .expect("every vector carries name, secret, id, payload and signature")
            };
            let timestamp = vector
                .get("timestamp")
                .and_then(serde_json::Value::as_i64)
                .expect("a whole-second timestamp");
            assert_eq!(
                sign(text("secret"), text("id"), timestamp, text("payload")).expect("sign"),
                text("signature"),
                "the signer and the shared vector `{}` disagree",
                text("name")
            );
        }
        // The control: the file's first vector is the standard's own example, pinned independently
        // above — so the loop is checking against the specification, not against this signer's past.
        assert_eq!(
            vectors
                .first()
                .and_then(|vector| vector.get("signature"))
                .and_then(serde_json::Value::as_str),
            Some("v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE=")
        );
    }

    #[test]
    fn a_secret_without_the_prefix_is_refused_with_a_sentence() {
        // A configuration problem, not a crypto one: hashing the wrong bytes would produce a
        // signature every receiver rejects, silently, for as long as nobody read the logs.
        let plain = "MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw";
        assert!(sign(plain, "msg_a", 1, "{}").is_err());
        assert!(sign("whsec_not base64!", "msg_a", 1, "{}").is_err());

        // THE CONTROL: the same key WITH the prefix signs.
        assert!(sign(&format!("{SECRET_PREFIX}{plain}"), "msg_a", 1, "{}").is_ok());
    }

    #[test]
    fn a_minted_secret_signs_and_two_are_not_the_same() {
        let one = mint_secret().expect("mint");
        let two = mint_secret().expect("mint");
        assert!(one.starts_with(SECRET_PREFIX));
        assert_ne!(one, two, "two minted secrets were identical");
        // And it is usable: a secret that cannot sign is a registration that silently never
        // delivers.
        assert!(sign(&one, "msg_a", 1, "{}").is_ok());
    }
}

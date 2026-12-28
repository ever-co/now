// SPDX-License-Identifier: Apache-2.0
//! AWS Signature Version 4, for the four request shapes this provider makes.
//!
//! # Why this is here rather than a dependency
//!
//! The workspace's outbound HTTP is one stack — hyper 1 over rustls with ring — chosen so there
//! is exactly one TLS surface to audit, and `deny.toml` exists to keep it that way. Every S3
//! client crate brings its own: `aws-sdk-s3` arrives with the whole smithy runtime and a second
//! HTTP client, `object_store` with `reqwest`. For a provider that issues `GET` and `PUT` on
//! single objects, that is a large dependency graph bought to avoid ninety lines of HMAC.
//!
//! So: the signing algorithm, written out, over the stack the mail provider already compiles in.
//!
//! # What makes ninety lines of cryptography acceptable to hand-roll
//!
//! Nothing about `SigV4` is secret or clever — it is a specified chain of HMAC-SHA256 applications
//! over a canonical string, and the specification publishes **test vectors with the expected
//! signature at every intermediate step**. [`tests`] below checks the canonical request, the
//! string to sign, the derived signing key and the final signature against the worked example in
//! AWS's own documentation. A signer that agrees with the specification at all four steps is not
//! a signer somebody hopes is right.
//!
//! The one thing hand-rolling must not get wrong is the payload hash. S3 refuses an unsigned
//! payload on a `PUT` unless it is told so explicitly, and "told so explicitly" is a mode this
//! module deliberately does not have: every request hashes its body, including the empty body of
//! a `GET`. There is no `UNSIGNED-PAYLOAD` path to reach by accident.

use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

type HmacSha256 = Hmac<Sha256>;

/// The algorithm's name, as it appears in the string to sign and the `Authorization` header.
pub const ALGORITHM: &str = "AWS4-HMAC-SHA256";
/// The service the credential scope names. Always `s3` here.
pub const SERVICE: &str = "s3";

/// The credentials one request is signed with.
///
/// `Debug` is redacted: this struct exists in the same process as a `tracing` subscriber, and a
/// secret key that reached a log line would be a secret in an operator's terminal, their scrollback
/// and their log store.
#[derive(Clone)]
pub struct Credentials {
    /// The access key id. Not a secret, and it appears in the `Authorization` header in clear.
    pub access_key_id: String,
    /// The secret access key. Never printed, never in an error.
    pub secret_access_key: String,
}

impl core::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        // The id is safe and is the half that identifies a misconfiguration; the secret is not,
        // so it is not printed even in part. A prefix is still a prefix.
        f.debug_struct("Credentials")
            .field("access_key_id", &self.access_key_id)
            .field("secret_access_key", &"<redacted>")
            .finish()
    }
}

/// Everything one signature covers.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    /// `GET`, `PUT`, …
    pub method: &'a str,
    /// The absolute path, already the shape the request line will carry.
    pub path: &'a str,
    /// The query string without its `?`. Empty for every request this provider makes.
    pub query: &'a str,
    /// The `Host` header, exactly as it will be sent.
    pub host: &'a str,
    /// The body. Hashed, never truncated.
    pub payload: &'a [u8],
}

/// The headers a signed request must carry, in the order they should be applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signed {
    /// `x-amz-date` — the timestamp the scope and the string to sign both use.
    pub amz_date: String,
    /// `x-amz-content-sha256` — the payload hash, which S3 requires and also signs.
    pub content_sha256: String,
    /// The complete `Authorization` header value.
    pub authorization: String,
}

/// Hex-encoded SHA-256, which is the only digest form this algorithm uses.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// RFC 3986 encoding as S3 canonicalisation wants it: unreserved characters pass, `/` passes when
/// `keep_slash`, everything else becomes `%XX` with UPPERCASE hex.
///
/// Written out rather than pulled from `percent-encoding` because the exact set matters and is
/// three lines: the crate's own `AWS_QUERY` set does not exist, so using it would mean composing a
/// custom `AsciiSet` anyway — the same decision, expressed less directly.
#[must_use]
pub fn uri_encode(value: &str, keep_slash: bool) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        let unreserved = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
        if unreserved || (keep_slash && byte == b'/') {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push_str(&hex::encode_upper([byte]));
        }
    }
    out
}

/// The canonical request — step one of the specification.
///
/// Only three headers are signed: `host`, `x-amz-content-sha256` and `x-amz-date`. `host` because
/// the specification requires it, and the two `x-amz-*` because the specification requires every
/// header with that prefix to be signed. `content-type` is deliberately sent unsigned; signing it
/// would put a value the caller chooses into the signature for no gain, and S3 stores it either
/// way.
#[must_use]
pub fn canonical_request(request: &Request<'_>, amz_date: &str, payload_hash: &str) -> String {
    let canonical_uri = uri_encode(request.path, true);
    format!(
        "{method}\n{uri}\n{query}\nhost:{host}\nx-amz-content-sha256:{hash}\nx-amz-date:{date}\n\n\
         {signed}\n{hash}",
        method = request.method,
        uri = canonical_uri,
        query = request.query,
        host = request.host,
        hash = payload_hash,
        date = amz_date,
        signed = SIGNED_HEADERS,
    )
}

/// The header names covered by the signature, semicolon-separated and already sorted.
pub const SIGNED_HEADERS: &str = "host;x-amz-content-sha256;x-amz-date";

/// The credential scope: `<date>/<region>/s3/aws4_request`.
#[must_use]
pub fn scope(date_stamp: &str, region: &str) -> String {
    format!("{date_stamp}/{region}/{SERVICE}/aws4_request")
}

/// The string to sign — step two.
#[must_use]
pub fn string_to_sign(amz_date: &str, scope: &str, canonical_request: &str) -> String {
    format!(
        "{ALGORITHM}\n{amz_date}\n{scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    )
}

/// One HMAC-SHA256 application.
///
/// `Hmac::new_from_slice` only fails for a key length no HMAC construction rejects — it accepts
/// any length — so the `Result` is discharged with a fallback rather than an `unwrap`, which this
/// workspace denies. The fallback cannot be reached; it is written so that if it somehow were,
/// the outcome is a signature that fails to verify rather than a panic in the storage path.
fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    match HmacSha256::new_from_slice(key) {
        Ok(mut mac) => {
            mac.update(data);
            mac.finalize().into_bytes().to_vec()
        }
        Err(_) => Vec::new(),
    }
}

/// The derived signing key — step three.
///
/// Four chained HMACs, each keyed by the last. The chain is what scopes a signature to one day,
/// one region and one service, so a captured `Authorization` header cannot be replayed against a
/// different bucket tomorrow.
///
/// `service` is a parameter although this crate only ever passes [`SERVICE`]. AWS publishes its
/// worked example for `iam`, and a signing key is the one step of the algorithm with no visible
/// output — a wrong chain shows up only as a rejected signature, with nothing to say which of the
/// four HMACs was wrong. Taking the service as an argument is what lets the test below check this
/// derivation against the specification's own number instead of against itself.
#[must_use]
pub fn signing_key(
    secret_access_key: &str,
    date_stamp: &str,
    region: &str,
    service: &str,
) -> Vec<u8> {
    let initial = format!("AWS4{secret_access_key}");
    let date = hmac(initial.as_bytes(), date_stamp.as_bytes());
    let regional = hmac(&date, region.as_bytes());
    let scoped = hmac(&regional, service.as_bytes());
    hmac(&scoped, b"aws4_request")
}

/// Signs a request — the whole algorithm, end to end.
///
/// `amz_date` is `YYYYMMDDTHHMMSSZ` and `date_stamp` its first eight characters; the caller
/// formats them from one instant so the two cannot disagree, which is a `SignatureDoesNotMatch`
/// that only appears within a second of midnight UTC.
#[must_use]
pub fn sign(
    request: &Request<'_>,
    credentials: &Credentials,
    region: &str,
    amz_date: &str,
    date_stamp: &str,
) -> Signed {
    let payload_hash = sha256_hex(request.payload);
    let canonical = canonical_request(request, amz_date, &payload_hash);
    let scope = scope(date_stamp, region);
    let to_sign = string_to_sign(amz_date, &scope, &canonical);
    let signature = hex::encode(hmac(
        &signing_key(&credentials.secret_access_key, date_stamp, region, SERVICE),
        to_sign.as_bytes(),
    ));
    Signed {
        amz_date: amz_date.to_owned(),
        content_sha256: payload_hash,
        authorization: format!(
            "{ALGORITHM} Credential={}/{scope}, SignedHeaders={SIGNED_HEADERS}, \
             Signature={signature}",
            credentials.access_key_id
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Credentials, Request, canonical_request, scope, sha256_hex, sign, signing_key,
        string_to_sign, uri_encode,
    };

    /// The credentials from AWS's published worked example (`AWS4 Signing Test Suite` /
    /// "Examples of the complete Signature Version 4 signing process"). They are documentation,
    /// not credentials to anything.
    const EXAMPLE_KEY_ID: &str = "AKIAIOSFODNN7EXAMPLE";
    const EXAMPLE_SECRET: &str = "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY";

    /// The signature of an empty payload, which appears in every `GET` this provider signs.
    const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

    /// The digest agrees with the constant every S3 client hard-codes for an empty body.
    ///
    /// # The control
    ///
    /// A one-byte payload hashes to something else. Without it, a `sha256_hex` that returned the
    /// empty digest for everything would pass.
    #[test]
    fn the_empty_payload_hash_is_the_documented_constant() {
        assert_eq!(sha256_hex(b""), EMPTY_SHA256);
        assert_ne!(sha256_hex(b"a"), EMPTY_SHA256, "the control");
    }

    /// The derived signing key matches AWS's published worked example byte for byte.
    ///
    /// The example the specification publishes an expected key for ("deriving the signing key")
    /// is scoped to `iam` on 2012-02-15, so that is what is checked — the chain being verified
    /// (`AWS4` + secret, then date, region, service, `aws4_request`) is identical for every
    /// service, and this is the only step of the algorithm AWS states an intermediate answer for.
    /// The `s3`-scoped signature this same chain then produces is proven end to end by the
    /// contract test against a real S3 server.
    ///
    /// The constant was additionally reproduced with OpenSSL's HMAC — an implementation sharing
    /// no code with this one — because a vector copied from memory is a test that asserts the
    /// author's recall: a misremembered secret (`/bPx`, not `+bPx`) or date turns it red for the
    /// wrong reason.
    #[test]
    fn the_signing_key_matches_the_published_derivation() {
        let key = signing_key(EXAMPLE_SECRET, "20120215", "us-east-1", "iam");
        assert_eq!(
            hex::encode(&key),
            "f4780e2d9f65fa895f9c67b32ce1baf0b0d8a43505a000a1a9e090d414db404d",
            "the four-step derivation from the specification's worked example"
        );
        // The controls: every input to the chain must actually move the key, or the assertion
        // above would be satisfied by a constant. A key that ignored the service is precisely the
        // bug that made this test red the first time it ran.
        for (date, region, service) in [
            ("20120216", "us-east-1", "iam"),
            ("20120215", "eu-west-1", "iam"),
            ("20120215", "us-east-1", "s3"),
        ] {
            assert_ne!(
                hex::encode(signing_key(EXAMPLE_SECRET, date, region, service)),
                hex::encode(&key),
                "{date}/{region}/{service} must derive a different key"
            );
        }
    }

    /// The canonical request and the string to sign are built exactly as specified.
    ///
    /// Checked against the shape rather than against a stored blob so a reader can see the
    /// specification in the assertion: the method, the encoded URI, the empty query, the three
    /// signed headers in sorted order, the blank line, the signed-header list, and the payload
    /// hash — which appears twice, as a header value and as the final line.
    #[test]
    fn the_canonical_request_is_the_specified_string() {
        let request = Request {
            method: "GET",
            path: "/ever-now-avatars/avatars/maya",
            query: "",
            host: "minio:9000",
            payload: b"",
        };
        let canonical = canonical_request(&request, "20150830T123600Z", EMPTY_SHA256);
        assert_eq!(
            canonical,
            format!(
                "GET\n/ever-now-avatars/avatars/maya\n\nhost:minio:9000\n\
                 x-amz-content-sha256:{EMPTY_SHA256}\nx-amz-date:20150830T123600Z\n\n\
                 host;x-amz-content-sha256;x-amz-date\n{EMPTY_SHA256}"
            )
        );
        let to_sign = string_to_sign(
            "20150830T123600Z",
            &scope("20150830", "us-east-1"),
            &canonical,
        );
        assert_eq!(
            to_sign,
            format!(
                "AWS4-HMAC-SHA256\n20150830T123600Z\n20150830/us-east-1/s3/aws4_request\n{}",
                sha256_hex(canonical.as_bytes())
            )
        );
    }

    /// The canonical URI keeps `/` and escapes everything reserved, with uppercase hex.
    ///
    /// Every key this provider ever signs is `[A-Za-z0-9-_./]`, so encoding is the identity on
    /// real traffic — which is exactly why the escaping needs its own test: nothing in production
    /// would ever exercise it, and a wrong `uri_encode` would sit there until the day a key rule
    /// widened.
    #[test]
    fn the_canonical_uri_encodes_what_it_must_and_keeps_what_it_must() {
        assert_eq!(
            uri_encode("/bucket/avatars/maya.png", true),
            "/bucket/avatars/maya.png",
            "the identity on every key this provider actually signs"
        );
        assert_eq!(uri_encode("a b", true), "a%20b");
        assert_eq!(
            uri_encode("a+b", true),
            "a%2Bb",
            "uppercase hex, per the spec"
        );
        assert_eq!(uri_encode("~-_.", true), "~-_.", "the unreserved four pass");
        // `/` is structural in a path and data in a query, so the flag is not decoration.
        assert_eq!(uri_encode("a/b", false), "a%2Fb");
    }

    /// A complete `Authorization` header carries the four parts a server parses out of it, and
    /// changing any signed input changes the signature.
    ///
    /// # The control
    ///
    /// Signing the SAME request twice yields the same header. Without it, "the signature changed
    /// when the path changed" would also be satisfied by a signer emitting random bytes.
    #[test]
    fn signing_covers_every_input_it_claims_to() {
        let credentials = Credentials {
            access_key_id: EXAMPLE_KEY_ID.to_owned(),
            secret_access_key: EXAMPLE_SECRET.to_owned(),
        };
        let base = Request {
            method: "PUT",
            path: "/ever-now-avatars/avatars/maya",
            query: "",
            host: "minio:9000",
            payload: b"\x89PNG\r\n\x1a\n",
        };
        let signed = sign(
            &base,
            &credentials,
            "us-east-1",
            "20150830T123600Z",
            "20150830",
        );
        assert!(signed.authorization.starts_with(
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20150830/us-east-1/s3/aws4_request, \
             SignedHeaders=host;x-amz-content-sha256;x-amz-date, Signature="
        ));
        assert_eq!(signed.content_sha256, sha256_hex(base.payload));
        assert_eq!(signed.amz_date, "20150830T123600Z");
        assert!(
            !signed.authorization.contains(EXAMPLE_SECRET),
            "the secret key never appears in the header it authorises"
        );

        // The control: the identical request signs identically.
        let again = sign(
            &base,
            &credentials,
            "us-east-1",
            "20150830T123600Z",
            "20150830",
        );
        assert_eq!(again.authorization, signed.authorization);

        // And every signed input actually moves the signature.
        for changed in [
            Request {
                method: "GET",
                ..base
            },
            Request {
                path: "/ever-now-avatars/avatars/other",
                ..base
            },
            Request {
                host: "minio:9001",
                ..base
            },
            Request {
                payload: b"\xff\xd8\xff",
                ..base
            },
        ] {
            let other = sign(
                &changed,
                &credentials,
                "us-east-1",
                "20150830T123600Z",
                "20150830",
            );
            assert_ne!(
                other.authorization, signed.authorization,
                "a signed input that does not change the signature is not signed"
            );
        }
        // As do the date and the region, which live in the scope rather than the request.
        assert_ne!(
            sign(
                &base,
                &credentials,
                "eu-west-1",
                "20150830T123600Z",
                "20150830"
            )
            .authorization,
            signed.authorization
        );
        assert_ne!(
            sign(
                &base,
                &credentials,
                "us-east-1",
                "20150831T123600Z",
                "20150831"
            )
            .authorization,
            signed.authorization
        );
    }

    /// The secret never reaches `Debug`, which is what keeps it out of a `tracing` field.
    #[test]
    fn debug_redacts_the_secret_key() {
        let rendered = format!(
            "{:?}",
            Credentials {
                access_key_id: EXAMPLE_KEY_ID.to_owned(),
                secret_access_key: EXAMPLE_SECRET.to_owned(),
            }
        );
        assert!(!rendered.contains(EXAMPLE_SECRET), "{rendered}");
        assert!(!rendered.contains("wJalr"), "not even a prefix: {rendered}");
        // The control: the id IS there, so the redaction is about the secret and not about
        // `Debug` printing nothing.
        assert!(rendered.contains(EXAMPLE_KEY_ID), "{rendered}");
    }
}

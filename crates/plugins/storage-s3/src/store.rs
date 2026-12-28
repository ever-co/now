// SPDX-License-Identifier: Apache-2.0
//! The S3 provider — `PUT` and `GET` on single objects, signed with `SigV4`.
//!
//! # The same semantics as the filesystem provider, deliberately
//!
//! `ever-now-plugin-storage-fs` is the reference implementation and this crate was, in its own
//! words, "written against these tests". So the observable behaviour is matched rather than
//! reinvented:
//!
//! - the policy runs **before** anything is sent, so a refused upload makes no request at all;
//! - the kind travels with the object in a **`.kind` sidecar** under the same derived name the
//!   filesystem provider uses, so the two stores lay a bucket out identically and an operator can
//!   copy a directory into a bucket and have it read back;
//! - `get` prefers the sidecar and falls back to sniffing the bytes, so an object written before
//!   the sidecar existed still reads;
//! - a missing object is [`StoreError::NotFound`], an absence, and never an error the store logs.
//!
//! # What replaces the temp-file-and-rename
//!
//! The filesystem provider writes `x.part` and renames it over `x`, because a reader arriving
//! mid-write must not see half an image. S3 has no partial object to see: a `PUT` is atomic, and
//! the object either exists at its previous value or at the new one. What the rename ALSO bought
//! was ordering — the sidecar is written before the object becomes visible — and that ordering is
//! kept here explicitly: the `.kind` object is `PUT` first, then the bytes. A reader who arrives
//! between the two finds the old picture (or none), never a new picture whose kind is unknown.
//!
//! # Why the whole body is buffered
//!
//! Streaming would be the right answer for a large object. The only caller is the avatar route,
//! whose policy caps a body at 512 KB and whose bytes are already fully in memory when `put` is
//! called — axum enforced that cap before the handler was entered. Buffering something already
//! buffered costs nothing, and a streaming `PUT` would need a chunked payload signature, which is
//! a second signing algorithm to get right for no caller.

use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use ever_now_storage_api::{
    MediaKind, MediaPolicy, ObjectKey, ObjectStore, StoreError, StoredObject,
};
use http_body_util::{BodyExt, Full};
use hyper::header::{CONTENT_TYPE, HOST};
use hyper_rustls::HttpsConnector;
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use time::OffsetDateTime;
use time::macros::format_description;

use crate::config::S3Config;
use crate::sigv4::{self, Credentials};

/// How long one object request may take before it is called a failure.
///
/// Generous against a healthy `MinIO` (an avatar-sized object answers in milliseconds on a cluster
/// network) because the only thing this distinguishes is "slow" from "never", and it bounds how
/// long an avatar upload can hold an HTTP handler.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// The most of a provider's error body that reaches a [`StoreError::Upstream`] string.
///
/// S3 errors are a few lines of XML; a proxy's HTML error page is not, and this string can end up
/// in an HTTP response. Bounded so a misconfigured ingress cannot turn a 503 body into a page.
const ERROR_EXCERPT: usize = 300;

/// The suffix the recorded kind is stored under, matching the filesystem provider's sidecar.
const KIND_SUFFIX: &str = "kind";

/// The sidecar's name for an object key.
///
/// Replicates `std::path::Path::with_extension("kind")` on the key's FINAL segment, because that
/// is what the filesystem provider does and the two must agree: `avatars/maya.bin` →
/// `avatars/maya.kind`, `avatars/maya` → `avatars/maya.kind`, and a leading dot is a name rather
/// than an extension, so `avatars/.bin` → `avatars/.bin.kind`.
///
/// Matching an implementation detail of the other provider is a deliberate choice, not an
/// accident: it means a self-hosted deployment can `aws s3 sync` its `EVER_NOW_STORAGE_DIR` into a
/// bucket, switch providers, and have every picture still read back with the right content type.
#[must_use]
pub fn sidecar_key(key: &str) -> String {
    let segment_start = key.rfind('/').map_or(0, |at| at + 1);
    let segment = &key[segment_start..];
    // `rfind` from index 1: a dot at index 0 begins a name, not an extension.
    match segment.get(1..).and_then(|rest| rest.rfind('.')) {
        Some(at) => format!("{}.{KIND_SUFFIX}", &key[..segment_start + 1 + at]),
        None => format!("{key}.{KIND_SUFFIX}"),
    }
}

/// A store backed by one S3-compatible bucket.
pub struct S3Store {
    client: Client<HttpsConnector<HttpConnector>, Full<Bytes>>,
    config: S3Config,
    credentials: Credentials,
}

impl core::fmt::Debug for S3Store {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        // `S3Config` holds no secret and `Credentials` redacts its own, so both are safe to
        // print. The HTTP client is omitted rather than rendered: it is a connection pool, it
        // says nothing an operator wants, and `finish_non_exhaustive` says so honestly.
        f.debug_struct("S3Store")
            .field("config", &self.config)
            .field("credentials", &self.credentials)
            .finish_non_exhaustive()
    }
}

impl S3Store {
    /// Builds the store, resolving both credentials through `resolve_secret` — the variables'
    /// NAMES go in, the values come out, and the values go nowhere but the signer.
    ///
    /// Injectable so tests can supply credentials without touching the process environment
    /// (mutating it is `unsafe` in edition 2024, and this workspace forbids unsafe code).
    ///
    /// # Errors
    /// [`StoreError::Rejected`] naming the **variable** — never a value — when either credential
    /// is unset or blank, or [`StoreError::Upstream`] when the TLS stack cannot be built.
    pub fn from_parts(
        config: S3Config,
        resolve_secret: impl Fn(&str) -> Option<String>,
    ) -> Result<Self, StoreError> {
        let resolve = |name: &str| {
            resolve_secret(name)
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
                .ok_or_else(|| {
                    StoreError::Rejected(format!(
                        "{} is set, so this deployment stores pictures in S3 — but environment \
                         variable `{name}` is not set. Refusing to start an API that would accept \
                         an upload and drop it.",
                        crate::config::BUCKET_ENV
                    ))
                })
        };
        let credentials = Credentials {
            access_key_id: resolve(&config.access_key_id_env)?,
            secret_access_key: resolve(&config.secret_access_key_env)?,
        };
        let tls = hyper_rustls::HttpsConnectorBuilder::new()
            .with_provider_and_webpki_roots(rustls::crypto::ring::default_provider())
            .map_err(|error| StoreError::Upstream(format!("tls: {error}")))?;
        // Plain HTTP is reachable only through an endpoint that says so, which is how the
        // in-cluster MinIO (`http://minio.example.svc:9000`, a hop that never leaves the
        // cluster network) is spoken to without making clear text possible by default.
        let connector = if config.endpoint.starts_with("http://") {
            tls.https_or_http().enable_http1().build()
        } else {
            tls.https_only().enable_http1().build()
        };
        Ok(Self {
            client: Client::builder(TokioExecutor::new()).build(connector),
            config,
            credentials,
        })
    }

    /// Builds the store from the process environment — the production path.
    ///
    /// # Errors
    /// As [`S3Store::from_parts`].
    pub fn from_env(config: S3Config) -> Result<Self, StoreError> {
        Self::from_parts(config, |name| std::env::var(name).ok())
    }

    /// The bucket this store writes to. For an operator and for tests, never for a response.
    #[must_use]
    pub fn bucket(&self) -> &str {
        &self.config.bucket
    }

    /// Sends one signed request and returns its status and body.
    ///
    /// The timestamp for the signature is taken ONCE here and both formats derive from it, so the
    /// `x-amz-date` header and the credential scope's date cannot disagree — a mismatch that only
    /// appears in the second either side of midnight UTC and reads as `SignatureDoesNotMatch`.
    async fn send(
        &self,
        method: &str,
        key: &str,
        payload: &[u8],
        content_type: Option<&str>,
    ) -> Result<(u16, Vec<u8>), StoreError> {
        let now = OffsetDateTime::now_utc();
        let amz_date = now
            .format(format_description!(
                "[year][month][day]T[hour][minute][second]Z"
            ))
            .map_err(|error| StoreError::Upstream(format!("cannot format a timestamp: {error}")))?;
        let date_stamp = now
            .format(format_description!("[year][month][day]"))
            .map_err(|error| StoreError::Upstream(format!("cannot format a timestamp: {error}")))?;

        let host = self.config.host();
        let path = self.config.request_path(key);
        let signed = sigv4::sign(
            &sigv4::Request {
                method,
                path: &path,
                query: "",
                host: &host,
                payload,
            },
            &self.credentials,
            &self.config.region,
            &amz_date,
            &date_stamp,
        );

        let mut builder = hyper::Request::builder()
            .method(method)
            .uri(self.config.url(key))
            // Set explicitly rather than left to the client: `host` is SIGNED, so the header the
            // server verifies against must be the exact string that went into the signature.
            .header(HOST, &host)
            .header("x-amz-date", &signed.amz_date)
            .header("x-amz-content-sha256", &signed.content_sha256)
            .header(hyper::header::AUTHORIZATION, &signed.authorization)
            .header(
                hyper::header::USER_AGENT,
                concat!("ever-now-plugin-storage-s3/", env!("CARGO_PKG_VERSION")),
            );
        if let Some(content_type) = content_type {
            builder = builder.header(CONTENT_TYPE, content_type);
        }
        let request = builder
            .body(Full::new(Bytes::copy_from_slice(payload)))
            .map_err(|error| StoreError::Upstream(format!("cannot build request: {error}")))?;

        let response = tokio::time::timeout(REQUEST_TIMEOUT, self.client.request(request))
            .await
            .map_err(|_| {
                StoreError::Upstream(format!(
                    "the object store did not answer within {REQUEST_TIMEOUT:?}"
                ))
            })?
            // Deliberately not the URL: this string reaches an HTTP response, and a bucket name
            // and an internal service address are not things to hand a stranger who uploaded a
            // file. The same reasoning the filesystem provider applies to a path.
            .map_err(|error| StoreError::Upstream(format!("unreachable: {error}")))?;
        let status = response.status().as_u16();
        let body = response
            .into_body()
            .collect()
            .await
            .map_err(|error| StoreError::Upstream(format!("response cut short: {error}")))?
            .to_bytes()
            .to_vec();
        Ok((status, body))
    }

    /// Reads one object, distinguishing "not there" from "could not ask".
    async fn get_bytes(&self, key: &str) -> Result<Option<Vec<u8>>, StoreError> {
        let (status, body) = self.send("GET", key, b"", None).await?;
        match status {
            200..=299 => Ok(Some(body)),
            // 404 is the object's absence; 403 is a bucket that will not say whether it exists,
            // which is what a correctly locked-down bucket answers for a key that is not there.
            // Both are "no such object" to a caller, and neither is a failure worth logging.
            403 | 404 => Ok(None),
            other => Err(upstream(other, &body)),
        }
    }

    /// Writes one object.
    async fn put_bytes(
        &self,
        key: &str,
        bytes: &[u8],
        content_type: &str,
    ) -> Result<(), StoreError> {
        let (status, body) = self.send("PUT", key, bytes, Some(content_type)).await?;
        if (200..=299).contains(&status) {
            return Ok(());
        }
        Err(upstream(status, &body))
    }
}

/// A provider failure, as a caller may see it: a status and a bounded excerpt, never a URL.
fn upstream(status: u16, body: &[u8]) -> StoreError {
    let excerpt: String = String::from_utf8_lossy(body)
        .chars()
        .take(ERROR_EXCERPT)
        .collect();
    let excerpt = excerpt.trim();
    if excerpt.is_empty() {
        StoreError::Upstream(format!("the object store answered {status}"))
    } else {
        StoreError::Upstream(format!("the object store answered {status}: {excerpt}"))
    }
}

/// The recorded kind, as the sidecar spells it. The inverse of [`MediaKind::extension`].
fn kind_from_sidecar(recorded: &str) -> Option<MediaKind> {
    match recorded.trim() {
        "png" => Some(MediaKind::Png),
        "jpg" => Some(MediaKind::Jpeg),
        "webp" => Some(MediaKind::Webp),
        _ => None,
    }
}

#[async_trait]
impl ObjectStore for S3Store {
    async fn put(
        &self,
        key: &ObjectKey,
        bytes: &[u8],
        policy: &MediaPolicy,
    ) -> Result<MediaKind, StoreError> {
        // The policy runs FIRST, before a request is made. A refusal that had already sent the
        // object would leave the very thing the refusal was about sitting in the bucket, publicly
        // addressable for as long as it took somebody to notice.
        let kind = policy.check(bytes)?;

        let key = key.as_str();
        // The sidecar first, then the bytes — the ordering the filesystem provider's
        // temp-then-rename buys. A reader between the two sees the previous picture, never a new
        // one whose kind is unknown.
        self.put_bytes(&sidecar_key(key), kind.extension().as_bytes(), "text/plain")
            .await?;
        // The content type is a CONSTANT from the sniffed kind, never a string an uploader chose.
        // It is stored on the object so anything reading the bucket directly — a CDN, an
        // operator, a future signed-URL path — serves what the bytes actually are.
        self.put_bytes(key, bytes, kind.content_type()).await?;
        Ok(kind)
    }

    async fn get(&self, key: &ObjectKey) -> Result<StoredObject, StoreError> {
        let key = key.as_str();
        let Some(bytes) = self.get_bytes(key).await? else {
            return Err(StoreError::NotFound);
        };
        // The sidecar is the recorded answer; sniffing the bytes again is the fallback for an
        // object written before the sidecar existed, or copied in from elsewhere. Both agree by
        // construction — the sidecar was written from the sniff.
        let recorded = self
            .get_bytes(&sidecar_key(key))
            .await
            .ok()
            .flatten()
            .and_then(|raw| String::from_utf8(raw).ok())
            .and_then(|raw| kind_from_sidecar(&raw));
        let kind = recorded
            .or_else(|| MediaKind::sniff(&bytes))
            .ok_or_else(|| {
                StoreError::Upstream("a stored object is not a recognised image".to_owned())
            })?;
        Ok(StoredObject { kind, bytes })
    }
}

#[cfg(test)]
mod tests {
    use super::{kind_from_sidecar, sidecar_key, upstream};
    use ever_now_storage_api::{MediaKind, StoreError};

    /// The sidecar name matches `Path::with_extension("kind")` on the final segment, which is what
    /// the filesystem provider produces.
    ///
    /// The cases are exactly the ones where a naive "append `.kind`" or a naive "cut at the first
    /// dot" diverges from the other provider — and a divergence here is a bucket whose objects
    /// read back with no recorded kind.
    #[test]
    fn the_sidecar_name_matches_the_filesystem_provider() {
        for (key, expected) in [
            ("avatars/maya.bin", "avatars/maya.kind"),
            ("avatars/maya", "avatars/maya.kind"),
            ("avatars/maya.tar.gz", "avatars/maya.tar.kind"),
            // A leading dot begins a name, not an extension — `Path` says so, so this does too.
            ("avatars/.bin", "avatars/.bin.kind"),
            ("maya", "maya.kind"),
            // A dot in a DIRECTORY segment is not the final segment's extension.
            ("av.atars/maya", "av.atars/maya.kind"),
        ] {
            assert_eq!(sidecar_key(key), expected, "for `{key}`");
            // The property that matters independently of the exact spelling: a sidecar is never
            // the object's own key, or a put would overwrite the picture with the word "png".
            assert_ne!(sidecar_key(key), key);
        }
    }

    /// `Path::with_extension` is the specification this mirrors, so the mirror is checked against
    /// it rather than against a second hand-written list.
    ///
    /// # The control
    ///
    /// A deliberately wrong derivation ("always append") disagrees with `Path` on the very first
    /// key that has an extension — so this test can fail, which a same-list-compared-to-itself
    /// test could not.
    #[test]
    fn the_sidecar_name_agrees_with_std_path() {
        for key in [
            "avatars/maya.bin",
            "avatars/maya",
            "avatars/maya.tar.gz",
            "maya.png",
            "a/b/c.jpeg",
        ] {
            let via_path = std::path::Path::new(key)
                .with_extension("kind")
                .to_string_lossy()
                .replace('\\', "/");
            assert_eq!(sidecar_key(key), via_path, "for `{key}`");
        }
        // The control.
        let naive = format!("{}.{}", "avatars/maya.bin", "kind");
        assert_ne!(
            naive,
            std::path::Path::new("avatars/maya.bin")
                .with_extension("kind")
                .to_string_lossy()
                .replace('\\', "/"),
            "the naive derivation must actually differ, or the test above proves nothing"
        );
    }

    /// The sidecar round-trips every kind the contract has.
    #[test]
    fn every_kind_survives_the_sidecar() {
        for kind in [MediaKind::Png, MediaKind::Jpeg, MediaKind::Webp] {
            assert_eq!(kind_from_sidecar(kind.extension()), Some(kind));
        }
        // Trailing whitespace is tolerated, since the sidecar is a text object an operator may
        // have touched. Anything else is not a kind, and falls back to sniffing.
        assert_eq!(kind_from_sidecar(" png\n"), Some(MediaKind::Png));
        assert_eq!(kind_from_sidecar("jpeg"), None, "the extension is `jpg`");
        assert_eq!(kind_from_sidecar(""), None);
    }

    /// An upstream failure carries the status and a bounded excerpt, and never a URL or a bucket.
    #[test]
    fn an_upstream_error_is_bounded_and_names_no_location() {
        let long = "x".repeat(10_000);
        let StoreError::Upstream(message) = upstream(500, long.as_bytes()) else {
            panic!("a non-2xx is an upstream failure");
        };
        assert!(message.contains("500"), "{message}");
        assert!(message.len() < 400, "bounded, was {} chars", message.len());
        // An empty body still produces a sentence rather than a dangling colon.
        let StoreError::Upstream(empty) = upstream(503, b"") else {
            panic!("a non-2xx is an upstream failure");
        };
        assert!(!empty.ends_with(": "), "{empty}");
        assert!(empty.contains("503"), "{empty}");
    }
}

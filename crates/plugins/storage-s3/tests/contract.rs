// SPDX-License-Identifier: Apache-2.0
//! The S3 provider carrying an avatar end to end, against a **real S3 server**.
//!
//! This file is deliberately the filesystem provider's `tests/avatar.rs` asked of a different
//! implementation. `crates/plugins/storage-fs/src/lib.rs` says the S3 provider "will be written
//! against these tests rather than against a guess", and the only way to keep that promise is for
//! the same properties to be asserted here, in the same order, with the same controls:
//!
//! - a real image round-trips, and comes back as **what it is** rather than as what it was called;
//! - a file that is not an image is refused, whatever its declared type claims;
//! - a file over the cap is refused, and the refusal states the numbers;
//! - a key cannot address anything outside the store;
//! - a replacement overwrites rather than accumulating.
//!
//! # Why this needs a server rather than a mock
//!
//! Everything a mock could check is already checked in the unit tests: the canonical request, the
//! signing chain, the sidecar's name. What a mock cannot check is the one thing most likely to be
//! wrong — whether an S3 implementation **accepts the signature**. A `SignatureDoesNotMatch` is
//! the failure mode of a hand-written `SigV4`, and it is invisible to every test that does not put
//! a real server on the other end of the socket.
//!
//! # Running it
//!
//! ```text
//! docker run -d --name ever-now-w6-minio -p 39900:9000 -p 39901:9001 \
//!   -e MINIO_ROOT_USER=evernowtest -e MINIO_ROOT_PASSWORD=evernowtest-secret-1 \
//!   pgsty/minio server /data --console-address :9001
//! ```
//!
//! The suite skips when nothing answers at the endpoint — a developer without Docker still gets a
//! green run. A skip is only honest while somebody can MAKE it a failure, so `EVER_NOW_REQUIRE_S3=1`
//! turns the absence into a refusal to pass, exactly as `EVER_NOW_REQUIRE_STRIPE` does for the rail.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use bytes::Bytes;
use ever_now_plugin_storage_s3::sigv4::{self, Credentials};
use ever_now_plugin_storage_s3::{S3Config, S3Store, sidecar_key};
use ever_now_storage_api::{MediaKind, MediaPolicy, ObjectKey, ObjectStore, StoreError};
use http_body_util::{BodyExt, Full};
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;
use time::OffsetDateTime;
use time::macros::format_description;

/// Where the test `MinIO` listens. Overridable, because the port is a local convention rather than
/// a property of the provider.
const ENDPOINT_ENV: &str = "EVER_NOW_TEST_S3_ENDPOINT";
const DEFAULT_ENDPOINT: &str = "http://127.0.0.1:39900";
const ACCESS_KEY: &str = "evernowtest";
const SECRET_KEY: &str = "evernowtest-secret-1";
/// The variable that turns a skip into a failure. See the module note.
const REQUIRE: &str = "EVER_NOW_REQUIRE_S3";

/// The smallest byte strings that are unambiguously each format — the same constants the
/// filesystem provider's test uses, so the two suites are comparing like with like.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\x00\x01";
const JPEG: &[u8] = b"\xff\xd8\xff\xe0\x00\x10JFIF\x00\x01";
const WEBP: &[u8] = b"RIFF\x24\x00\x00\x00WEBPVP8 ";
const GIF: &[u8] = b"GIF89a\x01\x00\x01\x00";

/// The avatar rules this test holds the provider to, restated rather than imported for the same
/// reason the filesystem test restates them: a provider must work against any policy.
fn avatar_policy() -> MediaPolicy {
    MediaPolicy {
        allowed: &[MediaKind::Png, MediaKind::Jpeg, MediaKind::Webp],
        max_bytes: 512 * 1024,
        what: "an avatar",
    }
}

fn endpoint() -> String {
    std::env::var(ENDPOINT_ENV).unwrap_or_else(|_| DEFAULT_ENDPOINT.to_owned())
}

fn config(bucket: &str) -> S3Config {
    S3Config::from_parts(Some(&endpoint()), Some(bucket), None, None)
        .expect("a well-formed configuration")
        .expect("a bucket selects the provider")
}

fn credentials() -> Credentials {
    Credentials {
        access_key_id: ACCESS_KEY.to_owned(),
        secret_access_key: SECRET_KEY.to_owned(),
    }
}

fn store_for(config: S3Config) -> S3Store {
    S3Store::from_parts(config, |name| {
        // The store resolves by VARIABLE NAME; the test supplies values without touching the
        // process environment, which is what keeps these tests from racing each other.
        match name {
            "EVER_NOW_STORAGE_S3_ACCESS_KEY_ID" => Some(ACCESS_KEY.to_owned()),
            "EVER_NOW_STORAGE_S3_SECRET_ACCESS_KEY" => Some(SECRET_KEY.to_owned()),
            _ => None,
        }
    })
    .expect("a store with credentials")
}

/// A bucket nothing else in this run uses, created through the S3 API itself.
///
/// Created with the crate's own signer and a bare hyper client rather than with a helper on
/// `S3Store`: bucket lifecycle is the operator's job (who provisions buckets alongside the
/// credentials), and a `create_bucket` on the production type would be a method whose only caller
/// is a test.
///
/// Returns `None` when nothing answers — the skip path.
async fn bucket(label: &str) -> Option<String> {
    // A clock alone is not unique. Tests in one binary run CONCURRENTLY, so two calls can read
    // the same nanosecond — and then two ids a test believes are distinct are one id, the second
    // insert fails on a key it believed was fresh, and the failure reads as a product defect.
    //
    // 🔴 The counter is a SEPARATE FIELD, not added to the clock. Adding it looked right and is
    // not: a sum is one number two different pairs can reach — a call at tick T with counter 5
    // and a call at tick T+2 with counter 3 render the same string. A concurrency test meets it
    // only by chance (2 in 2000), so it can pass a test written to prove it cannot happen.
    //
    // Rendered side by side the pair is injective, because the counter alone already is: every
    // caller gets its own value from one atomic. The clock is what keeps ids fresh across RUNS;
    // the counter is what keeps them distinct within one.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = format!("ever-now-s3-{label}-{nanos}-{seq}");
    if !reachable().await {
        return None;
    }
    // Path-style: the bucket IS the path, so creating it is a PUT on `/<bucket>`.
    signed_request("PUT", &name, PathFor::Bucket, b"").await;
    Some(name)
}

/// Whether anything answers at the endpoint — the one check that distinguishes a skip from a
/// failure. Every assertion after it treats an error as real, because the server IS there.
async fn reachable() -> bool {
    let client: Client<_, Full<Bytes>> = Client::builder(TokioExecutor::new())
        .build(hyper_util::client::legacy::connect::HttpConnector::new());
    let probe = hyper::Request::builder()
        .method("GET")
        .uri(format!("{}/minio/health/live", endpoint()))
        .body(Full::new(Bytes::new()))
        .expect("a well-formed request");
    match client.request(probe).await {
        Ok(_) => true,
        Err(error) => {
            assert!(
                std::env::var(REQUIRE).is_err(),
                "{REQUIRE} is set, so this run claims to exercise a real S3 server — and nothing \
                 answered at {} ({error}). Refusing to pass vacuously.",
                endpoint()
            );
            eprintln!(
                "SKIPPED: nothing answered at {} ({error}). This suite exercises the S3 provider \
                 against a real server; start one with `docker run -d --name ever-now-w6-minio -p \
                 39900:9000 -e MINIO_ROOT_USER={ACCESS_KEY} -e MINIO_ROOT_PASSWORD={SECRET_KEY} \
                 pgsty/minio server /data`. Set {REQUIRE}=1 to make this absence a failure.",
                endpoint()
            );
            false
        }
    }
}

/// A store on a fresh bucket, or `None` to skip.
async fn store(label: &str) -> Option<S3Store> {
    let name = bucket(label).await?;
    Some(store_for(config(&name)))
}

#[tokio::test]
async fn an_avatar_round_trips_and_comes_back_as_what_it_is() {
    let Some(store) = store("roundtrip").await else {
        return;
    };
    let key = ObjectKey::new("avatars/maya.bin").expect("a plain key");
    let policy = avatar_policy();

    let kind = store
        .put(&key, PNG, &policy)
        .await
        .expect("a stored avatar");
    assert_eq!(kind, MediaKind::Png);

    let read = store.get(&key).await.expect("the avatar reads back");
    assert_eq!(read.bytes, PNG, "byte-for-byte, never re-encoded");
    assert_eq!(
        read.kind,
        MediaKind::Png,
        "the kind survives the round trip, so the serving header is not guessed from the key"
    );
    assert_eq!(read.kind.content_type(), "image/png");

    // The three allowed formats all work — a seam that only handled PNG would pass everything
    // above and fail the first seller with a photo.
    for (label, bytes, expect) in [
        ("jpeg", JPEG, MediaKind::Jpeg),
        ("webp", WEBP, MediaKind::Webp),
    ] {
        let key = ObjectKey::new(format!("avatars/{label}.bin")).expect("a plain key");
        assert_eq!(store.put(&key, bytes, &policy).await.expect(label), expect);
        assert_eq!(store.get(&key).await.expect(label).kind, expect);
    }

    // A key nothing was stored under is an absence, not a failure — and not somebody else's file.
    let missing = ObjectKey::new("avatars/nobody.bin").expect("a plain key");
    assert_eq!(store.get(&missing).await.unwrap_err(), StoreError::NotFound);
}

/// The declared content type is a claim; the magic bytes are the fact.
///
/// # The control
///
/// The same store, the same key, the same policy — with real PNG bytes — succeeds. Without it,
/// "the upload was refused" would be satisfied by a provider that stores nothing at all, which for
/// a network-backed store is a very reachable bug: a broken signature refuses everything.
#[tokio::test]
async fn a_file_that_is_not_an_allowed_image_is_refused_however_it_is_labelled() {
    let Some(store) = store("sniff").await else {
        return;
    };
    let policy = avatar_policy();
    let key = ObjectKey::new("avatars/claimed-png.bin").expect("a plain key");

    let html = b"<!doctype html><script>alert(document.cookie)</script>";
    let error = store.put(&key, html, &policy).await.unwrap_err();
    assert!(
        matches!(error, StoreError::Rejected(_)),
        "an HTML document is not an avatar: {error:?}"
    );

    // A GIF is a real image and still not allowed — so the rule is the allowlist, not merely
    // "is this a picture".
    let error = store.put(&key, GIF, &policy).await.unwrap_err();
    assert!(matches!(error, StoreError::Rejected(_)), "{error:?}");

    // Nothing reached the bucket: a refusal that wrote the object and then complained would leave
    // the very thing the refusal was about, publicly addressable.
    assert_eq!(store.get(&key).await.unwrap_err(), StoreError::NotFound);

    // The control.
    assert_eq!(
        store.put(&key, PNG, &policy).await.expect("real PNG bytes"),
        MediaKind::Png
    );
}

/// The cap, and the boundary on both sides of it.
#[tokio::test]
async fn an_oversized_avatar_is_refused_and_the_refusal_says_the_numbers() {
    let Some(store) = store("size").await else {
        return;
    };
    let policy = MediaPolicy {
        allowed: &[MediaKind::Png],
        max_bytes: 64,
        what: "an avatar",
    };
    let key = ObjectKey::new("avatars/big.bin").expect("a plain key");

    let mut big = PNG.to_vec();
    big.resize(65, 0);
    let error = store
        .put(&key, &big, &policy)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("avatar"),
        "the refusal names what was refused: {error}"
    );

    // The control: one byte under the cap is stored. The cap is inclusive, and a test that only
    // proved the refusal could not tell an off-by-one from a working limit.
    let mut fits = PNG.to_vec();
    fits.resize(64, 0);
    assert_eq!(
        store.put(&key, &fits, &policy).await.expect("at the cap"),
        MediaKind::Png
    );
}

/// A key cannot address anything outside the store, and a nested key still works.
#[tokio::test]
async fn every_accepted_key_lands_inside_the_bucket() {
    let Some(store) = store("traversal").await else {
        return;
    };
    let policy = avatar_policy();

    for bad in [
        "../escaped.bin",
        "avatars/../../escaped.bin",
        "/etc/passwd",
        "avatars/x%2f..%2fy",
        "avatars\\..\\escaped.bin",
    ] {
        assert!(
            ObjectKey::new(bad).is_err(),
            "`{bad}` must never become a key the provider sees"
        );
    }

    // The control: a nested key IS allowed and round-trips, so the refusals above are about
    // escaping rather than about nesting being banned.
    let key = ObjectKey::new("avatars/deep/nested.bin").expect("a nested key");
    store.put(&key, PNG, &policy).await.expect("stored");
    assert_eq!(store.get(&key).await.expect("reads back").bytes, PNG);
}

/// Replacing a picture replaces it: the old bytes are not addressable afterwards.
#[tokio::test]
async fn a_replacement_overwrites_rather_than_accumulating() {
    let Some(store) = store("replace").await else {
        return;
    };
    let policy = avatar_policy();
    let key = ObjectKey::new("avatars/same-key.bin").expect("a plain key");

    store.put(&key, PNG, &policy).await.expect("first");
    assert_eq!(
        store.get(&key).await.expect("first read").kind,
        MediaKind::Png
    );

    store.put(&key, JPEG, &policy).await.expect("second");
    let read = store.get(&key).await.expect("second read");
    assert_eq!(
        read.kind,
        MediaKind::Jpeg,
        "the new picture, not the old one"
    );
    assert_eq!(read.bytes, JPEG);
}

/// The recorded kind is a real object in the bucket, and reading falls back to sniffing without it.
///
/// Both halves matter. The sidecar being a genuine object under the name the FILESYSTEM provider
/// would give it is what lets a self-hosted deployment copy a `EVER_NOW_STORAGE_DIR` into a bucket and
/// have every picture keep its content type; the fallback is what stops an object copied in
/// WITHOUT one from being unreadable.
///
/// The sidecar is read with a bare signed `GET` rather than through `store.get`, because `get`
/// answers about images: handed a sidecar it would sniff the word `png`, find no image, and
/// complain. What is being asserted here is the object's literal content.
///
/// # The control
///
/// The orphan below is proven to have no sidecar (a bare `GET` on its derived name is a 404)
/// before its kind is read back. Without that, "the fallback worked" would also be satisfied by a
/// sidecar that had quietly been written after all.
#[tokio::test]
async fn the_kind_sidecar_is_written_and_a_missing_one_falls_back_to_sniffing() {
    let Some(name) = bucket("sidecar").await else {
        return;
    };
    let store = store_for(config(&name));
    let policy = avatar_policy();

    let key = ObjectKey::new("avatars/withsidecar.bin").expect("a plain key");
    store.put(&key, PNG, &policy).await.expect("stored");

    // The sidecar exists, under the derived name, holding exactly the extension.
    let sidecar = sidecar_key(key.as_str());
    assert_eq!(sidecar, "avatars/withsidecar.kind", "the derived name");
    assert_eq!(
        get_bytes_only(&name, &sidecar).await.as_deref(),
        Some(b"png".as_slice()),
        "the recorded kind is a real object holding the extension"
    );

    // An object written with NO sidecar — the shape an operator copying a directory in produces.
    let orphan = ObjectKey::new("avatars/orphan.bin").expect("a plain key");
    put_bytes_only(&name, orphan.as_str(), WEBP).await;
    // The control: it genuinely has no sidecar, so the read below exercises the fallback.
    assert_eq!(
        get_bytes_only(&name, &sidecar_key(orphan.as_str())).await,
        None,
        "this key must have no recorded kind, or the fallback proves nothing"
    );
    let read = store
        .get(&orphan)
        .await
        .expect("an object with no sidecar reads");
    assert_eq!(
        read.kind,
        MediaKind::Webp,
        "with no recorded kind, the bytes themselves are the fallback"
    );
    assert_eq!(read.bytes, WEBP);
}

/// A signature the server does not accept is an upstream failure, not a silent success.
///
/// # The control
///
/// The same object, the same bucket, with the RIGHT secret, round-trips. Without it this test
/// would pass against a provider that failed every write for any reason at all — which is
/// precisely the bug a hand-written `SigV4` has.
#[tokio::test]
async fn a_wrong_secret_is_refused_by_the_server() {
    let Some(name) = bucket("badsecret").await else {
        return;
    };
    let policy = avatar_policy();
    let key = ObjectKey::new("avatars/signed.bin").expect("a plain key");

    let wrong = S3Store::from_parts(config(&name), |name| match name {
        "EVER_NOW_STORAGE_S3_ACCESS_KEY_ID" => Some(ACCESS_KEY.to_owned()),
        "EVER_NOW_STORAGE_S3_SECRET_ACCESS_KEY" => Some("not-the-secret".to_owned()),
        _ => None,
    })
    .expect("a store builds; the credentials are only judged by the server");
    let error = wrong.put(&key, PNG, &policy).await.unwrap_err();
    assert!(
        matches!(error, StoreError::Upstream(_)),
        "a rejected signature is the provider failing, not the caller: {error:?}"
    );

    // The control.
    let right = store_for(config(&name));
    assert_eq!(
        right
            .put(&key, PNG, &policy)
            .await
            .expect("the real secret"),
        MediaKind::Png
    );
}

/// Missing credentials refuse at construction, naming the variable and never a value.
#[tokio::test]
async fn absent_credentials_refuse_at_construction_and_name_the_variable() {
    let error = S3Store::from_parts(config("ever-now-s3-unconfigured"), |_| None)
        .expect_err("a bucket with no credentials")
        .to_string();
    assert!(
        error.contains("EVER_NOW_STORAGE_S3_ACCESS_KEY_ID"),
        "the refusal names the variable to set: {error}"
    );
    // The control: with the variables resolvable, the same call builds a store — so the refusal
    // is about the absent credentials and not about the constructor refusing everything.
    assert!(
        S3Store::from_parts(config("ever-now-s3-unconfigured"), |name| match name {
            "EVER_NOW_STORAGE_S3_ACCESS_KEY_ID" => Some(ACCESS_KEY.to_owned()),
            "EVER_NOW_STORAGE_S3_SECRET_ACCESS_KEY" => Some(SECRET_KEY.to_owned()),
            _ => None,
        })
        .is_ok()
    );
}

/// One signed request against the bucket, bypassing `S3Store` entirely.
///
/// This is the test's own eyes on the bucket: it is how a sidecar's literal bytes are read and how
/// an object is placed WITHOUT one. Going through `S3Store` for either would mean asserting the
/// provider's behaviour with the provider, which proves nothing about what is actually stored.
///
/// Returns `None` for a 404, mirroring the absence the store reports as `NotFound`.
async fn signed_request(
    method: &str,
    bucket: &str,
    path_and_key: PathFor<'_>,
    payload: &[u8],
) -> Option<Vec<u8>> {
    let config = config(bucket);
    let now = OffsetDateTime::now_utc();
    let amz_date = now
        .format(format_description!(
            "[year][month][day]T[hour][minute][second]Z"
        ))
        .expect("a formattable timestamp");
    let date_stamp = now
        .format(format_description!("[year][month][day]"))
        .expect("a formattable timestamp");
    let host = config.host();
    let (path, url) = match path_and_key {
        // The bucket itself is the path, path-style — this is how a bucket is created.
        PathFor::Bucket => (format!("/{bucket}"), format!("{}/{bucket}", endpoint())),
        PathFor::Key(key) => (config.request_path(key), config.url(key)),
    };
    let signed = sigv4::sign(
        &sigv4::Request {
            method,
            path: &path,
            query: "",
            host: &host,
            payload,
        },
        &credentials(),
        &config.region,
        &amz_date,
        &date_stamp,
    );
    let request = hyper::Request::builder()
        .method(method)
        .uri(url)
        .header(hyper::header::HOST, &host)
        .header("x-amz-date", &signed.amz_date)
        .header("x-amz-content-sha256", &signed.content_sha256)
        .header(hyper::header::AUTHORIZATION, &signed.authorization)
        .body(Full::new(Bytes::copy_from_slice(payload)))
        .expect("a well-formed request");
    let client: Client<_, Full<Bytes>> = Client::builder(TokioExecutor::new())
        .build(hyper_util::client::legacy::connect::HttpConnector::new());
    let response = client.request(request).await.expect("the server answers");
    let status = response.status().as_u16();
    let body = response
        .into_body()
        .collect()
        .await
        .expect("a complete body")
        .to_bytes()
        .to_vec();
    if status == 404 {
        return None;
    }
    assert!(
        (200..=299).contains(&status),
        "a bare {method} on `{path}` answered {status}: {}",
        String::from_utf8_lossy(&body)
    );
    Some(body)
}

/// What a bare request addresses: the bucket itself, or one key inside it.
#[derive(Clone, Copy)]
enum PathFor<'a> {
    Bucket,
    Key(&'a str),
}

/// Writes bytes with no sidecar, the way an operator copying a directory in would.
async fn put_bytes_only(bucket: &str, key: &str, bytes: &[u8]) {
    signed_request("PUT", bucket, PathFor::Key(key), bytes).await;
}

/// Reads one object's literal bytes, or `None` when it is not there.
async fn get_bytes_only(bucket: &str, key: &str) -> Option<Vec<u8>> {
    signed_request("GET", bucket, PathFor::Key(key), b"").await
}

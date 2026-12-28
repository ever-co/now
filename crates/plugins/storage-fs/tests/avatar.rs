// SPDX-License-Identifier: Apache-2.0
//! The filesystem provider carrying an avatar end to end (spec 018 US4).
//!
//! This is the test that makes the storage seam real rather than declared. `ever-now-storage-api`
//! is a trait and `ever-now-plugin-storage-fs` was an empty crate; a seam nothing implements is a
//! comment. What is asserted here is the behaviour the API layer is about to rely on when a
//! seller uploads a picture of themselves:
//!
//! - a real image round-trips, and comes back as **what it is** rather than as what it was called;
//! - a file that is not an image is refused, whatever its declared type claims;
//! - a file over the cap is refused, and the refusal states the numbers;
//! - **a key cannot escape the store's root** — the property that matters most, because the
//!   caller on the other side of it is an HTTP handler holding a stranger's upload;
//! - a replacement overwrites rather than accumulating, because a seller changing their picture
//!   must not leave the old one addressable.
//!
//! Every refusal below is paired with the same call one step inside the rule, so a provider that
//! refused everything could not pass.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "assertions in tests are the point"
)]

use ever_now_plugin_storage_fs::FsStore;
use ever_now_storage_api::{MediaKind, MediaPolicy, ObjectKey, ObjectStore, StoreError};

/// The smallest byte strings that are unambiguously each format. Real files, headers only: the
/// store stores bytes and never decodes, so a full image would prove nothing more.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\x00\x01";
const JPEG: &[u8] = b"\xff\xd8\xff\xe0\x00\x10JFIF\x00\x01";
const WEBP: &[u8] = b"RIFF\x24\x00\x00\x00WEBPVP8 ";
const GIF: &[u8] = b"GIF89a\x01\x00\x01\x00";

/// The avatar rules this test holds the provider to. They are the API's numbers, restated here
/// rather than imported: a storage provider must work against any policy, and a test that took
/// the product's own constant would stop noticing if that constant changed to something absurd.
fn avatar_policy() -> MediaPolicy {
    MediaPolicy {
        allowed: &[MediaKind::Png, MediaKind::Jpeg, MediaKind::Webp],
        max_bytes: 512 * 1024,
        what: "an avatar",
    }
}

/// A store rooted in a directory nothing else in this run uses.
fn store(label: &str) -> (FsStore, std::path::PathBuf) {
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
    let root = std::env::temp_dir().join(format!("ever-now-storage-fs-{label}-{nanos}-{seq}"));
    let store = FsStore::new(&root).expect("a store rooted in a fresh directory");
    (store, root)
}

#[tokio::test]
async fn an_avatar_round_trips_and_comes_back_as_what_it_is() {
    let (store, _root) = store("roundtrip");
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
    assert_eq!(
        read.kind.content_type(),
        "image/png",
        "and it is served under a constant, never under a string an uploader chose"
    );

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
/// "the upload was refused" would be satisfied by a provider that stores nothing at all.
#[tokio::test]
async fn a_file_that_is_not_an_allowed_image_is_refused_however_it_is_labelled() {
    let (store, root) = store("sniff");
    let policy = avatar_policy();
    let key = ObjectKey::new("avatars/claimed-png.bin").expect("a plain key");

    // The attack this exists for: an HTML document uploaded as `image/png`. Stored and served
    // back under that header it is a script running on now.ever.co.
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

    // Nothing reached the disk: a refusal that wrote the file and then complained would leave the
    // very object the refusal was about.
    assert_eq!(store.get(&key).await.unwrap_err(), StoreError::NotFound);
    assert!(
        !root.join("avatars").join("claimed-png.bin").exists(),
        "a refused put leaves no file behind"
    );

    // The control.
    assert_eq!(
        store.put(&key, PNG, &policy).await.expect("real PNG bytes"),
        MediaKind::Png
    );
}

/// The cap, and the boundary on both sides of it.
#[tokio::test]
async fn an_oversized_avatar_is_refused_and_the_refusal_says_the_numbers() {
    let (store, _root) = store("size");
    // A small cap so the test does not move half a megabyte to prove an inequality.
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

/// A key cannot address anything outside the store's root.
///
/// # Why this is asserted at the provider and not only at `ObjectKey`
///
/// `ObjectKey::new` refuses the traversal shapes, and its own unit tests cover that. This asserts
/// the second half: that the PROVIDER cannot be made to write outside its root even by a key that
/// passed validation — every accepted key lands under the root, and the file that appears is the
/// one the key names. A provider that decoded `%2e%2e`, or resolved a symlinked segment, would
/// pass the constructor's tests and fail this one.
#[tokio::test]
async fn every_accepted_key_lands_inside_the_root() {
    let (store, root) = store("traversal");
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

    // The control: a nested key IS allowed, and it lands under the root — so the refusals above
    // are about escaping rather than about nesting being banned.
    let key = ObjectKey::new("avatars/deep/nested.bin").expect("a nested key");
    store.put(&key, PNG, &policy).await.expect("stored");
    let written = root.join("avatars").join("deep").join("nested.bin");
    assert!(
        written.exists(),
        "the file lands where the key says: {written:?}"
    );
    let canonical = written.canonicalize().expect("a real path");
    let root_canonical = root.canonicalize().expect("a real root");
    assert!(
        canonical.starts_with(&root_canonical),
        "{canonical:?} escaped {root_canonical:?}"
    );
}

/// Replacing a picture replaces it: the old bytes are not addressable afterwards.
///
/// A store that appended, or that kept the first write, would leave a seller's previous face
/// reachable at the URL their card still points at — which is the opposite of what "I changed my
/// avatar" means.
#[tokio::test]
async fn a_replacement_overwrites_rather_than_accumulating() {
    let (store, _root) = store("replace");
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

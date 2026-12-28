// SPDX-License-Identifier: Apache-2.0
//! `ever-now-storage-api` — the object-storage contract (S3 and the self-host filesystem default).
//!
//! One trait, many providers, exactly like the payment rail beside it (D21: everything is a
//! plugin; the composition root decides which implementation is live). What a caller gets is a
//! keyed byte store that refuses what it should not hold; what it never gets is a filesystem path,
//! a bucket name, or a URL — those belong to whichever provider is installed.
//!
//! # The three things this contract exists to make impossible
//!
//! 1. **A key that escapes the store.** [`ObjectKey`] is the only way to name an object, and it is
//!    validated on construction: no `..`, no absolute paths, no backslashes, no control or
//!    percent characters, bounded length. A filesystem provider that joined an unvalidated string
//!    onto its root would be one caller mistake away from writing anywhere on the disk, and the
//!    caller who makes that mistake is the HTTP layer handling a stranger's upload.
//! 2. **Believing the uploader about what a file is.** [`MediaKind::sniff`] reads the magic bytes
//!    and ignores the declared content type entirely. `Content-Type: image/png` on a 4 MB HTML
//!    document is a claim, not a fact, and a store that trusted it would serve that document back
//!    under an `image/png` header — which is how an avatar becomes a stored-XSS vector.
//! 3. **An unbounded write.** A [`MediaPolicy`] carries a byte cap, checked before the provider is
//!    ever called, so "how big may this be" is a decision the caller states rather than a limit
//!    the disk discovers.
//!
//! # What this contract deliberately does not decide
//!
//! **Which** kinds and which cap apply to a given surface. An avatar's rules are a product
//! decision, and product decisions live in the composition root (`crates/api`), not in a contract
//! that a self-hosted deployment might implement differently. This crate gives you the vocabulary
//! to state a policy; it does not name one.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

use async_trait::async_trait;

/// The service name a storage plugin provides and its callers require.
///
/// Lives here rather than in the plugin API so both sides name the same string through the same
/// constant — `provides` and `requires` meeting on a typo is a boot failure with no author.
pub const SERVICE_NAME: &str = "storage";

/// What went wrong. Deliberately small: a caller can render every variant to a person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    /// No object under that key. Not an error the store logs — an absence the caller expected.
    NotFound,
    /// The store refused the object, and the string says why in words a person can read.
    ///
    /// Refusals are the caller's fault and are safe to show: "that file is 900 KB and the limit
    /// is 512 KB" tells an uploader what to do. Nothing here ever contains a path.
    Rejected(String),
    /// The provider itself failed — a disk, a network, a bucket.
    Upstream(String),
}

impl core::fmt::Display for StoreError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::NotFound => write!(f, "no such object"),
            Self::Rejected(why) => write!(f, "{why}"),
            Self::Upstream(why) => write!(f, "the object store is unavailable: {why}"),
        }
    }
}

impl core::error::Error for StoreError {}

/// A validated object name.
///
/// The validation is the point, and it runs at CONSTRUCTION rather than at use so that a provider
/// receiving an `ObjectKey` may join it onto a root without a second thought. Everything a
/// traversal needs is refused: `..` as a whole segment, a leading `/`, a backslash, a drive
/// letter's `:`, NUL and every other control character, `%` (which a provider might later
/// URL-decode back into a `/`), and an empty segment.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ObjectKey(String);

impl ObjectKey {
    /// The longest key any provider must handle. Well under every filesystem's path limit once a
    /// root is prepended, and far beyond anything a sane key needs.
    pub const MAX_LEN: usize = 200;

    /// Builds a key, or says exactly what is wrong with it.
    ///
    /// # Errors
    /// [`StoreError::Rejected`] naming the rule the key breaks.
    pub fn new(key: impl Into<String>) -> Result<Self, StoreError> {
        let key = key.into();
        if key.is_empty() || key.len() > Self::MAX_LEN {
            return Err(StoreError::Rejected(format!(
                "an object key is 1 to {} characters",
                Self::MAX_LEN
            )));
        }
        if key.starts_with('/') || key.ends_with('/') {
            return Err(StoreError::Rejected(
                "an object key is relative and does not end in a separator".to_owned(),
            ));
        }
        for segment in key.split('/') {
            if segment.is_empty() || segment == "." || segment == ".." {
                return Err(StoreError::Rejected(
                    "an object key has no empty, `.` or `..` segments".to_owned(),
                ));
            }
        }
        let ok = key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'));
        if !ok {
            return Err(StoreError::Rejected(
                "an object key is ASCII letters, digits, `-`, `_`, `.` and `/`".to_owned(),
            ));
        }
        Ok(Self(key))
    }

    /// The key as the caller wrote it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl core::fmt::Display for ObjectKey {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

/// An image format, recognised from the bytes themselves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaKind {
    /// PNG — `\x89PNG\r\n\x1a\n`.
    Png,
    /// JPEG — `\xff\xd8\xff`.
    Jpeg,
    /// WebP — `RIFF....WEBP`.
    Webp,
}

impl MediaKind {
    /// The content type to serve this back under. A constant, never the uploader's string.
    #[must_use]
    pub const fn content_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
        }
    }

    /// The extension a provider may use when it stores by name.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
        }
    }

    /// What these bytes actually are, or `None`.
    ///
    /// **The declared content type is not an input, deliberately.** An upload's header is written
    /// by whoever is uploading; the first eight bytes are written by whatever produced the file.
    /// Only one of those is evidence.
    #[must_use]
    pub fn sniff(bytes: &[u8]) -> Option<Self> {
        const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
        if bytes.starts_with(PNG) {
            return Some(Self::Png);
        }
        if bytes.starts_with(b"\xff\xd8\xff") {
            return Some(Self::Jpeg);
        }
        // RIFF containers name their form at offset 8; only `WEBP` is an image.
        if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
            return Some(Self::Webp);
        }
        None
    }
}

/// What a surface will accept: which formats, and how many bytes.
///
/// Constructed by the caller, never by this crate — see the module note on why the numbers are a
/// product decision rather than a contract one.
#[derive(Debug, Clone)]
pub struct MediaPolicy {
    /// The formats this surface serves back.
    pub allowed: &'static [MediaKind],
    /// The byte cap, inclusive.
    pub max_bytes: usize,
    /// What the surface is called in a refusal — "an avatar", "a logo".
    pub what: &'static str,
}

impl MediaPolicy {
    /// Whether these bytes may be stored, and what they are.
    ///
    /// Size is checked FIRST so a 40 MB upload is refused on its length rather than after its
    /// bytes have been examined, and the refusal states both numbers: a limit a person cannot see
    /// is a limit they will hit twice.
    ///
    /// # Errors
    /// [`StoreError::Rejected`] with a sentence for the person who chose the file.
    pub fn check(&self, bytes: &[u8]) -> Result<MediaKind, StoreError> {
        if bytes.is_empty() {
            return Err(StoreError::Rejected(format!(
                "{} cannot be empty",
                self.what
            )));
        }
        if bytes.len() > self.max_bytes {
            return Err(StoreError::Rejected(format!(
                "{} is at most {} KB, but that file is {} KB",
                self.what,
                self.max_bytes / 1024,
                bytes.len().div_ceil(1024)
            )));
        }
        let Some(kind) = MediaKind::sniff(bytes) else {
            return Err(StoreError::Rejected(format!(
                "{} must be {}, and that file is not an image we recognise",
                self.what,
                self.names()
            )));
        };
        if !self.allowed.contains(&kind) {
            return Err(StoreError::Rejected(format!(
                "{} must be {}, but that file is {}",
                self.what,
                self.names(),
                kind.content_type()
            )));
        }
        Ok(kind)
    }

    /// "a PNG, JPEG or WebP" — the allowed list as a person reads it.
    fn names(&self) -> String {
        let names: Vec<&str> = self
            .allowed
            .iter()
            .map(|kind| match kind {
                MediaKind::Png => "PNG",
                MediaKind::Jpeg => "JPEG",
                MediaKind::Webp => "WebP",
            })
            .collect();
        match names.split_last() {
            None => "nothing".to_owned(),
            Some((last, [])) => (*last).to_owned(),
            Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
        }
    }
}

/// An object, as the store hands it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredObject {
    /// What it is — from the bytes, never from what the uploader said.
    pub kind: MediaKind,
    /// The bytes.
    pub bytes: Vec<u8>,
}

/// A keyed byte store.
///
/// # Why `put` takes a policy rather than trusting its caller
///
/// The alternative — validate in the HTTP handler, then call a `put` that stores anything — puts
/// the only rule that matters in the one place a second caller will forget it. A store that
/// cannot be handed unchecked bytes has no such second caller.
#[async_trait]
pub trait ObjectStore: Send + Sync + 'static {
    /// Stores `bytes` under `key`, refusing anything `policy` does not allow.
    ///
    /// Overwriting an existing key is normal and is how a seller replaces their picture.
    ///
    /// # Errors
    /// [`StoreError::Rejected`] when the policy refuses; [`StoreError::Upstream`] when the
    /// provider fails.
    async fn put(
        &self,
        key: &ObjectKey,
        bytes: &[u8],
        policy: &MediaPolicy,
    ) -> Result<MediaKind, StoreError>;

    /// Reads an object back.
    ///
    /// # Errors
    /// [`StoreError::NotFound`] for a key nothing was stored under; [`StoreError::Upstream`] when
    /// the provider fails.
    async fn get(&self, key: &ObjectKey) -> Result<StoredObject, StoreError>;
}

#[cfg(test)]
mod tests {
    use super::{MediaKind, MediaPolicy, ObjectKey};

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR";

    #[test]
    fn a_key_cannot_escape_the_store() {
        // Each of these is a real traversal shape, and the last two are the ones a naive
        // `starts_with("..")` check misses.
        for bad in [
            "../secrets",
            "avatars/../../etc/passwd",
            "/etc/passwd",
            "avatars//x",
            "C:/windows",
            "avatars/x%2f..%2fy",
            "avatars/\u{0}x",
            "avatars\\x",
            "",
        ] {
            assert!(
                ObjectKey::new(bad).is_err(),
                "`{bad}` must not be a usable key"
            );
        }
        // The control: an ordinary key is accepted, so the refusals above are about the shapes
        // and not about the constructor refusing everything.
        assert!(ObjectKey::new("avatars/01J0.png").is_ok());
    }

    #[test]
    fn the_declared_type_is_not_evidence() {
        let policy = MediaPolicy {
            allowed: &[MediaKind::Png],
            max_bytes: 1024,
            what: "a picture",
        };
        // An HTML document is an HTML document however it is labelled — this is the sniff test's
        // whole reason for existing, since serving it back as image/png is a stored-XSS.
        let html = b"<!doctype html><script>alert(1)</script>";
        assert!(policy.check(html).is_err());
        // The control: real PNG bytes pass the same policy.
        assert_eq!(policy.check(PNG).unwrap(), MediaKind::Png);
    }

    #[test]
    fn a_refusal_states_both_numbers() {
        let policy = MediaPolicy {
            allowed: &[MediaKind::Png],
            max_bytes: 1024,
            what: "an avatar",
        };
        let big = vec![0x89_u8; 4096];
        let error = policy.check(&big).unwrap_err().to_string();
        assert!(error.contains('1'), "the limit: {error}");
        assert!(error.contains('4'), "and the actual size: {error}");
    }
}

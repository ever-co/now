// SPDX-License-Identifier: Apache-2.0
//! Filesystem provider — the self-host default (`ever-now-storage-api`, D21).
//!
//! One directory, one file per key. It exists so the storage seam has two sides before it has two
//! providers: a contract with a single implementation is a contract nobody has tested, and the
//! S3 provider beside it will be written against these tests rather than against a guess.
//!
//! # Why a self-hosted deployment gets this one
//!
//! Ever Now must run on one box with no cloud account (the brief's self-host requirement). A
//! filesystem store is the honest default for that: no credentials, no egress, no bucket policy —
//! and no illusions either, since it is per-node and therefore not what a multi-replica
//! deployment wants. Which one is live is the composition root's decision, not this crate's.
//!
//! # The one thing this file is careful about
//!
//! Joining a key onto a root. [`ObjectKey`] has already refused `..`, absolute paths, backslashes
//! and `%`, so the join below cannot escape — but "cannot escape" is a claim, so the provider
//! ALSO verifies the resolved parent is inside the root before writing. Two checks for one
//! property, deliberately: the caller on the other side of this is an HTTP handler holding a
//! stranger's upload, and the cost of the second check is one `canonicalize` per write.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use ever_now_storage_api::{
    MediaKind, MediaPolicy, ObjectKey, ObjectStore, StoreError, StoredObject,
};

fn upstream(error: impl core::fmt::Display) -> StoreError {
    // Deliberately not the path: this string reaches an HTTP response, and a filesystem layout is
    // not a thing to hand a stranger who uploaded a file.
    StoreError::Upstream(error.to_string())
}

/// A store rooted at one directory.
#[derive(Debug, Clone)]
pub struct FsStore {
    root: PathBuf,
}

impl FsStore {
    /// Opens (creating if needed) a store at `root`.
    ///
    /// # Errors
    /// [`StoreError::Upstream`] if the directory cannot be created or resolved.
    pub fn new(root: impl AsRef<Path>) -> Result<Self, StoreError> {
        let root = root.as_ref();
        std::fs::create_dir_all(root).map_err(upstream)?;
        // Canonicalised once, at construction: every later containment check compares against a
        // path with no symlinks and no `.` left in it, which is the only form the comparison is
        // meaningful on.
        let root = root.canonicalize().map_err(upstream)?;
        Ok(Self { root })
    }

    /// Where this store keeps its files. For an operator and for tests, not for a response.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The absolute path a key names.
    ///
    /// The key's own validation is what makes this safe; the containment assertion afterwards is
    /// what makes it *checked*. A key is a `/`-separated relative path, so the join is per
    /// segment rather than one `join` on a string — on Windows a single join of `a/b` produces
    /// the same path, but doing it segment-wise means no platform's separator handling is being
    /// relied on.
    fn path_of(&self, key: &ObjectKey) -> PathBuf {
        let mut path = self.root.clone();
        for segment in key.as_str().split('/') {
            path.push(segment);
        }
        path
    }

    /// Refuses a resolved path that is not inside the root.
    ///
    /// Runs against the PARENT because the file itself may not exist yet — canonicalising a
    /// missing path fails, and "the file is absent" is not the question being asked.
    fn assert_inside(&self, path: &Path) -> Result<(), StoreError> {
        let parent = path.parent().unwrap_or(&self.root);
        let resolved = parent.canonicalize().map_err(upstream)?;
        if resolved.starts_with(&self.root) {
            return Ok(());
        }
        // No path in the message, for the reason `upstream` gives.
        Err(StoreError::Rejected(
            "that object key does not belong to this store".to_owned(),
        ))
    }
}

#[async_trait]
impl ObjectStore for FsStore {
    async fn put(
        &self,
        key: &ObjectKey,
        bytes: &[u8],
        policy: &MediaPolicy,
    ) -> Result<MediaKind, StoreError> {
        // The policy runs FIRST, before a directory is created or a byte is written. A refusal
        // that had already made `avatars/deep/` would leave the shape of a refused upload behind,
        // and — worse — a refusal that wrote then deleted would be a window in which the file
        // existed and was servable.
        let kind = policy.check(bytes)?;

        let path = self.path_of(key);
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent).await.map_err(upstream)?;
        }
        self.assert_inside(&path)?;

        // Write to a sibling temp file and rename over the target: a reader that arrives
        // mid-write must never see half an image, and a replacement must be atomic or a seller's
        // card can render a truncated face. Rename within a directory is atomic on every
        // filesystem this runs on.
        let temp = path.with_extension("part");
        tokio::fs::write(&temp, bytes).await.map_err(upstream)?;
        // The kind travels with the object rather than being re-sniffed on every read: it is a
        // fact established once, by the same check that admitted the bytes.
        tokio::fs::write(path.with_extension("kind"), kind.extension())
            .await
            .map_err(upstream)?;
        tokio::fs::rename(&temp, &path).await.map_err(upstream)?;
        Ok(kind)
    }

    async fn get(&self, key: &ObjectKey) -> Result<StoredObject, StoreError> {
        let path = self.path_of(key);
        let bytes = match tokio::fs::read(&path).await {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(StoreError::NotFound);
            }
            Err(error) => return Err(upstream(error)),
        };
        // The sidecar is the recorded answer; sniffing the bytes again is the fallback for an
        // object written before the sidecar existed. Both agree by construction — the sidecar was
        // written from the sniff — so the fallback changes nothing except surviving a half-copied
        // directory.
        let kind = match tokio::fs::read_to_string(path.with_extension("kind")).await {
            Ok(recorded) => match recorded.trim() {
                "png" => Some(MediaKind::Png),
                "jpg" => Some(MediaKind::Jpeg),
                "webp" => Some(MediaKind::Webp),
                _ => None,
            },
            Err(_) => None,
        };
        let kind = kind.or_else(|| MediaKind::sniff(&bytes)).ok_or_else(|| {
            StoreError::Upstream("a stored object is not a recognised image".to_owned())
        })?;
        Ok(StoredObject { kind, bytes })
    }
}

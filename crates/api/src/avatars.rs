// SPDX-License-Identifier: Apache-2.0
//! The seller's picture: the owner's upload and the public read (spec 018 US4/US6).
//!
//! Two lanes, and the asymmetry between them is the design:
//!
//! - `PUT /v1/my/avatar` takes raw image bytes from the SESSION's own seller. It never trusts the
//!   declared content type — the storage contract sniffs — and it never trusts the length header,
//!   because a header is not a measurement. The body limit is enforced by axum before the handler
//!   is entered, so an oversized upload is refused at the socket rather than after half a
//!   megabyte has been buffered per request.
//! - `GET /v1/avatars/{handle}` is public and anonymous, keyed on the handle rather than on the
//!   object key. A URL that named the storage key would leak the store's layout onto every
//!   profile page and would let a caller enumerate keys; naming the handle means the only thing
//!   the URL discloses is the thing the page already shows.
//!
//! # Why the public URL carries `?v=`
//!
//! The card is cached (018 US6.1) and the seller expects "the public card updates within one
//! request". Both are true only if the URL changes when the picture does — so the
//! profile page emits `/v1/avatars/{handle}?v={version}` and the response is `immutable`.
//! A version-less URL with a short max-age would be the usual compromise: stale for a while, and
//! re-fetched for ever afterwards. This is neither.
//!
//! `v` is not read by the handler. It does not have to be: it is a cache key, and the bytes it
//! names are whatever the store currently holds — which, because the version only moves when the
//! store is written, is the picture that version refers to.
//!
//! # `?size=96`: the picture a list draws
//!
//! A row draws a picture 40 pixels wide, and a stored one may be half a megabyte. `size=96` answers
//! with the same picture at that size (spec 050 FR-010); any other value is the stored picture, as
//! it always was.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::IntoResponse,
};
use ever_now_plugin_share::card::CardImage;
use ever_now_plugin_share::thumbnail::render_thumbnail;
use ever_now_storage_api::{MediaKind, MediaPolicy, ObjectKey, ObjectStore, StoreError};
use serde::Deserialize;
use tokio::sync::Semaphore;

use crate::AppState;

/// What Ever Now accepts as a seller's picture.
///
/// **512 KB**, and PNG / JPEG / WebP. The cap is a product decision, not a storage one: it is the
/// size above which an avatar is costing the page more than it is telling a buyer, and it is
/// generous for a picture that renders at 300 px on the largest surface that uses it (the OG
/// card). GIF is deliberately absent — an animated face on a marketplace card is a distraction
/// the seller beside it did not choose to compete with.
pub const AVATAR_POLICY: MediaPolicy = MediaPolicy {
    allowed: &[MediaKind::Png, MediaKind::Jpeg, MediaKind::Webp],
    max_bytes: 512 * 1024,
    what: "an avatar",
};

/// The object key a handle's picture lives under.
///
/// Derived rather than stored-and-trusted, and derived from the HANDLE, which
/// `is_claimable_handle` has already constrained to the same character set `ObjectKey` allows. So
/// the `Err` arm below is unreachable in practice and is still written out: a key built by
/// concatenation is exactly the place a later change to handle rules would turn into a traversal.
fn avatar_key(handle: &str) -> Result<ObjectKey, (StatusCode, String)> {
    ObjectKey::new(format!("avatars/{handle}")).map_err(|error| {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("that handle cannot hold a picture: {error}"),
        )
    })
}

fn service_unavailable<E: core::fmt::Display>(error: E) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

/// A store failure, as the caller should see it.
///
/// A refusal is the caller's fault and is safe to show — it says what to do. An upstream failure
/// is ours and says only that the store is unavailable; the storage contract already guarantees
/// no path is in either string.
fn store_error(error: StoreError) -> (StatusCode, String) {
    match error {
        StoreError::NotFound => (StatusCode::NOT_FOUND, "no picture".to_owned()),
        StoreError::Rejected(why) => (StatusCode::UNPROCESSABLE_ENTITY, why),
        StoreError::Upstream(why) => (StatusCode::SERVICE_UNAVAILABLE, why),
    }
}

/// PUT `/v1/my/avatar` — store the session seller's picture and return the new profile version.
///
/// The body is the image itself rather than a multipart form: one file, no fields, and a
/// multipart parser is a parser to keep safe for nothing gained. The seller's browser sends the
/// `File` object straight through.
///
/// # Errors
/// `503` without a database or a storage provider; `401` without a live session; `409` before a
/// handle or a profile exists; `422` when the bytes are not an avatar this deployment accepts.
pub async fn put_avatar(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<axum::response::Response, (StatusCode, String)> {
    // Console-only: the face on a seller's page is identity, not an agent action.
    let account = crate::auth::console_account(&state, &headers, "change your picture").await?;
    let Some(handle) = account.handle else {
        return Err((
            StatusCode::CONFLICT,
            "claim a handle first: your picture belongs to now.ever.co/@<handle>".to_owned(),
        ));
    };
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    store_for(&state, &handle, &body, None).await?;

    // The new version is the cache key the page will use, so the caller gets it back and can
    // update without a second read — which is what makes the public card current within ONE
    // request rather than one request plus a poll.
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let version = ever_now_plugin_profiles::store::profile(&mut conn, &handle)
        .await
        .map_err(service_unavailable)?
        .map_or(0, |(card, _)| card.version);
    Ok((
        StatusCode::OK,
        axum::Json(serde_json::json!({
            "handle": handle,
            "version": version,
            "url": format!("/v1/avatars/{handle}?v={version}"),
        })),
    )
        .into_response())
}

/// Stores `bytes` as `handle`'s picture and points its card at them: the body of
/// `PUT /v1/my/avatar`, for a caller whose authority over `handle` is already decided. The roster
/// import (spec 045) is the second one: a workspace-owned seller has no session to upload with.
///
/// The same [`AVATAR_POLICY`] either way — the sniffed kind and the byte cap are the store's to
/// enforce, whoever is asking.
///
/// `audit`, when given, is the workspace audit row written in the transaction that points the card
/// at the picture (spec 034 FR-050): the row and the change commit together or not at all. It
/// carries the SHA-256 of the bytes, which is what makes this write safe to repeat — see
/// [`recorded_sha256`].
///
/// # Errors
/// `503` without a database or a storage provider; `409` before a card exists; `422` when the bytes
/// are not an avatar this deployment accepts.
pub(crate) async fn store_for(
    state: &AppState,
    handle: &str,
    bytes: &[u8],
    audit: Option<crate::profiles::WorkspaceAudit<'_>>,
) -> Result<(), (StatusCode, String)> {
    write_for(state, handle, bytes, audit, true).await
}

/// The second half of [`store_for`] alone: points `handle`'s card at a picture the store ALREADY
/// holds as exactly `bytes`, and writes the audit row. For the write whose object arrived and whose
/// transaction did not: the next run finds the object in place and nothing on record, and records
/// it without sending the bytes again.
///
/// # Errors
/// As [`store_for`].
pub(crate) async fn record_for(
    state: &AppState,
    handle: &str,
    bytes: &[u8],
    audit: Option<crate::profiles::WorkspaceAudit<'_>>,
) -> Result<(), (StatusCode, String)> {
    write_for(state, handle, bytes, audit, false).await
}

/// The SHA-256 of a picture's bytes, in hex: what an audited write records and a re-run compares.
#[must_use]
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    use core::fmt::Write as _;
    use sha2::Digest as _;
    sha2::Sha256::digest(bytes)
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

/// The SHA-256 the latest audited picture write for `account_id` recorded, or `None` when there is
/// none on record (no audited write yet, or one made before the digest was recorded).
///
/// # Why a caller that repeats itself needs it
///
/// [`store_for`] sends the bytes to the store BEFORE the row is pointed at them, for the reason
/// given there, and a seller's object key does not change. So a write whose transaction failed
/// leaves the NEW bytes in the store behind the OLD card version — and a re-run that compared
/// bytes alone would find them equal, call the picture unchanged, and never move the version,
/// which is the picture's cache key on an `immutable` URL. Comparing against what the database
/// committed closes that: equal bytes with nothing on record is a write to finish
/// ([`record_for`]), not a write that happened.
///
/// # Errors
/// `503` without a database or on storage failure.
pub(crate) async fn recorded_sha256(
    state: &AppState,
    workspace_id: &str,
    account_id: &str,
) -> Result<Option<String>, (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let recorded: Option<Option<String>> = sqlx::query_scalar(
        "SELECT detail->>'sha256' FROM workspace_audit
          WHERE workspace_id = $1 AND action = 'avatar.write' AND target = $2
          ORDER BY at DESC, id DESC LIMIT 1",
    )
    .bind(workspace_id)
    .bind(account_id)
    .fetch_optional(pool)
    .await
    .map_err(service_unavailable)?;
    Ok(recorded.flatten())
}

async fn write_for(
    state: &AppState,
    handle: &str,
    bytes: &[u8],
    audit: Option<crate::profiles::WorkspaceAudit<'_>>,
    put: bool,
) -> Result<(), (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let Some(store) = state.storage.as_ref() else {
        // A deployment with no storage provider says so rather than accepting an upload it will
        // silently drop. `503` and not `501`: this is a configuration state, not a missing feature.
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "this deployment has no object store configured, so pictures cannot be saved"
                .to_owned(),
        ));
    };

    let key = avatar_key(handle)?;
    // The bytes reach the store BEFORE the row is pointed at them. The other order leaves a card
    // claiming a picture that does not exist — a broken image on a public profile — whereas this
    // order's failure mode is an object the row does not yet answer for, which the audited
    // digest below lets a repeat of the write notice and finish.
    let kind = if put {
        store
            .put(&key, bytes, &AVATAR_POLICY)
            .await
            .map_err(store_error)?
    } else {
        ever_now_storage_api::MediaKind::sniff(bytes).ok_or((
            StatusCode::UNPROCESSABLE_ENTITY,
            "the picture is not a PNG, JPEG or WebP image".to_owned(),
        ))?
    };

    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = sqlx::Acquire::begin(&mut *conn)
        .await
        .map_err(service_unavailable)?;
    ever_now_plugin_profiles::store::set_avatar(&mut tx, handle, Some(key.as_str()))
        .await
        .map_err(|error| match error {
            ever_now_core::EverNowError::NotFound(_) => (
                StatusCode::CONFLICT,
                "save your profile card before adding a picture to it".to_owned(),
            ),
            other => service_unavailable(other),
        })?;
    if let Some(audit) = audit {
        ever_now_auth::workspace::audit(
            &mut tx,
            audit.workspace_id,
            audit.actor_kind,
            audit.actor_id,
            "avatar.write",
            Some(audit.account_id),
            &serde_json::json!({
                "bytes": bytes.len(),
                "content_type": kind.content_type(),
                "sha256": sha256_hex(bytes),
                "source": audit.source,
            }),
            time::OffsetDateTime::now_utc(),
        )
        .await
        .map_err(service_unavailable)?;
    }
    tx.commit().await.map_err(service_unavailable)
}

/// The bytes of the picture `handle`'s card points at, or `None` when it has none — what an import
/// compares a fetched picture against, so an unchanged one is not stored again (and the card's
/// version, which is the picture's cache key, does not move).
///
/// # Errors
/// `503` without a database or a storage provider, or when the store fails.
pub(crate) async fn stored_bytes(
    state: &AppState,
    handle: &str,
) -> Result<Option<Vec<u8>>, (StatusCode, String)> {
    let (Some(pool), Some(store)) = (state.pool.as_ref(), state.storage.as_ref()) else {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "no database or no object store configured".to_owned(),
        ));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let stored_key = ever_now_plugin_profiles::store::owner_profile(&mut conn, handle)
        .await
        .map_err(service_unavailable)?
        .and_then(|(card, _)| card.avatar_key);
    drop(conn);
    let Some(stored_key) = stored_key else {
        return Ok(None);
    };
    let key = ObjectKey::new(stored_key).map_err(store_error)?;
    match store.get(&key).await {
        Ok(object) => Ok(Some(object.bytes)),
        // A row pointing at an object the store lost: the next write replaces it.
        Err(StoreError::NotFound) => Ok(None),
        Err(other) => Err(store_error(other)),
    }
}

/// The object store this deployment configured by environment, or `None` when it configured none.
///
/// Chosen by which variable is set, in this order:
///
/// 1. **`EVER_NOW_STORAGE_S3_BUCKET`** → the S3 provider. For more than one replica: one bucket,
///    such as an in-cluster `MinIO`, reachable from every API replica.
/// 2. **`EVER_NOW_STORAGE_DIR`** → the filesystem provider, the self-host default. Per-node, so a
///    deployment running more than one replica has a picture on one pod that the others answer
///    `404` for — which is exactly why S3 is checked first.
/// 3. Neither → there is no store, and the avatar routes answer 503 rather than accepting an
///    upload they would drop.
///
/// A configured provider that cannot be BUILT is an error, never a fallback to the next one in the
/// list. An operator who set a bucket and mistyped the secret's variable name must not get a
/// working API that quietly stores pictures on one pod's disk.
///
/// One function for the server and for `ever-now-admin import-roster`, so a picture the import
/// stores lands in the store the API serves from.
///
/// # Errors
/// When the S3 settings are incomplete or its credentials are unresolvable, or when
/// `EVER_NOW_STORAGE_DIR` names a directory the process cannot use.
pub fn object_store_from_env()
-> Result<Option<std::sync::Arc<dyn ever_now_storage_api::ObjectStore>>, String> {
    if let Some(config) = ever_now_plugin_storage_s3::S3Config::from_env()
        .map_err(|error| format!("object storage is misconfigured: {error}"))?
    {
        // Logged in full deliberately: `S3Config` holds an endpoint, a bucket, a region and two
        // variable NAMES, and not one credential. Which bucket a deployment is writing to is the
        // first thing an operator needs from a boot log.
        let bucket = config.bucket.clone();
        let endpoint = config.endpoint.clone();
        let path_style = config.path_style;
        let store = ever_now_plugin_storage_s3::S3Store::from_env(config)
            .map_err(|error| format!("object storage is misconfigured: {error}"))?;
        tracing::info!(
            provider = "s3",
            %bucket, %endpoint, path_style, "object storage"
        );
        return Ok(Some(std::sync::Arc::new(store)));
    }
    if let Ok(dir) = std::env::var("EVER_NOW_STORAGE_DIR") {
        let store = ever_now_plugin_storage_fs::FsStore::new(&dir)
            .map_err(|error| format!("EVER_NOW_STORAGE_DIR is unusable: {error}"))?;
        tracing::info!(provider = "fs", "object storage");
        return Ok(Some(std::sync::Arc::new(store)));
    }
    Ok(None)
}

/// Which picture a read asks for.
#[derive(Debug, Default, Deserialize)]
pub struct PictureQuery {
    /// `96` for the small picture a list draws.
    #[serde(default)]
    pub size: Option<String>,
}

/// How a picture is answered when it is asked for small.
#[derive(Clone)]
enum SmallPicture {
    Drawn(Bytes),
    /// The stored picture: it is as small already, or it cannot be drawn. Remembered like a drawn
    /// one, so that a file nothing can decode is not decoded again for every reader.
    Stored,
}

/// How many small pictures one process keeps: a few megabytes at most.
const KEPT_SMALL_PICTURES: usize = 256;

/// How many pictures are decoded at one time. Decoding takes memory by the picture's size, and
/// anybody may ask.
static DRAWING: Semaphore = Semaphore::const_new(2);

/// Small pictures by handle and card version. A version names exact bytes, so an entry is never
/// out of date, and drawing the same picture for every reader of a list would be the list's
/// largest cost.
fn small_pictures() -> &'static Mutex<HashMap<(String, i64), SmallPicture>> {
    static KEPT: OnceLock<Mutex<HashMap<(String, i64), SmallPicture>>> = OnceLock::new();
    KEPT.get_or_init(Mutex::default)
}

fn kept_small_picture(name: &(String, i64)) -> Option<SmallPicture> {
    small_pictures()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(name)
        .cloned()
}

fn keep_small_picture(name: (String, i64), picture: SmallPicture) {
    let mut kept = small_pictures()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if kept.len() >= KEPT_SMALL_PICTURES {
        kept.clear();
    }
    kept.insert(name, picture);
}

/// The stored picture drawn small, or the word to serve the stored one: drawing it would not make
/// it smaller, or cannot be done.
async fn drawn_small(kind: MediaKind, bytes: Bytes) -> SmallPicture {
    let stored = bytes.len();
    let drawn = tokio::task::spawn_blocking(move || {
        render_thumbnail(&CardImage {
            bytes: &bytes,
            content_type: kind.content_type(),
        })
    })
    .await;
    match drawn {
        Ok(Ok(small)) if small.len() < stored => SmallPicture::Drawn(Bytes::from(small)),
        _ => SmallPicture::Stored,
    }
}

/// The answer for the picture `name` stands for: the kept one, or one found out now, a few at a time.
async fn small_or_stored(
    name: (String, i64),
    kind: MediaKind,
    stored: Bytes,
) -> Result<SmallPicture, (StatusCode, String)> {
    let _turn = DRAWING.acquire().await.map_err(service_unavailable)?;
    // Whoever had the turn before may have drawn this very picture.
    if let Some(picture) = kept_small_picture(&name) {
        return Ok(picture);
    }
    let picture = drawn_small(kind, stored).await;
    keep_small_picture(name, picture.clone());
    Ok(picture)
}

/// The picture under `key`, small when it can be. The store is read before the turn to draw is
/// taken, so a slow store holds nobody else up.
async fn small_picture(
    store: &dyn ObjectStore,
    key: &ObjectKey,
    name: (String, i64),
) -> Result<axum::response::Response, (StatusCode, String)> {
    let kept = kept_small_picture(&name);
    if let Some(SmallPicture::Drawn(bytes)) = kept {
        return Ok(picture_response(MediaKind::Png, bytes));
    }
    let object = store.get(key).await.map_err(store_error)?;
    let stored = Bytes::from(object.bytes);
    let picture = match kept {
        Some(picture) => picture,
        None => small_or_stored(name, object.kind, stored.clone()).await?,
    };
    match picture {
        SmallPicture::Drawn(bytes) => Ok(picture_response(MediaKind::Png, bytes)),
        SmallPicture::Stored => Ok(picture_response(object.kind, stored)),
    }
}

fn picture_response(kind: MediaKind, bytes: Bytes) -> axum::response::Response {
    (
        StatusCode::OK,
        [
            // A CONSTANT from the sniffed kind. The uploader's header never reaches this line,
            // which is the difference between serving a picture and serving whatever they sent.
            (header::CONTENT_TYPE, kind.content_type()),
            // Immutable, because the URL the page emits carries the profile version: these exact
            // bytes are what that version means, and a new picture is a new URL.
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
            // Belt and braces against the one thing a stored-file route must never do, even
            // though the content type is already a constant from an allowlist.
            (header::CONTENT_DISPOSITION, "inline; filename=\"avatar\""),
            // And the third layer: a browser must not re-decide the type for itself. The
            // allowlist and the constant above make the header right; `nosniff` is what makes
            // the browser believe it, on the one route in this API whose body is bytes a
            // stranger uploaded.
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        bytes,
    )
        .into_response()
}

/// GET `/v1/avatars/{handle}` — the picture, for anyone.
///
/// # Errors
/// `503` without a database or a storage provider; `404` for a handle with no picture.
pub async fn get_avatar(
    State(state): State<AppState>,
    Path(handle): Path<String>,
    Query(query): Query<PictureQuery>,
) -> Result<axum::response::Response, (StatusCode, String)> {
    // The same verdict the HTML route gives a name nobody holds. Checking the handle SHAPE before
    // touching the store keeps this route from becoming a probe against the object store.
    if !ever_now_core::handle::is_claimable_handle(&handle) {
        return Err((StatusCode::NOT_FOUND, "no picture".to_owned()));
    }
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let Some(store) = state.storage.as_ref() else {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "no object store configured".to_owned(),
        ));
    };

    // The ROW decides whether there is a picture, not the store. A seller who cleared their
    // avatar must stop serving one even if the object outlives the reference, and asking the
    // store first would make an orphaned object publicly readable.
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let Some((card, _)) = ever_now_plugin_profiles::store::profile(&mut conn, &handle)
        .await
        .map_err(service_unavailable)?
    else {
        return Err((StatusCode::NOT_FOUND, "no picture".to_owned()));
    };
    let Some(stored_key) = card.avatar_key else {
        return Err((StatusCode::NOT_FOUND, "no picture".to_owned()));
    };
    // A seller their workspace deactivated leaves every public surface (spec 034 US9.2).
    if crate::seller_workspace::is_deactivated(&mut conn, &handle)
        .await
        .map_err(service_unavailable)?
    {
        return Err((StatusCode::NOT_FOUND, "no picture".to_owned()));
    }
    drop(conn);

    let key = ObjectKey::new(stored_key).map_err(store_error)?;
    if query.size.as_deref() == Some("96") {
        return small_picture(store.as_ref(), &key, (handle, card.version)).await;
    }
    let object = store.get(&key).await.map_err(store_error)?;
    Ok(picture_response(object.kind, Bytes::from(object.bytes)))
}

#[cfg(test)]
mod tests {
    use super::{SmallPicture, kept_small_picture, small_picture};
    use ever_now_storage_api::{
        MediaKind, MediaPolicy, ObjectKey, ObjectStore, StoreError, StoredObject,
    };

    /// A PNG header with nothing behind it: accepted as a picture, and impossible to draw.
    const HEADER_ONLY: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR";

    struct OnePicture;

    #[async_trait::async_trait]
    impl ObjectStore for OnePicture {
        async fn put(
            &self,
            _: &ObjectKey,
            _: &[u8],
            _: &MediaPolicy,
        ) -> Result<MediaKind, StoreError> {
            Ok(MediaKind::Png)
        }

        async fn get(&self, _: &ObjectKey) -> Result<StoredObject, StoreError> {
            Ok(StoredObject {
                kind: MediaKind::Png,
                bytes: HEADER_ONLY.to_vec(),
            })
        }
    }

    #[tokio::test]
    async fn a_picture_that_cannot_be_drawn_is_tried_once() {
        let key = ObjectKey::new("avatars/undrawable").expect("a key");
        let name = ("undrawable".to_owned(), 1);
        assert!(kept_small_picture(&name).is_none());
        for _ in 0..2 {
            let response = small_picture(&OnePicture, &key, name.clone())
                .await
                .expect("the stored picture");
            let body = axum::body::to_bytes(response.into_body(), 1024)
                .await
                .expect("a body");
            assert_eq!(&body[..], HEADER_ONLY);
            assert!(matches!(
                kept_small_picture(&name),
                Some(SmallPicture::Stored)
            ));
        }
    }
}

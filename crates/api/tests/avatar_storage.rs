// SPDX-License-Identifier: Apache-2.0
//! The avatar routes carrying a picture end to end **through the S3 provider** (spec 018 US4/US6).
//!
//! `crates/plugins/storage-s3/tests/contract.rs` proves the provider satisfies the storage
//! contract. That is not the same claim as this one. Between the contract and a seller's picture
//! appearing on their card sit the two HTTP handlers, the profile row that points at the object,
//! and the composition root's choice of which provider is live — and every one of those is a place
//! a working store still produces a broken avatar. What is asserted here is the whole path:
//!
//! - `PUT /v1/my/avatar` with real PNG bytes stores them **in the bucket** and moves the profile
//!   version, so the URL the page emits changes when the picture does;
//! - `GET /v1/avatars/{handle}` serves those exact bytes back, under a content type derived from
//!   the BYTES rather than from anything the uploader sent, with `nosniff`;
//! - a replacement is visible on the next read, which is what "the public card updates within one
//!   request" means;
//! - the routes' refusals still refuse when the store behind them is S3.
//!
//! # Why the same file also drives the filesystem provider
//!
//! The brief for the S3 provider was that the filesystem path stays byte-identical. A second suite
//! asserting that separately would drift; running the SAME assertions against both stores is what
//! makes "identical" a checked property rather than a claim. [`both_stores`] is the list, and every
//! test below loops over it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use ever_now_api::{AppState, plugins, router};
use ever_now_auth::{claim_handle, create_session, issue_login, verify_login};
use ever_now_db::{PgPool, apply as apply_migrations, connect};
use ever_now_plugin_storage_s3::{S3Config, S3Store};
use ever_now_realtime::Hub;
use ever_now_storage_api::ObjectStore;
use sqlx::Acquire as _;
use time::OffsetDateTime;
use tower::ServiceExt as _;

/// The smallest byte strings that are unambiguously each format.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\x00\x01";
const JPEG: &[u8] = b"\xff\xd8\xff\xe0\x00\x10JFIF\x00\x01";
const GIF: &[u8] = b"GIF89a\x01\x00\x01\x00";

const S3_ENDPOINT_ENV: &str = "EVER_NOW_TEST_S3_ENDPOINT";
const DEFAULT_S3_ENDPOINT: &str = "http://127.0.0.1:39900";
const S3_ACCESS_KEY: &str = "evernowtest";
const S3_SECRET_KEY: &str = "evernowtest-secret-1";
/// Turns "no S3 server" from a skip into a failure. See `storage-s3`'s contract test.
const REQUIRE_S3: &str = "EVER_NOW_REQUIRE_S3";

/// A name no other test — or parallel thread — shares.
fn unique(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() % 1_000_000_000)
        .unwrap_or_default();
    format!("{label}{nanos}{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// A pool for ONE test, never shared between them — see `require_auth.rs` on why a static pool
/// outlives the runtime that made it.
async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    for set in plugins::migration_sets() {
        apply_migrations(&pool, &set).await.expect("migrations");
    }
    Some(pool)
}

/// Both providers, so every assertion below is made of both.
///
/// Returns `None` only when the S3 server is absent — in which case the filesystem half is skipped
/// too, deliberately. Running half the matrix and reporting green is how "identical" stops being
/// checked without anybody noticing.
async fn both_stores() -> Option<Vec<(&'static str, Arc<dyn ObjectStore>)>> {
    let s3 = s3_store().await?;
    let root = std::env::temp_dir().join(unique("ever-now-api-avatar-fs-"));
    let fs = ever_now_plugin_storage_fs::FsStore::new(&root).expect("a filesystem store");
    Some(vec![
        ("s3", s3),
        ("fs", Arc::new(fs) as Arc<dyn ObjectStore>),
    ])
}

fn s3_endpoint() -> String {
    std::env::var(S3_ENDPOINT_ENV).unwrap_or_else(|_| DEFAULT_S3_ENDPOINT.to_owned())
}

/// An S3 store on a bucket created for this test, or `None` to skip.
async fn s3_store() -> Option<Arc<dyn ObjectStore>> {
    let bucket = unique("ever-now-api-avatars-");
    let config = S3Config::from_parts(Some(&s3_endpoint()), Some(&bucket), None, None)
        .expect("a well-formed configuration")
        .expect("a bucket selects the provider");
    if !create_bucket(&config).await {
        return None;
    }
    let store = S3Store::from_parts(config, |name| match name {
        "EVER_NOW_STORAGE_S3_ACCESS_KEY_ID" => Some(S3_ACCESS_KEY.to_owned()),
        "EVER_NOW_STORAGE_S3_SECRET_ACCESS_KEY" => Some(S3_SECRET_KEY.to_owned()),
        _ => None,
    })
    .expect("a store with credentials");
    Some(Arc::new(store) as Arc<dyn ObjectStore>)
}

/// Creates the bucket with a signed request, or reports the absence as a skip.
async fn create_bucket(config: &S3Config) -> bool {
    use bytes::Bytes;
    use http_body_util::Full;
    use hyper_util::client::legacy::Client;
    use hyper_util::rt::TokioExecutor;
    use time::macros::format_description;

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
    let path = format!("/{}", config.bucket);
    let signed = ever_now_plugin_storage_s3::sigv4::sign(
        &ever_now_plugin_storage_s3::sigv4::Request {
            method: "PUT",
            path: &path,
            query: "",
            host: &host,
            payload: b"",
        },
        &ever_now_plugin_storage_s3::sigv4::Credentials {
            access_key_id: S3_ACCESS_KEY.to_owned(),
            secret_access_key: S3_SECRET_KEY.to_owned(),
        },
        &config.region,
        &amz_date,
        &date_stamp,
    );
    let request = hyper::Request::builder()
        .method("PUT")
        .uri(format!("{}{path}", s3_endpoint()))
        .header(hyper::header::HOST, &host)
        .header("x-amz-date", &signed.amz_date)
        .header("x-amz-content-sha256", &signed.content_sha256)
        .header(hyper::header::AUTHORIZATION, &signed.authorization)
        .body(Full::new(Bytes::new()))
        .expect("a well-formed request");
    let client: Client<_, Full<Bytes>> = Client::builder(TokioExecutor::new())
        .build(hyper_util::client::legacy::connect::HttpConnector::new());
    match client.request(request).await {
        Ok(response) => {
            let status = response.status().as_u16();
            assert!(
                (200..=299).contains(&status),
                "creating bucket `{}` answered {status}; the server is reachable, so this is a \
                 real failure rather than a skip",
                config.bucket
            );
            true
        }
        Err(error) => {
            assert!(
                std::env::var(REQUIRE_S3).is_err(),
                "{REQUIRE_S3} is set, so this run claims to exercise a real S3 server — and \
                 nothing answered at {} ({error}). Refusing to pass vacuously.",
                s3_endpoint()
            );
            eprintln!(
                "SKIPPED: nothing answered at {} ({error}) — these tests drive the avatar routes \
                 through a real S3 server. Set {REQUIRE_S3}=1 to make this absence a failure.",
                s3_endpoint()
            );
            false
        }
    }
}

/// A live session, a claimed handle and a saved profile card — everything an avatar needs to exist.
///
/// The card is created deliberately: `set_avatar` refuses a handle with no card, and a test that
/// skipped this step would be asserting that refusal rather than the upload.
async fn seller(state: &AppState, handle: &str) -> String {
    let pool = state.pool.as_ref().expect("a pool");
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    let issued = issue_login(
        &mut tx,
        &format!("{handle}@example.test"),
        "http://web.test/login/verify",
        now,
    )
    .await
    .expect("a login link");
    let account = verify_login(&mut tx, &issued.raw, now)
        .await
        .expect("a verified link");
    claim_handle(&mut tx, &account.id, handle)
        .await
        .expect("a claimed handle");
    let session = create_session(&mut tx, &account.id, now)
        .await
        .expect("a session");
    tx.commit().await.expect("commit");

    let mut conn = pool.acquire().await.expect("a connection");
    ever_now_plugin_profiles::store::upsert_profile(
        &mut conn,
        handle,
        &ever_now_plugin_profiles::store::NewProfile::new("human", Some("Maya"), None),
    )
    .await
    .expect("a saved card");
    session.raw
}

async fn send(state: &AppState, request: Request<Body>) -> (StatusCode, Vec<u8>, Option<String>) {
    let response = router(state.clone())
        .oneshot(request)
        .await
        .expect("the router cannot fail");
    let status = response.status();
    let content_type = response
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let nosniff = response
        .headers()
        .get("x-content-type-options")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("a response body")
        .to_vec();
    // `nosniff` travels alongside the content type because the two are only meaningful together —
    // a right header a browser is free to second-guess is not a right header.
    assert!(
        status != StatusCode::OK
            || nosniff.as_deref() == Some("nosniff")
            || content_type
                .as_deref()
                .is_some_and(|value| value.starts_with("application/json")),
        "an image response must carry nosniff"
    );
    (status, bytes, content_type)
}

fn upload(token: &str, bytes: &[u8], declared: &str) -> Request<Body> {
    Request::builder()
        .method("PUT")
        .uri("/v1/my/avatar")
        .header("x-ever-now-session", token)
        // A LIE, on purpose: every assertion about the served content type below is worthless
        // unless the uploader is claiming something else. This is the stored-XSS shape.
        .header("content-type", declared)
        .body(Body::from(bytes.to_vec()))
        .expect("a well-formed request")
}

fn fetch(handle: &str) -> Request<Body> {
    Request::builder()
        .method("GET")
        .uri(format!("/v1/avatars/{handle}"))
        .body(Body::empty())
        .expect("a well-formed request")
}

/// A picture goes in through the API and comes back out of it, byte for byte, for BOTH providers.
///
/// # The control
///
/// The `GET` before the upload is a `404`. Without it, "the bytes came back" would also be
/// satisfied by a route serving something that was already there.
#[tokio::test]
async fn an_avatar_round_trips_through_the_api_on_every_provider() {
    let Some(pool) = pool().await else { return };
    let Some(stores) = both_stores().await else {
        return;
    };
    for (label, store) in stores {
        let state = AppState::new(Hub::new())
            .with_pool(pool.clone())
            .with_storage(store);
        let handle = unique("maya");
        let token = seller(&state, &handle).await;

        // The control: nothing is served before anything is stored.
        let (status, _, _) = send(&state, fetch(&handle)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "[{label}] before the upload");

        // Uploaded as `image/jpeg` while actually being a PNG — the declared type is a claim.
        let (status, body, _) = send(&state, upload(&token, PNG, "image/jpeg")).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "[{label}] {}",
            String::from_utf8_lossy(&body)
        );
        let answer: serde_json::Value =
            serde_json::from_slice(&body).expect("the upload answers JSON");
        let version = answer["version"].as_i64().expect("a version");
        assert_eq!(answer["handle"], handle.as_str(), "[{label}]");
        assert_eq!(
            answer["url"],
            format!("/v1/avatars/{handle}?v={version}"),
            "[{label}] the URL carries the version, which is what makes the card cacheable"
        );

        let (status, bytes, content_type) = send(&state, fetch(&handle)).await;
        assert_eq!(status, StatusCode::OK, "[{label}]");
        assert_eq!(bytes, PNG, "[{label}] byte-for-byte, never re-encoded");
        assert_eq!(
            content_type.as_deref(),
            Some("image/png"),
            "[{label}] served as what the BYTES are, not as the `image/jpeg` that was declared"
        );
    }
}

/// `?size=96` is the stored picture drawn small, and it follows a replacement like the stored one.
///
/// # The controls
///
/// The read without a size, and one with a size this route does not draw, are the stored bytes. A
/// picture that cannot be drawn is answered with the stored one, never with nothing.
#[tokio::test]
async fn a_list_reads_the_picture_small() {
    let Some(pool) = pool().await else { return };
    let Some(stores) = both_stores().await else {
        return;
    };
    // A real picture: a card, 1200 by 630. `PNG` above is a header and nothing else.
    let drawn = |tag: &str| {
        ever_now_plugin_share::card::render_tag_card(&ever_now_plugin_share::card::TagCard {
            host: "now.ever.example",
            tag,
            claims_line: "a picture",
            top: &[],
        })
        .expect("a picture")
    };
    let sized = |handle: &str, size: &str| {
        Request::builder()
            .uri(format!("/v1/avatars/{handle}?v=1&size={size}"))
            .body(Body::empty())
            .expect("a well-formed request")
    };
    for (label, store) in stores {
        let state = AppState::new(Hub::new())
            .with_pool(pool.clone())
            .with_storage(store);
        let handle = unique("maya");
        let token = seller(&state, &handle).await;
        let uploaded = drawn("first");
        let (status, _, _) = send(&state, upload(&token, &uploaded, "image/png")).await;
        assert_eq!(status, StatusCode::OK, "[{label}]");

        let (status, small, kind) = send(&state, sized(&handle, "96")).await;
        assert_eq!(status, StatusCode::OK, "[{label}]");
        assert_eq!(kind.as_deref(), Some("image/png"), "[{label}]");
        // The width and height in a PNG's header.
        assert_eq!(small[16..24], [0, 0, 0, 96, 0, 0, 0, 96], "[{label}]");
        assert!(small.len() < uploaded.len(), "[{label}] {}", small.len());
        let (_, again, _) = send(&state, sized(&handle, "96")).await;
        assert_eq!(again, small, "[{label}] the kept copy is the drawn one");
        let (_, full, _) = send(&state, fetch(&handle)).await;
        assert_eq!(full, uploaded, "[{label}]");
        let (_, other, _) = send(&state, sized(&handle, "4000")).await;
        assert_eq!(other, uploaded, "[{label}] a size this route does not draw");

        let (status, _, _) = send(
            &state,
            upload(&token, &drawn("another picture"), "image/png"),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "[{label}]");
        let (_, replaced, _) = send(&state, sized(&handle, "96")).await;
        assert_ne!(
            replaced, small,
            "[{label}] the new picture, not the kept one"
        );

        let (status, _, _) = send(&state, upload(&token, PNG, "image/png")).await;
        assert_eq!(status, StatusCode::OK, "[{label}]");
        let (_, undrawable, _) = send(&state, sized(&handle, "96")).await;
        assert_eq!(undrawable, PNG, "[{label}]");
    }
}

/// A replacement is visible on the next read, and the version moves with it.
///
/// This is the promise that "the public card updates within one request" — and it is only true if
/// the version changes, because the page's URL carries the version and the response is `immutable`.
#[tokio::test]
async fn a_replacement_is_served_immediately_and_moves_the_version() {
    let Some(pool) = pool().await else { return };
    let Some(stores) = both_stores().await else {
        return;
    };
    for (label, store) in stores {
        let state = AppState::new(Hub::new())
            .with_pool(pool.clone())
            .with_storage(store);
        let handle = unique("rui");
        let token = seller(&state, &handle).await;

        let (_, first, _) = send(&state, upload(&token, PNG, "image/png")).await;
        let first: serde_json::Value = serde_json::from_slice(&first).expect("JSON");
        let (_, bytes, kind) = send(&state, fetch(&handle)).await;
        assert_eq!(bytes, PNG, "[{label}]");
        assert_eq!(kind.as_deref(), Some("image/png"), "[{label}]");

        let (_, second, _) = send(&state, upload(&token, JPEG, "image/png")).await;
        let second: serde_json::Value = serde_json::from_slice(&second).expect("JSON");
        assert!(
            second["version"].as_i64() > first["version"].as_i64(),
            "[{label}] the version must move, or the cached URL never changes: {first} -> {second}"
        );

        let (_, bytes, kind) = send(&state, fetch(&handle)).await;
        assert_eq!(bytes, JPEG, "[{label}] the new picture, not the old one");
        assert_eq!(
            kind.as_deref(),
            Some("image/jpeg"),
            "[{label}] and its type moved with it"
        );
    }
}

/// The route's refusals still refuse with S3 behind them, and nothing reaches the bucket.
///
/// # The control
///
/// A real PNG through the same route, same session, same store, is accepted. Without it a broken
/// signature — which refuses everything — would pass this test.
#[tokio::test]
async fn a_file_that_is_not_an_allowed_image_is_refused_on_every_provider() {
    let Some(pool) = pool().await else { return };
    let Some(stores) = both_stores().await else {
        return;
    };
    for (label, store) in stores {
        let state = AppState::new(Hub::new())
            .with_pool(pool.clone())
            .with_storage(store);
        let handle = unique("ada");
        let token = seller(&state, &handle).await;

        // The stored-XSS shape: an HTML document announced as a PNG.
        let html = b"<!doctype html><script>alert(document.cookie)</script>";
        let (status, _, _) = send(&state, upload(&token, html, "image/png")).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "[{label}] an HTML document is not an avatar"
        );

        // A GIF is a real image and still not on the allowlist.
        let (status, _, _) = send(&state, upload(&token, GIF, "image/gif")).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "[{label}]");

        // Nothing was stored, so the public route still has nothing to serve.
        let (status, _, _) = send(&state, fetch(&handle)).await;
        assert_eq!(
            status,
            StatusCode::NOT_FOUND,
            "[{label}] a refused upload leaves no object behind"
        );

        // The control.
        let (status, body, _) = send(&state, upload(&token, PNG, "image/png")).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "[{label}] {}",
            String::from_utf8_lossy(&body)
        );
    }
}

/// With no store configured at all, both routes say so rather than pretending.
///
/// # The control
///
/// The same requests against a state that HAS a store succeed, which is the assertion above; this
/// one exists so that "503" is known to come from the absent provider rather than from the route
/// being broken for everyone.
#[tokio::test]
async fn without_a_store_the_avatar_routes_answer_503() {
    let Some(pool) = pool().await else { return };
    let state = AppState::new(Hub::new()).with_pool(pool);
    let handle = unique("noc");
    let token = seller(&state, &handle).await;

    let (status, _, _) = send(&state, upload(&token, PNG, "image/png")).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let (status, _, _) = send(&state, fetch(&handle)).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
}

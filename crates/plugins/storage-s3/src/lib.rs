// SPDX-License-Identifier: Apache-2.0
//! S3-compatible provider for the storage contract (`ever-now-storage-api`, D21).
//!
//! The other side of the seam `ever-now-plugin-storage-fs` opened. The filesystem provider is the
//! self-host default and is honest about its limit: it is per-node, so a deployment running more
//! than one API replica has a picture on one pod that the other two answer `404` for. This is what
//! a multi-replica deployment gets instead — one bucket, every replica, no shared filesystem.
//!
//! # The usual target is `MinIO`, not AWS
//!
//! A cluster deployment stores avatars in an in-cluster `MinIO` at an address like
//! `http://minio.example.svc:9000`, path-style, which is why path-style addressing is the
//! DEFAULT rather than a flag to remember: a service name has no wildcard DNS beneath it, so
//! virtual-hosted addressing there resolves a host that does not exist. AWS accepts both forms, so
//! the default that works in the place this actually runs is the one that is on. Anything else
//! speaking S3 with `SigV4` works too — the provider knows nothing about `MinIO` beyond that default.
//!
//! # What this crate is careful about
//!
//! - **Credentials are named, never carried.** [`S3Config`] holds the NAMES of the two variables
//!   the access key and its secret live in; the values are resolved once at construction and
//!   reach nothing but the signer. Both `Debug` impls in the crate redact.
//! - **The semantics match the filesystem provider exactly**, down to the `.kind` sidecar's name.
//!   That is what lets a self-hosted deployment copy its storage directory into a bucket and
//!   switch providers without every picture losing its content type. See [`store`].
//! - **The signing is checked against the specification's own worked example**, at all four of
//!   its steps, rather than against whatever the server happened to accept. See [`sigv4`].
//!
//! # Configuration
//!
//! | Variable | |
//! | --- | --- |
//! | `EVER_NOW_STORAGE_S3_BUCKET` | **selects this provider**; unset falls back to `EVER_NOW_STORAGE_DIR` |
//! | `EVER_NOW_STORAGE_S3_ENDPOINT` | required with a bucket, e.g. `http://minio.example.svc:9000` |
//! | `EVER_NOW_STORAGE_S3_REGION` | optional, `us-east-1` by default |
//! | `EVER_NOW_STORAGE_S3_ACCESS_KEY_ID` | the access key id |
//! | `EVER_NOW_STORAGE_S3_SECRET_ACCESS_KEY` | the secret access key |
//! | `EVER_NOW_STORAGE_S3_PATH_STYLE` | optional, `true` by default |

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

pub mod config;
pub mod sigv4;
pub mod store;

pub use config::{
    ACCESS_KEY_ID_ENV, BUCKET_ENV, DEFAULT_REGION, ENDPOINT_ENV, PATH_STYLE_ENV, REGION_ENV,
    S3Config, SECRET_ACCESS_KEY_ENV,
};
pub use store::{S3Store, sidecar_key};

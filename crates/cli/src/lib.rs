// SPDX-License-Identifier: Apache-2.0
//! migrate | healthcheck | openapi | plugins dump | verify-ledger.
//!
//! Scaffolded by `tools/gen-crate-stubs.sh` (build order C03).
//!
//! The binary in `main.rs` is the operator's interface; this library is what the corpus builders
//! themselves live in, so a cross-crate test can construct a seeded market and then run the real
//! worker against it. `seed-market` writes the tables the live flow writes, and whether the
//! corpus it produces is one the live flow can *finish* is a property only an integration test
//! spanning `cli`, `plugin-host` and `worker` can assert.
//!
//! The roster import's command half lives here ([`import_roster`]), so the composition it builds
//! and the client it fetches pictures with can be tested apart from the binary.
//!
//! So does the composition `staging take-over` runs against ([`staging`]): the database and the
//! payment rail the API in the same pod uses.
//!
//! The post-deploy moderation smoke lives here too, so its judgement can be tested against a
//! moved log target without a live call ([`moderation_smoke`]).

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

pub mod import_roster;
pub mod moderation_smoke;
pub mod seed_market;
pub mod staging;

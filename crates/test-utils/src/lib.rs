// SPDX-License-Identifier: Apache-2.0
//! Fixtures, the deterministic test clock and fake ports.
//!
//! Scaffolded by `tools/gen-crate-stubs.sh` (build order C03). The first thing it holds is the
//! event-schema validator the catalogue tests share (spec 033).

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

pub mod event_schema;

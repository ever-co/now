// SPDX-License-Identifier: Apache-2.0
//! Cross-crate integration tests. Nothing depends on this crate.
//!
//! Scaffolded by `tools/gen-crate-stubs.sh` (build order C03). Empty by design:
//! the workspace must compile green before any behaviour lands.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

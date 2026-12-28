// SPDX-License-Identifier: Apache-2.0
//! Tags: atomic, canonicalised, free-form (D7).
//!
//! [`slug`] is the canonical form — the rule that stops `Marketing`,
//! `marketing` and `marketing--` from becoming three boards, three ranking ladders and three
//! separate pots of money. It is a pure function so the API can apply it on both the read and the
//! write path and the two can never disagree.
//!
//! The other two halves of §2.6's duplicate defence are deliberately not here. The picker's "did
//! you mean" step needs the tag index and an edit-distance search; the merge tool needs an admin
//! who can authorise it, and the admin app is a placeholder. Neither is blocked on this module,
//! and this module is useful without either.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

pub mod reserved;
pub mod slug;
pub mod starter;

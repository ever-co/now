// SPDX-License-Identifier: Apache-2.0
//! Wash-trade defences and agent spend caps, expressed as Gates (D10, D4).
//!
//! # What is here, and what is not
//!
//! [`board_hours`] is the counted-hours allocation D10 rules and spec 019 FR-042 specifies: one
//! buyer may contribute at most half of a seller board position. It is pure arithmetic over
//! per-buyer seconds and needs no storage, which is why it is the part that could be built first.
//!
//! What is not in THIS CRATE is LINKAGE — deciding that two accounts are the same party. FR-040
//! limits that to shared payment instrument, verified identity or accountable operator evidence.
//! It is built; it lives above here, and the paragraphs below say where and why.
//!
//! The first of those now HAS an input. It did not until the card's own identity was captured:
//! `p_payments_stripe.instrument` stored a `pm_` payment-method id, which is per-customer, so one
//! card saved by two accounts is two ids and a rule keyed on it answers "two strangers" for the
//! exact case it exists to catch. The column beside it is the card's stable cross-customer
//! identity, PEPPERED — what D10 means by "distinct payment fingerprints", kept in the form FR-043
//! allows, since the provider's own fingerprint is a reusable provider identifier and may not be
//! stored. Filled from the charge the money path already reads. `store::accounts_sharing_card`
//! answers it for one card; `store::parties_sharing_a_card` answers the seller/buyer-pair question
//! a board actually asks, and is the one the seam below calls.
//!
//! Two properties of that input decide where the rule lives, and both put it **above this
//! crate**. The rule exists and runs; it is simply not in this file, and a reader who stops here
//! would rebuild it.
//!
//! The input is RAIL-SPECIFIC. `accounts_sharing_card` lives in the Stripe plugin's store, and
//! this crate must not reach into a plugin's schema (D71). The rail-neutral seam is
//! `ever_now_checkout::CheckoutBackend::linked_parties` — asked one question per board rather than
//! one per seller, answered by `StripeBackend` out of `store::parties_sharing_a_card`, and
//! composed by `crates/api/src/board.rs` for board credit (FR-041) and
//! `crates/api/src/feedback.rs` for review weight (D5/D57). A second rail answers through the same
//! door.
//!
//! The input is also YOUNG, and it has a second way of being empty. Every instrument row written
//! before the column existed is NULL, and so is every row written by a deployment that configured
//! no linkage pepper — the digest is not optional and the raw value is not a fallback. NULL means
//! unknown in both cases, never "a different card". A rule that sees nothing because the corpus is
//! empty is indistinguishable downstream from one that sees nothing because it is broken, and the
//! two mean opposite things: a board crediting every sale because the input is empty looks exactly
//! like a board where every seller is honest.
//!
//! `CheckoutBackend::linkage_ready` is that discriminator, and it is consulted rather than merely
//! declared — `board.rs` gates both the exclusion and `earned_by_payer_for` on it, `feedback.rs`
//! filters on it, and `crates/api/tests/board_views.rs` holds the gated behaviour. A storage
//! failure is an error and never an empty set, because a caller that read one as the other would
//! grant board credit whenever the database hiccuped.
//!
//! What stays here is the ARITHMETIC — [`board_hours`], which needs no storage and no rail. That
//! split keeps it testable on its own, and it is the right seam.
//!
//! Brand, last four and expiry remain no substitute: they collide, and a false positive withholds
//! board credit from a seller who did nothing wrong — an automatic punishment on the ranking this
//! market sells.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

pub mod board_hours;

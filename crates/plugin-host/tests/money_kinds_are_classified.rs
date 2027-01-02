// SPDX-License-Identifier: Apache-2.0
//! **Every money kind is classified, or this test names the one that is not.**
//!
//! # Why the allowlist needs a guard of its own
//!
//! `ever_now_ledger::EARNED_ENTRY_KINDS` is an allowlist, and that choice was made deliberately:
//! `ledger_entry.kind` is bare `TEXT` with no `CHECK` and no enum, so nothing forces anybody to
//! classify kind number twenty. Under a blocklist a new kind would be counted as earned *silently*,
//! on a public append-only disclosure, in the same direction as the defect the list exists to fix —
//! and nobody files a bug saying they were credited too much.
//!
//! The allowlist's own failure is the mirror: a new EARNING kind that nobody adds reads as zero,
//! and a seller sees a figure smaller than their sales. That is the better failure — it is loud,
//! and it is reported by the person it affects — but "better" is not "fine", and this file is what
//! makes it not happen at all.
//!
//! # What it actually checks
//!
//! It reads `apply.rs` — the one file that maps a `MoneyCommand` to a ledger entry, and the only
//! non-test writer of a `seller:` posting — extracts every `money.*` kind literal in it, and
//! requires each one to appear in the table below. A kind added to that file and not to this table
//! fails here, by name, with the question a reviewer has to answer.
//!
//! It deliberately does NOT try to infer which kinds touch a seller account. Doing that properly
//! needs the code, not the text; doing it badly would give this file an authority it has not got.
//! The table states the answer by hand and this test only enforces that the table is complete.

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "assertions in tests are the point"
)]

use std::collections::BTreeSet;

/// What a money kind does to a `seller:{handle}` account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Touches {
    /// Posts a leg that counts toward what the seller EARNED from sales.
    Earned,
    /// Posts a leg that counts toward what was DISBURSED toward the seller.
    Disbursement,
    /// Posts a leg the seller is owed whole, with no fee taken, and which counts toward nothing they
    /// EARNED: a trial's verification fee (D124).
    PassedThrough,
    /// Posts no leg on any `seller:` account at all — the buyer's, the rail's and the platform's
    /// accounts only. These are excluded by the ACCOUNT filter, not by any kind predicate, which
    /// is why they need no entry in either list and do need an entry here.
    NoSellerLeg,
}

/// Every `money.*` kind `apply.rs` can write, and what each does to a seller's account.
///
/// Hand-maintained on purpose, and the whole point of the file: adding a row is the moment somebody
/// has to decide whether the new kind is money a buyer paid for work sold.
const CLASSIFIED: &[(&str, Touches)] = &[
    // The sale, and its retraction. This pair IS "earned".
    ("money.settled", Touches::Earned),
    ("money.settle_reversed", Touches::Earned),
    // The same, in parts (D123): a slice of a sale as its time is used, and what a correction takes
    // back of one.
    ("money.settled_slice", Touches::Earned),
    ("money.slice_reversed", Touches::Earned),
    // Money leaving toward the seller, and its retraction. Not an earning in either direction: a
    // disbursement is not a de-earning, and the retraction of a disbursement is not an earning.
    ("money.paid_out", Touches::Disbursement),
    ("money.payout_reversed", Touches::Disbursement),
    ("money.transferred", Touches::Disbursement),
    ("money.transfer_reversed", Touches::Disbursement),
    // 🔴 The platform's own settlement posts NO seller leg: `map_settle_platform` debits
    // `payable:{payer}` and credits `revenue:ever_now:{purpose}`, and its own guard refuses a
    // destination that is not a revenue account. There is no `seller:` key anywhere in the pair.
    //
    // Classifying it as Earned and subtracting it back out elsewhere would give the right figure
    // and still be wrong in a quiet way: it papers over a misclassification, and this table is the
    // one place a reviewer classifying kind number twenty is meant to learn what the categories
    // MEAN.
    ("money.settled_platform", Touches::NoSellerLeg),
    ("money.settle_platform_reversed", Touches::NoSellerLeg),
    // A trial's fee, and its undoing (D124). The seller is owed it, so their wallet counts it; it is
    // no price of time, so no board, fee month or badge does (spec 040 FR-013).
    ("money.settled_pass_through", Touches::PassedThrough),
    ("money.settle_pass_through_reversed", Touches::PassedThrough),
    // The buyer's side of the rail. Holds, captures and refunds post to the payable, the gateway
    // and the rail — never to a seller.
    ("money.hold", Touches::NoSellerLeg),
    ("money.hold_reversed", Touches::NoSellerLeg),
    ("money.hold_released", Touches::NoSellerLeg),
    ("money.hold_release_reversed", Touches::NoSellerLeg),
    ("money.captured", Touches::NoSellerLeg),
    ("money.capture_reversed", Touches::NoSellerLeg),
    ("money.refund_committed", Touches::NoSellerLeg),
    ("money.refund_reversed", Touches::NoSellerLeg),
    ("money.refund_settled", Touches::NoSellerLeg),
    ("money.refund_failed", Touches::NoSellerLeg),
    // Not an entry kind at all — the rail-call log's own label, which happens to share the prefix.
    ("money.rail", Touches::NoSellerLeg),
];

/// The kinds `apply.rs` actually mentions.
///
/// Read from the source rather than from a second list, because a second list is the thing that
/// drifts. `CARGO_MANIFEST_DIR` rather than a relative path: a test's working directory is the
/// crate root today and that is not something to rely on.
fn kinds_in_apply() -> BTreeSet<String> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/apply.rs");
    let source = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    let mut found = BTreeSet::new();
    let mut rest = source.as_str();
    while let Some(start) = rest.find("\"money.") {
        rest = &rest[start + 1..];
        if let Some(end) = rest.find('"') {
            found.insert(rest[..end].to_owned());
        }
    }
    found
}

/// 🔴 **A money kind `apply.rs` writes and this table does not name fails here, by name.**
#[test]
fn every_money_kind_apply_writes_is_classified() {
    let written = kinds_in_apply();
    assert!(
        written.len() >= 15,
        "only {} money kinds were found in apply.rs — the extractor has stopped working, and a \
         guard that finds nothing passes everything: {written:?}",
        written.len()
    );
    let classified: BTreeSet<String> = CLASSIFIED
        .iter()
        .map(|(kind, _)| (*kind).to_owned())
        .collect();

    let unclassified: Vec<&String> = written.difference(&classified).collect();
    assert!(
        unclassified.is_empty(),
        "these money kinds are written by apply.rs and classified by nobody: {unclassified:?}.\n\
         Decide, for each: does it post a leg to a `seller:` account, and if so is it money a \
         buyer paid for work sold (Earned), or money moving toward the seller (Disbursement)? Then \
         add it to CLASSIFIED, and — if it is Earned or Disbursement — to the matching constant in \
         `ever_now_ledger` and `ever_now_plugin_wallet::store`.\n\
         An unclassified EARNING kind reads as zero on the public board and on the seller's own \
         statement, which is the allowlist's failure mode and the reason this test exists."
    );

    let stale: Vec<&String> = classified.difference(&written).collect();
    assert!(
        stale.is_empty(),
        "these kinds are classified here but apply.rs no longer writes them: {stale:?}. Removing \
         a row is a decision too — say so in the commit rather than letting the table rot"
    );
}

/// **The table and the two shipped constants are the same statement.**
///
/// Without this, `CLASSIFIED` could be complete and correct while the lists the SQL actually binds
/// stayed behind — a table that documents a rule nothing enforces.
#[test]
fn the_classification_matches_the_lists_the_queries_bind() {
    let earned: BTreeSet<&str> = CLASSIFIED
        .iter()
        .filter(|(_, touches)| *touches == Touches::Earned)
        .map(|(kind, _)| *kind)
        .collect();
    let shipped: BTreeSet<&str> = ever_now_ledger::EARNED_ENTRY_KINDS
        .iter()
        .copied()
        .collect();

    // Compared DIRECTLY, with nothing subtracted: the table above classifies the platform pair by
    // what they post (no seller leg), so a subtraction here would only cancel a mistake rather
    // than state a rule, and would hide the next one.
    assert_eq!(
        earned, shipped,
        "the table above and `ever_now_ledger::EARNED_ENTRY_KINDS` disagree about what counts as \
         earned — and the SQL binds the second one"
    );
}

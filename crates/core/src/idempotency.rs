// SPDX-License-Identifier: Apache-2.0
//! Request fingerprints — what makes a replay a *replay*.
//!
//! An idempotency key says two calls claim one slot in a namespace. It does not say they are the
//! same request. A guard written on the key alone — `SELECT response WHERE idempotency_key = $1`,
//! returned before a single field of the request has been looked at — therefore answers a
//! **different** request with the stored response: the caller is told their purchase succeeded, no
//! row was written, no money moved, and nothing anywhere records that it did not.
//!
//! So the auction and the rank board persist, beside the answer, a canonical fingerprint of the
//! request that earned it, and compare before handing anything back. An exact match returns the
//! original and moves nothing; anything else is a refusal.
//!
//! **This is not the ledger's fingerprint, and neither replaces the other.**
//! `ever_now_ledger::post` compares a fingerprint of the *money* before reusing an entry under a
//! claimed reference (it cannot be linked from here: the foundation tier does not depend on the
//! ledger, and must not start). That guard is defence in depth and stays —
//! but it cannot see this case at all, because a domain layer that answers from its own key
//! table returns empty effects and the ledger is never reached. One guard covers "this request",
//! the other covers "this movement"; a request that never becomes a movement passes only the
//! first.
//!
//! # What a fingerprint covers
//!
//! Start from the fields the **caller** supplied, and leave out server state the caller neither
//! chose nor could see: a retry is entitled to the original answer even though the world moved on
//! between the two attempts. The auction's open round rolls, so `auction.bid` excludes it, and the
//! ledger's fingerprint excludes the platform entity and the rail for the same reason.
//!
//! **That exclusion is a default, not a rule, and the rank board is the case that shows why.**
//! Server-derived state MUST be covered where it is part of the identity of the thing being
//! bought — where two calls differing in nothing else are two different purchases.
//! `p_ranks.claim` is keyed by UTC day, so tomorrow's claim on the same board at the same price is
//! a second purchase; a client keying off `(seller, tag)` for a standing daily buy would otherwise
//! spend that key once and be told `claimed` every day after while buying nothing. So
//! `ranks.claim` covers the day, deliberately (`ever_now_plugin_ranks::claim_fingerprint`) — and
//! the auction's round is excluded not because it is server state but because which round a bid
//! lands in does not change which bid it is.
//!
//! The test is therefore: **would leaving this field out let one key answer a genuinely different
//! purchase?** Putting it in costs a refused retry across the boundary that field moves on —
//! visible, and recoverable under a fresh key. Leaving it out costs a silent, permanent no-op that
//! looks like success. Those two costs are not the same size.

use core::fmt;

use sha2::{Digest, Sha256};

use crate::money::Money;

/// The fingerprint stored for keys claimed **before** fingerprints existed.
///
/// Written by the migrations that add the column, so the column is `NOT NULL` from the first
/// moment and no code path can read a missing fingerprint as "nothing to compare". It matches no
/// computed fingerprint — version `v0` is never minted — so such a key is unreplayable by
/// construction. See either migration for why that is the safe direction to be wrong in.
pub const UNFINGERPRINTED: &str = "v0:claimed-before-fingerprints";

/// How many hex characters of the digest [`key_label`] keeps.
///
/// 48 bits. Long enough that two keys in one support conversation will not collide, short enough
/// that the label reads as a label rather than as something to copy back into a request.
const KEY_LABEL_HEX: usize = 12;

/// A stable, non-echoing label for a caller-chosen idempotency key.
///
/// **An idempotency key is opaque data the caller chose, and it must never be reflected.** The
/// replay refusals in both money plugins interpolated the raw key, and `crates/api` returns those
/// strings to clients and writes them to logs — so a key travelled back out to whoever asked, and
/// into every log sink downstream. A key is not a bearer token today, but it is the caller's own
/// namespace and it is routinely built from things they would not choose to publish (an order id,
/// an account id, an email). Reflecting it buys nothing: the caller already knows what they sent.
///
/// What a refusal actually needs is a handle two people can compare — the operator reading a log
/// and the engineer reading the message must be able to say "same key" or "different key". A
/// truncated digest does that and nothing else.
///
/// **It is deliberately not a secrecy claim.** A digest of low-entropy text is guessable by anyone
/// holding candidates, and 48 bits is short. The property is that the system does not *emit* the
/// key.
///
/// ```
/// use ever_now_core::key_label;
///
/// let label = key_label("order-4417-retry");
/// assert!(label.starts_with("key#"));
/// assert!(!label.contains("order-4417-retry"));
/// assert_eq!(label, key_label("order-4417-retry"), "stable across calls and processes");
/// ```
#[must_use]
pub fn key_label(idempotency_key: &str) -> String {
    let digest = format!("{:x}", Sha256::digest(idempotency_key.as_bytes()));
    // Sha-256 renders as 64 hex characters, so the truncation point always exists; `get` rather
    // than a slice so a future digest change degrades to a longer label instead of a panic on the
    // money path.
    format!("key#{}", digest.get(..KEY_LABEL_HEX).unwrap_or(&digest))
}

/// A canonical, versioned fingerprint of one request, built field by field.
///
/// Deterministic across processes and builds: every input is framed by its byte length, nothing
/// iterates a hash map, and no clock, ULID or address is ever fed in. Two processes handed the
/// same request produce the same string, which is the whole property being relied on — the
/// comparison happens in a different process, on a different day, from a value read out of a
/// table.
///
/// ```
/// use ever_now_core::{Currency, Money, RequestFingerprint};
///
/// let one = RequestFingerprint::new("auction.bid", 1)
///     .field("maria")
///     .field("ben")
///     .amount(Money::from_minor(6_000, Currency::Usd))
///     .finish();
/// let again = RequestFingerprint::new("auction.bid", 1)
///     .field("maria")
///     .field("ben")
///     .amount(Money::from_minor(6_000, Currency::Usd))
///     .finish();
/// assert_eq!(one, again);
/// assert!(one.starts_with("v1:"));
/// ```
#[derive(Clone)]
pub struct RequestFingerprint {
    version: u16,
    hasher: Sha256,
}

impl fmt::Debug for RequestFingerprint {
    /// A half-fed hash state renders as nothing useful, and printing it would invite reading a
    /// partial digest as a fingerprint. The version is the part worth seeing.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RequestFingerprint")
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

impl RequestFingerprint {
    /// Starts a fingerprint for `domain` under field-set version `version`.
    ///
    /// `domain` names the request shape (`auction.bid`, `ranks.claim`). It costs nothing and means
    /// two different request shapes can never agree by accident even if a future refactor points
    /// them at one table.
    ///
    /// **Bumping `version` invalidates every fingerprint already stored under the old one** — by
    /// design, and visibly: [`check_replay`] reports the version change as its own reason rather
    /// than as "a different request". A field added to the covered set is therefore a migration
    /// decision (recompute, or accept that old keys stop replaying), never a silent mismatch
    /// discovered in production.
    #[must_use]
    pub fn new(domain: &str, version: u16) -> Self {
        Self {
            version,
            hasher: Sha256::new(),
        }
        .field(domain)
        .field(&version.to_string())
    }

    /// Adds one text field.
    ///
    /// Length-framed rather than separator-delimited, because these values are user text — a tag,
    /// a locale, a handle — and any byte chosen as a separator can appear inside one. With a
    /// separator alone, `("a<sep>b", "c")` and `("a", "b<sep>c")` hash identically: two different
    /// requests one fingerprint cannot tell apart, which is the defect this type exists to close.
    #[must_use]
    pub fn field(mut self, value: &str) -> Self {
        self.hasher.update(value.len().to_string().as_bytes());
        self.hasher.update(b":");
        self.hasher.update(value.as_bytes());
        self
    }

    /// Adds a money amount — minor units and currency code, as two framed fields.
    ///
    /// Decimal text rather than raw bytes so the digest carries no endianness: "deterministic
    /// across processes" has to survive a build for another architecture.
    #[must_use]
    pub fn amount(self, amount: Money) -> Self {
        self.field(&amount.minor().to_string())
            .field(amount.currency().code())
    }

    /// The fingerprint: `v{version}:{sha256 hex}`.
    ///
    /// The version travels **outside** the digest as well as inside it, so a stored fingerprint
    /// can be told apart from a mismatching one without recomputing anything.
    #[must_use]
    pub fn finish(self) -> String {
        format!("v{}:{:x}", self.version, self.hasher.finalize())
    }
}

/// Why a stored answer may not be handed to the request now asking for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictReason {
    /// The key was spent on a request that differs in at least one covered field.
    DifferentRequest,
    /// The key was claimed before the fingerprint column existed, so what it answered is unknown.
    Unfingerprinted,
    /// The key was fingerprinted under a different version of the covered field set.
    VersionChanged,
}

/// A stored answer that cannot serve the request asking for it, and why.
///
/// Carries both fingerprints so a log line can put them side by side; [`fmt::Display`] deliberately
/// prints neither, because a hex digest in an HTTP error body helps nobody holding the receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayConflict {
    /// Which of the three situations this is.
    pub reason: ConflictReason,
    /// The fingerprint recorded when the key was claimed.
    pub stored: String,
    /// The fingerprint of the request now presenting the key.
    pub computed: String,
}

impl fmt::Display for ReplayConflict {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.reason {
            ConflictReason::DifferentRequest => formatter.write_str(
                "the answer held under it belongs to a request that differs in at least one field",
            ),
            ConflictReason::Unfingerprinted => formatter.write_str(
                "it was claimed before requests carried fingerprints, so there is no record of \
                 what it answered",
            ),
            ConflictReason::VersionChanged => write!(
                formatter,
                "it was fingerprinted as `{}` and this request fingerprints as `{}`; the covered \
                 field set changed and keys from before the change were not migrated",
                version_of(&self.stored),
                version_of(&self.computed),
            ),
        }
    }
}

impl core::error::Error for ReplayConflict {}

/// Decides whether a stored answer may be returned for the request now presenting its key.
///
/// `Ok(())` means genuine idempotency: return the original, verbatim, and move nothing.
///
/// # Errors
/// [`ReplayConflict`] when the stored answer is not this request's — a different request, a key
/// claimed before fingerprints existed, or a field set that has since been versioned forward. All
/// three are refusals; they are distinguished so the refusal can say which happened, and so a
/// future version bump is diagnosable rather than a wave of "different request" on keys nobody
/// changed.
pub fn check_replay(stored: &str, computed: &str) -> Result<(), ReplayConflict> {
    let conflict = |reason| {
        Err(ReplayConflict {
            reason,
            stored: stored.to_owned(),
            computed: computed.to_owned(),
        })
    };

    // The sentinel first: it parses as version `v0`, so a version comparison would report it as a
    // version change and bury the more useful truth that this key predates the mechanism entirely.
    if stored == UNFINGERPRINTED {
        return conflict(ConflictReason::Unfingerprinted);
    }
    if stored == computed {
        return Ok(());
    }
    if version_of(stored) == version_of(computed) {
        return conflict(ConflictReason::DifferentRequest);
    }
    conflict(ConflictReason::VersionChanged)
}

/// The version prefix of a fingerprint, or the whole string when it carries none.
fn version_of(fingerprint: &str) -> &str {
    fingerprint
        .split_once(':')
        .map_or(fingerprint, |(version, _)| version)
}

#[cfg(test)]
mod tests {
    use super::{ConflictReason, RequestFingerprint, UNFINGERPRINTED, check_replay, key_label};
    use crate::money::{Currency, Money};

    fn bid(seller: &str, bidder: &str, minor: i64) -> String {
        RequestFingerprint::new("auction.bid", 1)
            .field(seller)
            .field(bidder)
            .amount(Money::from_minor(minor, Currency::Usd))
            .finish()
    }

    #[test]
    fn the_same_request_fingerprints_the_same_way_every_time() {
        assert_eq!(bid("maria", "ben", 6_000), bid("maria", "ben", 6_000));
        assert!(check_replay(&bid("maria", "ben", 6_000), &bid("maria", "ben", 6_000)).is_ok());
    }

    #[test]
    fn changing_any_covered_field_changes_the_fingerprint() {
        let original = bid("maria", "ben", 6_000);
        for other in [
            bid("nadia", "ben", 6_000),
            bid("maria", "chidi", 6_000),
            bid("maria", "ben", 7_000),
        ] {
            assert_ne!(original, other);
            let conflict =
                check_replay(&original, &other).expect_err("a different request is refused");
            assert_eq!(conflict.reason, ConflictReason::DifferentRequest);
        }
    }

    #[test]
    fn an_amount_contributes_more_than_its_number() {
        // The tripwire for the day a second currency lands: $60 and €60 are different requests,
        // and a fingerprint carrying only minor units would let one be answered with the other's
        // response. It cannot be asserted directly while `Currency` has one variant, so what is
        // pinned is that `amount` feeds the code as well as the number — the property that would
        // have to be broken first.
        assert_ne!(
            RequestFingerprint::new("auction.bid", 1)
                .amount(Money::from_minor(6_000, Currency::Usd))
                .finish(),
            RequestFingerprint::new("auction.bid", 1)
                .field("6000")
                .finish()
        );
    }

    #[test]
    fn a_field_boundary_cannot_be_forged_by_a_value_containing_the_separator() {
        // The reason fields are length-framed. With a plain separator these two hash identically,
        // and a tag or a handle is free text: a caller could then spend one key on a request the
        // guard reads as another.
        let left = RequestFingerprint::new("ranks.claim", 1)
            .field("design:tools")
            .field("de")
            .finish();
        let right = RequestFingerprint::new("ranks.claim", 1)
            .field("design")
            .field("tools:de")
            .finish();
        assert_ne!(left, right);

        // The control: framing does not make everything differ — identical splits still agree.
        assert_eq!(
            RequestFingerprint::new("ranks.claim", 1)
                .field("design:tools")
                .field("de")
                .finish(),
            left
        );
    }

    #[test]
    fn two_domains_never_agree_even_on_identical_fields() {
        assert_ne!(
            RequestFingerprint::new("auction.bid", 1)
                .field("maria")
                .finish(),
            RequestFingerprint::new("ranks.claim", 1)
                .field("maria")
                .finish()
        );
    }

    #[test]
    fn a_version_bump_is_reported_as_a_version_bump_not_as_a_different_request() {
        // The point of versioning: adding a covered field must be diagnosable as a deliberate
        // change, not arrive as a wave of "you sent something different" on keys nobody touched.
        let v1 = RequestFingerprint::new("ranks.claim", 1)
            .field("maria")
            .finish();
        let v2 = RequestFingerprint::new("ranks.claim", 2)
            .field("maria")
            .finish();
        assert_ne!(
            v1, v2,
            "the version is inside the digest as well as in front of it"
        );

        let conflict = check_replay(&v1, &v2).expect_err("a stale version cannot be replayed");
        assert_eq!(conflict.reason, ConflictReason::VersionChanged);
        assert!(
            conflict.to_string().contains("v1") && conflict.to_string().contains("v2"),
            "the refusal names both versions: {conflict}"
        );
    }

    #[test]
    fn a_key_label_identifies_a_key_without_reproducing_it() {
        // The ruling: a refusal must be diagnosable without the message carrying the caller's own
        // opaque string back out. Substrings are checked rather than equality because the failure
        // this guards against is a key *appearing inside* a longer sentence.
        let key = "invoice-2026-08-31/attempt-2";
        let label = key_label(key);
        assert!(
            !label.contains(key),
            "the label reproduces the key: {label}"
        );
        assert!(!label.contains("invoice"), "a fragment leaks too: {label}");
        assert_eq!(label, key_label(key), "stable — two logs can be compared");
        assert_ne!(
            label,
            key_label("invoice-2026-08-31/attempt-3"),
            "two keys one operator is comparing must not read as the same key"
        );
        // The control: a label is short enough to read, and says what it is.
        assert!(
            label.starts_with("key#") && label.len() == "key#".len() + 12,
            "{label}"
        );
    }

    #[test]
    fn a_key_label_survives_bytes_a_caller_can_actually_send() {
        // Keys are caller-chosen free text and arrive as UTF-8, not ASCII. Truncating a *digest*
        // rather than the key is what makes that safe — truncating the key itself could split a
        // multi-byte character and panic on the money path.
        for key in ["", "ключ-42", "🧾-retry", &"x".repeat(128)] {
            let label = key_label(key);
            assert!(label.starts_with("key#"), "{label}");
            assert_eq!(label, key_label(key));
        }
    }

    #[test]
    fn a_key_from_before_fingerprints_is_refused_and_says_so() {
        let conflict = check_replay(UNFINGERPRINTED, &bid("maria", "ben", 6_000))
            .expect_err("an unfingerprinted key cannot be proven to be a replay");
        assert_eq!(conflict.reason, ConflictReason::Unfingerprinted);
        assert!(
            conflict
                .to_string()
                .contains("before requests carried fingerprints"),
            "the refusal explains itself rather than looking like a caller mistake: {conflict}"
        );
    }
}

// SPDX-License-Identifier: Apache-2.0
//! The one public origin, decided the same way in Rust as in Node.
//!
//! # Why this exists
//!
//! `EVER_NOW_WEB_URL` is the ruled sole public-origin input — spec 016 FR-078:
//!
//! > The existing `EVER_NOW_WEB_URL` setting MUST be the sole public-origin input in both Rust and
//! > Node: startup accepts only an absolute HTTP(S) origin with no credentials, non-root path,
//! > query, or fragment; **both runtimes MUST apply the same checked normalization vectors and
//! > bind the same configuration digest.**
//!
//! Half of that was already true. `apps/web/site-origin.mjs` implements the whole vector list,
//! refuses at module load, and is held by `src/site-origin.test.ts`. The Rust halves did not
//! implement any of it: `crates/api/src/lib.rs` and `crates/worker/src/main.rs` each read the
//! variable with `std::env::var(...).unwrap_or_else(...)` and used it verbatim, the worker
//! trimming one trailing slash. So `EVER_NOW_WEB_URL=https://a:b@host/market?x=1` would have been
//! refused by the web server at boot and accepted by the API, which then wrote it into every
//! magic-link and notification deep link it sent.
//!
//! This module is the Rust half. It is not a second rule — it is the same rule, and the two are
//! pinned level by a fixture neither language owns:
//! `tests/fixtures/origin-vectors.json`, read by `crates/core/tests/origin_vectors.rs` and by
//! `apps/web/src/origin-vectors.test.ts`. A vector added to that file has to be satisfied twice
//! or one of the two suites goes red, which is the only shape in which "identical normalisation"
//! is a fact rather than a comment.
//!
//! # Why it lives in the foundation tier
//!
//! Two binaries need it — the API for magic-link and OAuth return URLs, the worker for
//! notification deep links — and the rule they must agree on is a pure function of a string. It
//! carries no I/O and no runtime; `url` is a parser, which is what keeps `check-core-purity.mjs`
//! satisfied.
//!
//! # The digest
//!
//! `origin_digest` is FR-078's "one configuration digest": the SHA-256 of the NORMALISED origin,
//! so two processes that resolved the same deployment print the same sixteen hex characters at
//! boot and two that did not are visibly different in one glance at the logs. It is deliberately
//! computed after normalisation rather than over the raw variable — a trailing slash is not a
//! different deployment.

use std::fmt::Write as _;

use sha2::{Digest, Sha256};

/// The environment variable that decides it. One input, both languages, all three environments.
pub const ORIGIN_VAR: &str = "EVER_NOW_WEB_URL";

/// Where an unconfigured deployment says it lives.
///
/// 🛑 Duplicated in `apps/web/site-origin.mjs`, `crates/api/src/lib.rs` and
/// `crates/worker/src/main.rs`, and the four must move together: a mail link and a canonical that
/// disagree about the same unconfigured stack is exactly the class of bug this closes.
pub const DEFAULT_ORIGIN: &str = "http://127.0.0.1:8991";

/// Normalises a configured origin, or explains why it cannot be one.
///
/// The vectors it accepts and refuses are FR-078's list, **in this order** — the order is part of
/// the contract, because `https://host/market?x=1` breaks two rules and the two runtimes must
/// name the same one. The error strings are byte-identical to the Node half's for the same
/// reason: the shared fixture pins the message, not merely the rejection.
///
/// # Errors
/// A human-readable sentence naming the variable and the value, suitable for a boot log.
pub fn normalise_origin(raw: &str) -> Result<String, String> {
    let value = raw.trim();
    if value.is_empty() {
        return Err(format!("{ORIGIN_VAR} is empty"));
    }
    let Ok(url) = url::Url::parse(value) else {
        return Err(format!("{ORIGIN_VAR}={value} is not an absolute URL"));
    };
    if url.scheme() != "http" && url.scheme() != "https" {
        return Err(format!("{ORIGIN_VAR}={value} is not http(s)"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(format!("{ORIGIN_VAR}={value} carries credentials"));
    }
    if url.path() != "/" {
        return Err(format!("{ORIGIN_VAR}={value} carries a path"));
    }
    if url.query().is_some() {
        return Err(format!("{ORIGIN_VAR}={value} carries a query"));
    }
    if url.fragment().is_some() {
        return Err(format!("{ORIGIN_VAR}={value} carries a fragment"));
    }
    Ok(url.origin().ascii_serialization())
}

/// The configuration digest FR-078 asks both runtimes to bind: SHA-256 of the normalised origin.
///
/// Sixteen hex characters — enough that two real deployments will not collide, short enough to
/// read out of a log line beside the origin it describes. The full digest is available by
/// hashing again; this is an identity marker, not a security boundary.
#[must_use]
pub fn origin_digest(origin: &str) -> String {
    let digest = Sha256::digest(origin.as_bytes());
    let mut hex = String::with_capacity(16);
    for byte in digest.iter().take(8) {
        // Infallible: writing into a String cannot fail, and swallowing the Result keeps this a
        // total function rather than one that returns an error nobody could act on.
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// The origin this process should use, and how it got there.
///
/// `None` for the variable means "unconfigured", which is the local-development case and falls
/// back to [`DEFAULT_ORIGIN`]. A configured-but-malformed value is an error rather than a
/// fallback: silently serving the loopback default from a deployment that TRIED to name itself is
/// how a mail link ends up pointing at a machine the recipient does not have.
///
/// # Errors
/// When a value is configured and does not normalise.
pub fn resolve_origin(configured: Option<&str>) -> Result<String, String> {
    match configured {
        None => Ok(DEFAULT_ORIGIN.to_owned()),
        Some(value) => normalise_origin(value),
    }
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_ORIGIN, ORIGIN_VAR, normalise_origin, origin_digest, resolve_origin};

    #[test]
    fn accepts_the_three_real_environments_verbatim() {
        for host in [
            "https://now.ever.co",
            "https://now-stage.ever.co",
            "https://now-dev.ever.co",
        ] {
            assert_eq!(normalise_origin(host).as_deref(), Ok(host));
        }
    }

    #[test]
    fn normalises_a_trailing_slash_and_surrounding_space_away() {
        assert_eq!(
            normalise_origin("https://now.ever.co/").as_deref(),
            Ok("https://now.ever.co")
        );
        assert_eq!(
            normalise_origin("  https://now.ever.co  ").as_deref(),
            Ok("https://now.ever.co")
        );
    }

    #[test]
    fn keeps_a_port_because_every_local_and_e2e_stack_has_one() {
        assert_eq!(
            normalise_origin("http://127.0.0.1:8991").as_deref(),
            Ok("http://127.0.0.1:8991")
        );
    }

    /// Every refusal beside its control — the same value made valid.
    ///
    /// A refusal test with no control is indistinguishable from a validator that refuses
    /// everything, and a validator that refuses everything takes the whole stack down at boot.
    #[test]
    fn refuses_each_bad_shape_and_accepts_its_control() {
        let control = "https://now.ever.co";
        for (bad, why) in [
            ("now.ever.co", "is not an absolute URL"),
            ("ftp://now.ever.co", "is not http(s)"),
            ("https://user:pass@now.ever.co", "carries credentials"),
            ("https://now.ever.co/market", "carries a path"),
            ("https://now.ever.co/?a=1", "carries a query"),
            ("https://now.ever.co/#x", "carries a fragment"),
        ] {
            let error = normalise_origin(bad).expect_err(bad);
            assert!(error.contains(why), "{bad}: {error}");
            assert!(error.contains(ORIGIN_VAR), "{bad}: {error}");
            assert_eq!(normalise_origin(control).as_deref(), Ok(control));
        }
    }

    #[test]
    fn an_empty_configured_value_is_a_mistake_not_an_absence() {
        let empty = format!("{ORIGIN_VAR} is empty");
        assert_eq!(normalise_origin("").as_ref(), Err(&empty));
        assert_eq!(normalise_origin("   ").as_ref(), Err(&empty));
        // …while a genuinely absent variable IS an absence, and falls back.
        assert_eq!(resolve_origin(None).as_deref(), Ok(DEFAULT_ORIGIN));
    }

    #[test]
    fn the_digest_is_stable_over_the_normalised_form() {
        // A trailing slash is not a different deployment, so it must not be a different digest.
        let bare = origin_digest(&normalise_origin("https://now.ever.co").unwrap());
        let slashed = origin_digest(&normalise_origin("https://now.ever.co/").unwrap());
        assert_eq!(bare, slashed);
        assert_eq!(bare.len(), 16);
        // …and two real deployments are visibly different at a glance.
        assert_ne!(bare, origin_digest("https://now-dev.ever.co"));
    }
}

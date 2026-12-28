// SPDX-License-Identifier: Apache-2.0
//! The Rust half of FR-078's cross-runtime normalisation, driven by the shared fixture.
//!
//! `tests/fixtures/origin-vectors.json` is owned by neither language. This suite and
//! `apps/web/src/origin-vectors.test.ts` read the same file, so a vector added there has to be
//! satisfied twice or one of the two goes red. That is the only shape in which "both runtimes
//! apply the same checked normalization vectors" is a fact rather than a comment in a doc header.
//!
//! Every assertion carries the vector's own `why`, so a failure names the rule that broke rather
//! than an index into an array.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a fixture this suite cannot read is a failing suite, and the panic says which file"
)]

use std::path::PathBuf;

use ever_now_core::web_origin::{DEFAULT_ORIGIN, normalise_origin, origin_digest, resolve_origin};
use serde::Deserialize;

#[derive(Deserialize)]
struct Accepted {
    why: String,
    raw: String,
    origin: String,
    digest: String,
}

#[derive(Deserialize)]
struct Refused {
    why: String,
    raw: String,
    error: String,
}

#[derive(Deserialize)]
struct Vectors {
    var: String,
    default_origin: String,
    accepted: Vec<Accepted>,
    refused: Vec<Refused>,
}

/// The fixture, resolved from this crate's manifest directory rather than the working directory.
///
/// `cargo test` runs with the crate root as cwd but a workspace-level invocation does not
/// guarantee it, and a suite that silently could not find its fixture would be a suite that
/// proved nothing — hence `expect` with the path in the message.
fn vectors() -> Vectors {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/origin-vectors.json");
    let raw = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    serde_json::from_str(&raw)
        .unwrap_or_else(|error| panic!("cannot parse {}: {error}", path.display()))
}

#[test]
fn the_fixture_is_the_one_this_crate_implements() {
    let vectors = vectors();
    assert_eq!(vectors.var, ever_now_core::web_origin::ORIGIN_VAR);
    assert_eq!(vectors.default_origin, DEFAULT_ORIGIN);
    assert_eq!(resolve_origin(None).as_deref(), Ok(DEFAULT_ORIGIN));
}

#[test]
fn every_accepted_vector_normalises_to_its_stated_origin_and_digest() {
    let vectors = vectors();
    // The count is asserted so a fixture that lost its entries — or a filter that skipped them —
    // cannot leave this test green with nothing to do.
    assert!(
        vectors.accepted.len() >= 7,
        "the accepted vectors shrank to {}; a suite with nothing to judge is not a passing suite",
        vectors.accepted.len()
    );
    for vector in &vectors.accepted {
        let got =
            normalise_origin(&vector.raw).unwrap_or_else(|error| panic!("{}: {error}", vector.why));
        assert_eq!(got, vector.origin, "{}", vector.why);
        assert_eq!(origin_digest(&got), vector.digest, "{}", vector.why);
    }
}

#[test]
fn every_refused_vector_is_refused_with_the_stated_sentence() {
    let vectors = vectors();
    assert!(
        vectors.refused.len() >= 9,
        "the refused vectors shrank to {}; the negatives are the half that matters",
        vectors.refused.len()
    );
    for vector in &vectors.refused {
        let error = normalise_origin(&vector.raw)
            .expect_err(&format!("{}: this value was ACCEPTED", vector.why));
        assert_eq!(error, vector.error, "{}", vector.why);
    }
}

/// The control for the suite above.
///
/// Every refusal assertion would also pass against a validator that refused everything, and such
/// a validator would take both binaries down at boot. So at least one accepted vector must come
/// back accepted, asserted separately and by name.
#[test]
fn control_the_validator_does_not_refuse_everything() {
    let vectors = vectors();
    let production = vectors
        .accepted
        .iter()
        .find(|vector| vector.origin == "https://now.ever.co")
        .expect("the production origin is a vector");
    assert_eq!(
        normalise_origin(&production.raw).as_deref(),
        Ok(production.origin.as_str())
    );
}

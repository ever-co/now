// SPDX-License-Identifier: Apache-2.0
//! **The document describes every route the router mounts, and nothing else** (spec 020 US1).
//!
//! # The row's named control, and why it is the whole test
//!
//! *"The document round-trips every route AND an unregistered route makes it fail."* Without the
//! second half the first passes on an empty document — a file with `paths: {}` trivially contains
//! no route the router does not mount, and a check that only asks "is everything covered" is
//! satisfied by covering nothing. So the comparison is asserted in **both** directions, and then
//! the comparison function itself is run against a doctored input and required to object.
//!
//! # Why this parses `lib.rs` rather than asking the router
//!
//! Axum's `Router` does not expose its route table, and the alternative — a second table that the
//! router is built from — is a refactor of the most central file in the crate for the sake of a
//! test. The router's own `.route(…)` literals ARE the authority, and reading them is exactly what
//! `apps/web/src/docs-api-coverage.test.ts` already does for `/docs/api`. Three artefacts are
//! held level with one source: the router, the reference page, and this document.
//!
//! The parse is deliberately simple, and the simplicity is guarded: the first assertion pins a
//! FLOOR on how many routes it found. A regex that silently matched nothing is the classic way a
//! guard like this reports success over an empty set, and it is the failure this file would be
//! least able to notice about itself.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "assertions in tests are the point"
)]

use std::collections::BTreeSet;

use ever_now_api::openapi::{OPERATIONS, document};

/// The router's source, read at compile time so this test cannot be run against a different tree.
const ROUTER: &str = include_str!("../src/lib.rs");

/// Below this, assume the parse broke rather than that the API shrank.
///
/// A floor rather than an equality so adding a route does not fail an
/// unrelated test — the two-way comparison below is what catches an unlisted one.
const MINIMUM_ROUTES: usize = 60;

/// Every path literal `lib.rs` hands to `.route`, with the one nest prefix applied.
///
/// `/sse` is mounted inside a `realtime` router that the site nests at `/rt`, so the address a
/// caller uses is `/rt/sse`. The single nest is hard-coded, exactly as the TypeScript guard does:
/// one special case with a comment is easier to trust than a Rust parser that is wrong in a way
/// nobody notices.
///
/// `/v1/staff` is nested from `staff.rs` and mounted only where a second factor can be verified
/// (D97 §1), so it is deliberately outside this comparison — a document that listed routes half
/// the deployments do not serve would send an operator to a 404 that is not a bug.
fn mounted() -> BTreeSet<(String, String)> {
    let mut found = BTreeSet::new();
    // rustfmt puts every element of these builder chains on its own line at one indent, so the
    // chain splits cleanly on that boundary and each piece carries one route and its methods.
    for element in ROUTER.split("\n        .") {
        let Some(rest) = element.strip_prefix("route(") else {
            continue;
        };
        let Some(path) = between_quotes(rest) else {
            continue;
        };
        let path = if path == "/sse" {
            "/rt/sse".to_owned()
        } else {
            path
        };
        for method in ["get", "post", "put", "patch", "delete"] {
            if element.contains(&format!("{method}(")) {
                found.insert((method.to_ascii_uppercase(), path.clone()));
            }
        }
    }
    found
}

/// The first double-quoted run in `text`, or `None`.
fn between_quotes(text: &str) -> Option<String> {
    let start = text.find('"')? + 1;
    let end = text[start..].find('"')? + start;
    Some(text[start..end].to_owned())
}

/// Every (method, path) the document describes.
fn described() -> BTreeSet<(String, String)> {
    OPERATIONS
        .iter()
        .map(|operation| (operation.method.to_owned(), operation.path.to_owned()))
        .collect()
}

/// What one set has that the other does not, as a sentence a reader can act on.
fn difference(
    label: &str,
    left: &BTreeSet<(String, String)>,
    right: &BTreeSet<(String, String)>,
) -> Option<String> {
    let missing: Vec<String> = left
        .difference(right)
        .map(|(method, path)| format!("{method} {path}"))
        .collect();
    (!missing.is_empty()).then(|| format!("{label}: {}", missing.join(", ")))
}

#[test]
fn the_parse_found_the_router_rather_than_nothing() {
    let routes = mounted();
    assert!(
        routes.len() >= MINIMUM_ROUTES,
        "the router parse found {} routes, under the floor of {MINIMUM_ROUTES} — assume the parse \
         broke rather than that the API shrank, because every assertion in this file is satisfied \
         by an empty set",
        routes.len()
    );
    // A route everybody knows, so "it found SOMETHING" is not the whole of the claim.
    assert!(
        routes.contains(&("GET".to_owned(), "/healthz".to_owned())),
        "the parse did not find GET /healthz, which every deployment mounts"
    );
    assert!(
        routes.contains(&("POST".to_owned(), "/v1/my/webhooks".to_owned())),
        "the parse did not find the POST half of a route mounted with both get() and post(), so \
         it is reading paths and not methods"
    );
}

#[test]
fn the_document_describes_every_mounted_route_and_no_other() {
    let mounted = mounted();
    let described = described();

    // BOTH directions, and the second is the one that matters. A document promising a route that
    // does not exist sends an integrator to a 404 they cannot explain, and it is exactly what a
    // document maintained by good intentions eventually contains.
    let undescribed = difference("mounted but absent from the document", &mounted, &described);
    let phantom = difference("described but not mounted", &described, &mounted);

    assert!(
        undescribed.is_none() && phantom.is_none(),
        "the OpenAPI document and the router disagree.\n  {}\n  {}",
        undescribed.unwrap_or_else(|| "(every mounted route is described)".to_owned()),
        phantom.unwrap_or_else(|| "(the document names nothing unmounted)".to_owned()),
    );
}

#[test]
fn an_unmounted_route_in_the_document_fails_the_comparison() {
    // THE ROW'S NAMED CONTROL. The test above is only worth its green if it would go red, and the
    // way to know is to hand the same comparison a document that is wrong and require it to say
    // so. Without this, `the_document_describes_every_mounted_route_and_no_other` passes just as
    // happily on an empty document, an empty parse, or a comparison that compares nothing.
    let mounted = mounted();
    let mut doctored = described();
    doctored.insert(("GET".to_owned(), "/v1/this-route-does-not-exist".to_owned()));

    let phantom = difference("described but not mounted", &doctored, &mounted);
    assert!(
        phantom.is_some_and(|message| message.contains("/v1/this-route-does-not-exist")),
        "a route the router does not mount passed the comparison — the check proves nothing"
    );

    // And the other direction: a route the document forgets must also be caught.
    let mut forgetful = described();
    let dropped = ("GET".to_owned(), "/healthz".to_owned());
    forgetful.remove(&dropped);
    let undescribed = difference("mounted but absent", &mounted, &forgetful);
    assert!(
        undescribed.is_some_and(|message| message.contains("/healthz")),
        "a mounted route missing from the document passed the comparison"
    );
}

#[test]
fn the_document_is_a_well_formed_openapi_file() {
    let value = document("test-build", "https://now.ever.test");

    assert_eq!(value["openapi"], "3.1.0");
    assert_eq!(value["info"]["version"], "test-build");
    assert_eq!(value["servers"][0]["url"], "https://now.ever.test");

    let paths = value["paths"].as_object().expect("a paths object");
    assert!(
        paths.len() >= MINIMUM_ROUTES - 10,
        "the document has {} paths, which is fewer than the route count can explain",
        paths.len()
    );

    // Every operation carries the three things a reader needs and a generator reads.
    for (path, item) in paths {
        let methods = item.as_object().expect("a path item");
        assert!(!methods.is_empty(), "{path} has no methods");
        for (method, operation) in methods {
            assert!(
                operation["summary"].as_str().is_some_and(|s| !s.is_empty()),
                "{method} {path} has no summary"
            );
            assert!(
                operation["x-ever-now-auth"]
                    .as_str()
                    .is_some_and(|auth| matches!(
                        auth,
                        "none"
                            | "session"
                            | "session-or-key"
                            | "key"
                            | "signature"
                            | "session-or-workspace"
                    )),
                "{method} {path} has no recognised credential: {:?}",
                operation["x-ever-now-auth"]
            );
        }
    }

    // Two routes mounted on one path must both appear, or a generator builds a client that can
    // read an operator's webhooks and not register one.
    let webhooks = paths["/v1/my/webhooks"].as_object().expect("the desk");
    assert!(
        webhooks.contains_key("get") && webhooks.contains_key("post"),
        "a path with two methods lost one of them: {webhooks:?}"
    );
}

#[test]
fn the_document_says_out_loud_what_it_does_not_describe() {
    let value = document("test-build", "https://now.ever.test");

    // A reader who fetched this file and never opened our source is exactly the reader who needs
    // to know the schemas are absent on purpose. If this ever becomes `true`, it is because the
    // schemas are generated from the types that serialise them — not because somebody wrote some.
    assert_eq!(value["x-ever-now-schemas"]["described"], false);
    assert!(
        value["x-ever-now-schemas"]["why"]
            .as_str()
            .is_some_and(|why| why.contains("generated")),
        "the document does not say why its schemas are absent"
    );
    assert_eq!(
        value["x-ever-now-schemas"]["reference"], "https://now.ever.test/docs/api",
        "the pointer to the human reference must follow the origin it was built for"
    );
}

/// The version the SDK snapshot is written with — fixed, so the file does not change per build.
const SDK_SNAPSHOT_VERSION: &str = "snapshot";

/// The origin the SDK snapshot is written with. `.invalid` is reserved and resolves nowhere: a client
/// is always given its own `baseUrl`, and a real host here would read as a default to call.
const SDK_SNAPSHOT_ORIGIN: &str = "https://ever.example.invalid";

/// **The TypeScript client's copy of this document is this document.**
///
/// `packages/runtime/api-client/openapi.json` is what `tools/sdk/generate.mjs` builds the client
/// from, and the client's own `test/generated.test.ts` holds the generated file level with it. This
/// holds the snapshot level with the table above, so a route added to the router without refreshing
/// the client fails here, in CI, instead of shipping a client that cannot call it.
///
/// Compared as JSON values rather than bytes: the file is formatted by whatever wrote it, and a
/// formatting difference is not a drift. To refresh after changing the table:
/// `EVER_NOW_WRITE_SDK_SNAPSHOT=1 cargo test -p ever-now-api --test openapi`, then
/// `node tools/sdk/generate.mjs`.
#[test]
fn the_sdk_snapshot_is_this_document() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../packages/runtime/api-client/openapi.json");
    let expected = document(SDK_SNAPSHOT_VERSION, SDK_SNAPSHOT_ORIGIN);
    if std::env::var_os("EVER_NOW_WRITE_SDK_SNAPSHOT").is_some() {
        let text = serde_json::to_string_pretty(&expected).expect("the document serialises");
        std::fs::write(&path, format!("{text}\n")).expect("the snapshot is writable");
    }
    let committed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("the SDK snapshot exists"))
            .expect("the SDK snapshot is JSON");
    assert_eq!(
        committed, expected,
        "packages/runtime/api-client/openapi.json is not the router's document — refresh it and \
         regenerate the client (see this test's doc comment)"
    );
    // The control: the snapshot is the populated document, not two empty objects agreeing.
    assert!(
        committed
            .pointer("/paths/~1v1~1profiles~1{handle}~1share-kit/get")
            .is_some(),
        "the snapshot does not describe a route the router mounts"
    );
}

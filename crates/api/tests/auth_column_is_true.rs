// SPDX-License-Identifier: Apache-2.0
//! **The credential the document publishes must be the credential the code accepts.**
//!
//! `openapi.rs` publishes an `x-ever-now-auth` member per operation, documented as the credential that
//! reaches the route. In an agent-first market it is the one machine-readable authority claim in
//! the whole document, and it is the field an integrator branches on: a client told `session` will
//! not bother sending its API key.
//!
//! Nothing checked it. `tests/openapi.rs` asserts only that the value is one of five valid tokens,
//! and the two-way router test compares method and path. So the column could say anything, and it
//! drifted: the table contradicted itself in place — `GET /v1/my/wallet` and `GET /v1/my/payouts`
//! are gated by the same helper and published different values, so at least one was false before
//! anybody wrote a line of this test.
//!
//! # What decides the answer
//!
//! Not the path, not the handler's name, and above all not the published value — reading that
//! would make this circular and it would pass on whatever is there. What decides it is **which
//! auth helper the handler reaches**:
//!
//! - [`REFUSES_KEY`] — `console_account`, `console_actor`, `refuse_key`. A signed-in person only.
//!   `console_account`'s own doc calls its callers "the console-only closed list": key management,
//!   spend-control changes, payout destinations, and the identity a seller trades under.
//! - [`ACCEPTS_EITHER`] — `request_account`, `request_actor`, `session_only`. A session cookie or
//!   an API key, indifferently. 🛑 `session_only` is the trap in this whole area: it delegates to
//!   `request_account` and does **not** refuse a key, despite the name.
//! - neither — the handler reads no credential at all.
//!
//! The search is the handler's own body plus local helpers in the SAME module that it calls —
//! two hops, one module. That is how these handlers are written (`answering_buyer` in `slots.rs`
//! is the pattern), and a wider closure inside one crate reaches nearly everything: it would
//! conclude the Stripe webhooks accept a session cookie.
//!
//! # The two ways this test could be worthless, and what stops each
//!
//! **It could resolve nothing and pass.** A parser that matches no routes makes every assertion
//! vacuously true, which is exactly how a scanner "passes" on a tree it never walked. So the
//! counts are assertions: every operation in the document must be matched to a mounted route, and
//! every mounted route must resolve to a handler whose body was found. An unresolvable route fails
//! the test rather than being skipped.
//!
//! **It could be lenient where it cannot decide.** A route that reaches no auth helper is
//! published `none` and nothing else. If a capability token in the query or body is doing the
//! authorising instead — as it is on the checkout lane — then `none` is the honest credential and
//! the token belongs in the DESCRIPTION, where a reader will see it. Publishing `session-or-key`
//! for a route that reads neither is the failure this refuses: a generated client sends a Bearer
//! key, the route ignores it, and the 404 that follows looks like a missing resource.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "assertions in tests are the point"
)]

use std::collections::BTreeMap;

const ROUTER: &str = include_str!("../src/lib.rs");
const OPENAPI: &str = include_str!("../src/openapi.rs");

/// Every module the router routes into. Listed rather than globbed because `include_str!` takes a
/// literal — and because a module that vanishes should break the build here rather than silently
/// take its routes out of this test's reach.
const MODULES: &[(&str, &str)] = &[
    ("activity", include_str!("../src/activity.rs")),
    ("auth", include_str!("../src/auth.rs")),
    ("avatars", include_str!("../src/avatars.rs")),
    ("board", include_str!("../src/board.rs")),
    ("boards", include_str!("../src/boards.rs")),
    ("checkout", include_str!("../src/checkout.rs")),
    ("claims", include_str!("../src/claims.rs")),
    ("feedback", include_str!("../src/feedback.rs")),
    ("fees", include_str!("../src/fees.rs")),
    ("gauzy", include_str!("../src/gauzy.rs")),
    ("keys", include_str!("../src/keys.rs")),
    ("market", include_str!("../src/market.rs")),
    ("meter", include_str!("../src/meter.rs")),
    ("mcp", include_str!("../src/mcp.rs")),
    ("moderation", include_str!("../src/moderation.rs")),
    ("my", include_str!("../src/my.rs")),
    ("og", include_str!("../src/og.rs")),
    ("openapi", include_str!("../src/openapi.rs")),
    ("payouts", include_str!("../src/payouts.rs")),
    ("profiles", include_str!("../src/profiles.rs")),
    ("providers", include_str!("../src/providers.rs")),
    ("purchases", include_str!("../src/purchases.rs")),
    ("relay", include_str!("../src/relay.rs")),
    ("search", include_str!("../src/search.rs")),
    (
        "seller_workspace",
        include_str!("../src/seller_workspace.rs"),
    ),
    (
        "seller_workspace::payees",
        include_str!("../src/seller_workspace/payees.rs"),
    ),
    (
        "seller_workspace::readback",
        include_str!("../src/seller_workspace/readback.rs"),
    ),
    (
        "seller_workspace::trials",
        include_str!("../src/seller_workspace/trials.rs"),
    ),
    (
        "seller_workspace::usage",
        include_str!("../src/seller_workspace/usage.rs"),
    ),
    ("settings", include_str!("../src/settings.rs")),
    ("sellers", include_str!("../src/sellers.rs")),
    ("sign_in", include_str!("../src/sign_in.rs")),
    ("slots", include_str!("../src/slots.rs")),
    ("sse", include_str!("../src/sse.rs")),
    ("trials", include_str!("../src/trials.rs")),
    ("wallet", include_str!("../src/wallet.rs")),
    ("webhook_desk", include_str!("../src/webhook_desk.rs")),
    ("webhooks", include_str!("../src/webhooks.rs")),
    ("lib", ROUTER),
];

/// Helpers that refuse an API key: a signed-in person, or nobody.
///
/// `console_person` and `signed_in_person` are the seller workspace's (spec 034): its resolver
/// takes a session or a workspace credential, and these two refuse the credential, so a route that
/// reaches one of them is reached by a person's session only.
const REFUSES_KEY: &[&str] = &[
    "console_account",
    "console_actor",
    "refuse_key",
    "console_person",
    "signed_in_person",
];

/// The seller workspace's resolver (spec 034): a member's session or a `ever_now_ws_` credential, and
/// never an API key. Matched as the call the handlers make, so the name alone in prose is not a hit.
const SESSION_OR_WORKSPACE: &[&str] = &["resolve(&state, &headers)"];

/// Helpers that accept a session cookie or an API key, indifferently.
const ACCEPTS_EITHER: &[&str] = &["request_account", "request_actor", "session_only"];

/// A webhook proves itself with a signature rather than a credential.
///
/// The verification itself lives in the notify plugin rather than in this crate, so the marker is
/// the CALL that hands the delivery over — `notifications::receive`, which is documented in
/// `webhooks.rs` as answering "400 when the signature does not verify". Looking for the
/// verification here instead would find nothing and quietly call these routes credential-free.
const SIGNATURE: &[&str] = &[
    "notifications::receive",
    "verify_signature",
    "construct_event",
];

/// Strip line and block comments, so a helper NAMED in prose is not mistaken for one CALLED.
///
/// This file's own module doc names every helper it looks for, which is exactly the accident this
/// prevents — and `slots.rs` discusses `request_account` in a comment beside a handler that does
/// not call it.
fn without_comments(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let bytes = source.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i..].starts_with(b"//") {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if bytes[i..].starts_with(b"/*") {
            i += 2;
            while i < bytes.len() && !bytes[i..].starts_with(b"*/") {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
        } else {
            out.push(bytes[i] as char);
            i += 1;
        }
    }
    out
}

/// Every `fn name` in every module, keyed by `(module, name)` and mapped to its body text.
///
/// The module is part of the key so a local helper is resolved within its own file. Two modules
/// may each define a `place` or a `list`, and merging those bodies would let one module's
/// authorisation vouch for another module's route — which is the direction that hides a defect,
/// not the direction that invents one.
fn bodies() -> BTreeMap<(String, String), String> {
    let mut map: BTreeMap<(String, String), String> = BTreeMap::new();
    for (module, source) in MODULES {
        let clean = without_comments(source);
        // EVERY function start, in ONE position-ordered pass. Collecting per-marker instead —
        // all the `pub async fn`, then all the `fn` — slices each chunk to the next start OF
        // THAT MARKER, so a public handler swallows every private helper between it and the next
        // public one and inherits their calls. That is not a near-miss: it decided `auth::login`
        // requires a credential, which would be a login nobody could reach.
        let mut starts: Vec<(usize, String)> = Vec::new();
        for (at, _) in clean.match_indices("fn ") {
            // A definition, not a call or a type: preceded by whitespace, and the name after it
            // runs to an opening paren or a generic.
            if at > 0 && !clean.as_bytes()[at - 1].is_ascii_whitespace() {
                continue;
            }
            let name: String = clean[at + 3..]
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if name.is_empty() {
                continue;
            }
            let after = clean[at + 3 + name.len()..].trim_start();
            if !after.starts_with('(') && !after.starts_with('<') {
                continue;
            }
            starts.push((at, name));
        }
        for (n, (at, name)) in starts.iter().enumerate() {
            let stop = starts.get(n + 1).map_or(clean.len(), |(next, _)| *next);
            map.entry(((*module).to_owned(), name.clone()))
                .or_default()
                .push_str(&clean[*at..stop]);
        }
    }
    map
}

/// Whether `body` CALLS `name`, as opposed to merely containing those letters.
///
/// The boundary is the whole point. Matching `"{name}("` as a bare substring makes the function
/// `me` a match for every `Some(` in the crate — and `auth::me` reads a credential, so every
/// handler that unwraps an Option was judged to require one. That is how this test first
/// concluded that `POST /v1/auth/login` needs a session: a login nobody could reach.
fn calls(body: &str, name: &str) -> bool {
    let needle = format!("{name}(");
    body.match_indices(&needle).any(|(at, _)| {
        at == 0 || {
            let before = body.as_bytes()[at - 1];
            !before.is_ascii_alphanumeric() && before != b'_'
        }
    })
}
/// The credential a handler accepts, from its own body and the local helpers it calls.
///
/// Two hops and one module, deliberately. Handlers here authorise in exactly two shapes — an
/// auth helper called directly, or a local helper in the same file that calls one, which is what
/// `answering_buyer` is in `slots.rs`. Following further, or across modules, makes the reachable
/// set nearly the whole crate, and the checker would conclude that the Stripe webhooks accept a
/// session. A checker that convicts the innocent teaches its reader to add
/// exemptions, and an allowlist is the hole every checker like this eventually dies through.
///
/// Returns `None` when nothing in reach reads a credential.
fn credential_of(
    module: &str,
    handler: &str,
    bodies: &BTreeMap<(String, String), String>,
) -> Option<&'static str> {
    let own = bodies.get(&(module.to_owned(), handler.to_owned()))?;

    // The handler, plus every function defined in the SAME module whose name it calls.
    let mut texts = vec![own.as_str()];
    for ((candidate_module, candidate_name), body) in bodies {
        if candidate_module != module || candidate_name == handler {
            continue;
        }
        if calls(own, candidate_name) {
            texts.push(body.as_str());
        }
    }

    let reaches = |markers: &[&str]| {
        texts
            .iter()
            .any(|text| markers.iter().any(|marker| text.contains(marker)))
    };

    // A route that refuses a key is narrower than one that takes either, so the refusal wins
    // where both appear: `console_account` itself calls `refuse_key` and reaches `request_actor`.
    if reaches(REFUSES_KEY) {
        Some("session")
    } else if reaches(SESSION_OR_WORKSPACE) {
        Some("session-or-workspace")
    } else if reaches(SIGNATURE) {
        Some("signature")
    } else if reaches(ACCEPTS_EITHER) {
        Some("session-or-key")
    } else {
        None
    }
}
/// `(METHOD, path)` -> handler name, read from the router's own `.route(...)` literals.
fn mounted() -> BTreeMap<(String, String), (String, String)> {
    let clean = without_comments(ROUTER);
    let mut found = BTreeMap::new();
    for element in clean.split("\n        .") {
        let Some(rest) = element.strip_prefix("route(") else {
            continue;
        };
        let Some(path) = between_quotes(rest) else {
            continue;
        };
        // `/sse` is mounted under a nested router at `/rt`, the same special case
        // `tests/openapi.rs` carries.
        let path = if path == "/sse" {
            "/rt/sse".to_owned()
        } else {
            path
        };
        for method in ["get", "post", "put", "patch", "delete"] {
            let marker = format!("{method}(");
            let Some(at) = element.find(&marker) else {
                continue;
            };
            let handler: String = element[at + marker.len()..]
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == ':')
                .collect();
            let bare = handler.rsplit("::").next().unwrap_or(&handler).to_owned();
            // `get(my::overview)` names its module; `get(healthz)` is local to the router.
            let module = handler
                .rsplit_once("::")
                .map_or("lib", |(head, _)| head)
                .to_owned();
            if bare.is_empty() {
                continue;
            }
            found.insert((method.to_ascii_uppercase(), path.clone()), (module, bare));
        }
    }
    found
}

/// `(METHOD, path)` -> the published `x-ever-now-auth`, read from the `op(...)` literals.
fn published() -> BTreeMap<(String, String), String> {
    let clean = without_comments(OPENAPI);
    let mut out = BTreeMap::new();
    for element in clean.split("    op(").skip(1) {
        let mut quoted = Vec::new();
        let mut rest = element;
        while let Some(value) = between_quotes(rest) {
            let at = rest.find('"').expect("a quote we just matched");
            let close = rest[at + 1..]
                .find('"')
                .expect("a closing quote we just matched");
            rest = &rest[at + close + 2..];
            quoted.push(value);
            if quoted.len() >= 8 {
                break;
            }
        }
        // METHOD, PATH, DESCRIPTION…, AUTH — the description may itself be split across quoted
        // continuations, so the AUTH is the LAST quoted value before the closing paren.
        let Some(end) = element.find("\n    )") else {
            continue;
        };
        let inside = &element[..end];
        let values: Vec<String> = quoted
            .into_iter()
            .filter(|v| inside.contains(v.as_str()))
            .collect();
        if values.len() < 3 {
            continue;
        }
        let method = values[0].clone();
        let path = values[1].clone();
        let auth = values.last().expect("a non-empty list").clone();
        out.insert((method, path), auth);
    }
    out
}

fn between_quotes(text: &str) -> Option<String> {
    let start = text.find('"')?;
    let rest = &text[start + 1..];
    let end = rest.find('"')?;
    Some(rest[..end].to_owned())
}

#[test]
fn the_published_credential_is_the_one_the_code_accepts() {
    let routes = mounted();
    let doc = published();
    let bodies = bodies();

    // THE CONTROLS, before any comparison. Each of these would otherwise let the test pass by
    // resolving nothing.
    assert!(
        routes.len() >= 70,
        "the router parser found only {} routes; it is matching nothing and every assertion below \
         would be vacuous",
        routes.len()
    );
    assert!(
        doc.len() >= 70,
        "the document parser found only {} operations; same problem",
        doc.len()
    );
    assert!(
        bodies.len() >= 200,
        "only {} function bodies were collected; the module list or the extractor is broken",
        bodies.len()
    );

    let mut unresolved = Vec::new();
    let mut wrong = Vec::new();

    for ((method, path), auth) in &doc {
        let Some((module, handler)) = routes.get(&(method.clone(), path.clone())) else {
            // tests/openapi.rs already owns "the document describes every mounted route and no
            // other", so a miss here means THAT test is also failing and this one should say so
            // rather than quietly skip the row.
            unresolved.push(format!("{method} {path}: the router mounts no such route"));
            continue;
        };
        if !bodies.contains_key(&(module.clone(), handler.clone())) {
            unresolved.push(format!(
                "{method} {path}: handler `{module}::{handler}` has no body in the module list"
            ));
            continue;
        }
        let actual = credential_of(module, handler, &bodies).unwrap_or("none");
        if actual != auth {
            wrong.push(format!(
                "{method} {path}\n      published: {auth}\n      accepts:   {actual}   (handler `{module}::{handler}`)"
            ));
        }
    }

    assert!(
        unresolved.is_empty(),
        "{} operation(s) could not be resolved to a handler, so their credential was never \
         checked:\n  {}",
        unresolved.len(),
        unresolved.join("\n  ")
    );

    assert!(
        wrong.is_empty(),
        "{} operation(s) publish a credential the code does not enforce.\n\n  {}\n\n\
         `x-ever-now-auth` is the one machine-readable authority claim in the document and an \
         integrator branches on it. Fix the published value, or the handler, but they may not \
         disagree.\n\n\
         Reminder: `session_only` does NOT refuse an API key — it delegates to `request_account`. \
         Only `console_account`, `console_actor` and `refuse_key` do.\n\
         A route that reads no credential is `none`; if a capability token authorises it instead, \
         `none` is still the honest value and the token belongs in the description.",
        wrong.len(),
        wrong.join("\n\n  ")
    );
}

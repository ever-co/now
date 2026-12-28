// SPDX-License-Identifier: Apache-2.0
//! **The badge says the same thing in both representations**.
//!
//! `/badge/{handle}.svg` is an image a seller pastes on their own site; `/badge/{handle}.json` is
//! the shields.io *endpoint* payload that lets a README draw the same badge in the style its other
//! twelve shields already use. One badge, two representations, and exactly one way for this to go
//! wrong: they stop agreeing.
//!
//! # Why one test and not two
//!
//! This is the row's named control, and the reason it is a single test is the whole of its value.
//! Two tests — "the SVG shows the price" and "the JSON shows the price" — would each read one
//! surface, pass, and say nothing about the other. The failure this row is about is the *pair*
//! disagreeing, and a pair can only be checked by something holding both at once.
//!
//! So every assertion below renders both from the SAME [`Badge`] and compares them to each other
//! rather than to a literal. A test that compared each to its own expected string would go green
//! the day somebody changed one of them and updated its literal — which is precisely the edit that
//! breaks a seller's README while their own site still looks right.
//!
//! # Why this needs no database
//!
//! The status line is decided in `crates/api/src/og.rs::badge_status` and handed to both
//! renderers; what is under test here is that the two renderers, given one status, emit one
//! number. `crates/api` owns the route-level half (`.json` is served, `.png` 404s) and
//! `apps/web/e2e/badge.spec.ts` owns the live one.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "assertions in tests are the point"
)]

use ever_now_plugin_share::badge::{Badge, render_badge, shields_badge};

/// The prices and states a badge actually carries, including the two that are not money.
const STATUSES: &[&str] = &[
    "$70.00",
    "bid $1,200.00",
    "live auction",
    "book time",
    "profile live",
    "paused",
    "1250.00 EUR",
];

#[test]
fn the_json_carries_the_same_message_the_svg_draws() {
    for status in STATUSES {
        let badge = Badge {
            handle: "alice",
            status,
        };
        let svg = render_badge(&badge);
        let json = shields_badge(&badge);

        // THE CONTROL, first: the number is really in the image. Every assertion after this one is
        // about the two agreeing, and "they agree" is satisfied perfectly by two empty strings.
        assert!(
            svg.contains(&json.message),
            "the SVG does not draw the message the JSON promises\n  json: {}\n  svg:  {svg}",
            json.message,
        );
        assert!(
            !json.message.is_empty(),
            "the JSON message is empty for status {status:?} — the agreement above is vacuous"
        );
        assert_eq!(
            json.message, *status,
            "the JSON altered a status that fits well inside the clamp"
        );
    }
}

#[test]
fn a_long_status_is_clamped_identically_on_both() {
    // Longer than `STATUS_MAX_CHARS`, so the SVG shortens it. If the JSON did not, a README would
    // quote a price the seller's own site does not — the exact drift this row exists to prevent,
    // and the one a length limit on one side only is most likely to introduce.
    let status = "live auction — next bid $1,200,000.00";
    let badge = Badge {
        handle: "alice",
        status,
    };
    let svg = render_badge(&badge);
    let json = shields_badge(&badge);

    assert!(
        json.message.chars().count() < status.chars().count(),
        "the JSON did not clamp a long status at all: {:?}",
        json.message
    );
    assert!(
        svg.contains(&json.message),
        "the two clamped differently\n  json: {}\n  svg:  {svg}",
        json.message
    );
}

#[test]
fn the_payload_is_a_shields_endpoint_response() {
    let json = shields_badge(&Badge {
        handle: "alice",
        status: "$70.00",
    });
    let value = serde_json::to_value(&json).expect("serialise");

    // shields.io refuses a payload without `schemaVersion: 1` and renders an error badge in its
    // place — on somebody else's README, where we would never see it. Asserted on the SERIALISED
    // form, because the field names are what shields.io reads and a `#[serde(rename)]` that was
    // dropped would still compile and still pass a test written against the struct.
    assert_eq!(value["schemaVersion"], 1);
    assert_eq!(value["label"], "ever now");
    assert_eq!(value["message"], "$70.00");
    // Hex WITHOUT the `#`: shields.io reads `#4f8cff` as a named colour, fails to find it, and
    // silently falls back to grey — a badge that renders, looks deliberate, and is wrong.
    for key in ["color", "labelColor"] {
        let colour = value[key].as_str().unwrap_or_default();
        assert!(
            !colour.starts_with('#'),
            "{key} carries a leading # that shields.io will not parse: {colour:?}"
        );
        assert!(
            colour.len() == 6 && colour.chars().all(|c| c.is_ascii_hexdigit()),
            "{key} is not a six-digit hex colour: {colour:?}"
        );
    }
    assert_eq!(
        value["cacheSeconds"], 300,
        "the JSON's cache window must match the SVG's max-age, or one surface quotes a staler \
         price than the other for a reason no reader could discover"
    );
}

#[test]
fn the_colours_are_the_ones_the_svg_paints() {
    let badge = Badge {
        handle: "alice",
        status: "$70.00",
    };
    let svg = render_badge(&badge);
    let json = shields_badge(&badge);

    // The SVG writes `#4f8cff`; the JSON writes `4f8cff`. Same constant, two spellings, and this
    // is what holds them together — a badge drawn by shields.io in a different blue from the one
    // on the seller's own site is two products as far as a reader is concerned.
    for colour in [&json.color, &json.label_color] {
        assert!(
            svg.contains(&format!("#{colour}")),
            "the SVG does not paint #{colour}, which the JSON asks shields.io for:\n{svg}"
        );
    }
}

#[test]
fn hostile_text_cannot_reach_a_readme_through_the_json() {
    // The SVG escapes because it is a document. The JSON escapes because `serde_json` does, and
    // this asserts that rather than assuming it: shields.io draws `message` as text, so a payload
    // that broke out of its string would be our bytes in somebody else's page.
    let badge = Badge {
        handle: "alice",
        status: "\"><script>alert(1)</script>",
    };
    let clamped = shields_badge(&badge).message;
    let text = serde_json::to_string(&shields_badge(&badge)).expect("serialise");

    // The assertion is a ROUND TRIP, not a substring search, and the difference is the test.
    // `\"><script>` appears in correctly escaped output too — the backslash is right there in
    // front of it — so a grep for it fails on a payload that is perfectly safe. What actually
    // matters is whether the quote closed the string early, and the only instrument that answers
    // that is a parser.
    let parsed: serde_json::Value = serde_json::from_str(&text)
        .expect("the payload did not parse — something in the message closed its string early");
    assert_eq!(
        parsed["message"].as_str(),
        Some(clamped.as_str()),
        "the message did not survive the round trip intact: {text}"
    );
    // THE CONTROL: the text was CARRIED and escaped rather than silently dropped. A round trip
    // is satisfied perfectly by an empty string on both sides.
    assert!(
        parsed["message"]
            .as_str()
            .is_some_and(|m| m.contains("script")),
        "the hostile text was dropped rather than escaped: {text}"
    );
}

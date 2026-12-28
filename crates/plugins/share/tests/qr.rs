// SPDX-License-Identifier: Apache-2.0
//! The QR renderer, held to the two things a share panel actually depends on.
//!
//! # What is worth asserting, and what is not
//!
//! Not "the encoder encodes" — `qrcode` has its own suite and re-testing it here would be a test
//! of somebody else's crate. What this file guards is the layer written in this repository, and
//! it is exactly two claims:
//!
//!  1. **Nothing in the emitted SVG reaches outside the document.** The share panel's whole
//!     promise is that no request leaves the origin, and an `<image>`, a `<use href>`, a
//!     `@font-face`, a `<script>` or a `url(...)` in that markup would break it silently: the
//!     panel would still render, the QR would still scan, and the request would only show up in
//!     somebody's network tab. This is the assertion that cannot be made anywhere else.
//!  2. **The quiet zone survives.** Four modules of margin are required by the specification, and
//!     a code without them is one a scanner may simply fail to find — a failure that looks like
//!     "the camera did not work" rather than like a bug.
//!
//! Every assertion carries a control, because both claims are satisfied by rendering nothing at
//! all: an empty SVG has no external reference and no missing quiet zone.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "assertions in tests are the point"
)]

use ever_now_plugin_share::qr::render_qr_svg;

/// The shapes that would make a "self-contained" SVG reach the network.
const OUTWARD: [&str; 7] = [
    "<image",
    "<use",
    "href=",
    "xlink",
    "@font-face",
    "url(",
    "<script",
];

#[test]
fn the_svg_reaches_nothing_outside_itself() {
    let rendered = render_qr_svg("https://now.ever.co/maya").expect("a URL encodes");

    for shape in OUTWARD {
        assert!(
            !rendered.svg.contains(shape),
            "the QR SVG contains `{shape}`, which can reach off-origin:\n{}",
            rendered.svg
        );
    }

    // THE CONTROL: it drew something. Every assertion above is true of an empty string, and an
    // empty string is exactly what a broken renderer returns.
    assert!(
        rendered.svg.contains("<path d=\"M"),
        "no modules were drawn at all: {}",
        rendered.svg
    );
    assert!(rendered.modules >= 21, "a QR is at least 21 modules a side");
}

#[test]
fn the_quiet_zone_is_four_modules_on_every_side() {
    let rendered = render_qr_svg("https://now.ever.co/maya").expect("a URL encodes");
    let side = rendered.modules + 8;
    assert!(
        rendered
            .svg
            .contains(&format!("viewBox=\"0 0 {side} {side}\"")),
        "the viewBox does not carry the quiet zone: {}",
        rendered.svg
    );

    // No module may be drawn inside the margin. The path's coordinates start at `M<x> <y>`, and
    // both must be at least 4 and less than modules + 4.
    let quiet = 4;
    let limit = rendered.modules + quiet;
    let path = rendered
        .svg
        .split("d=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("a path");
    let mut checked = 0;
    for subpath in path.split('M').skip(1) {
        let (x, rest) = subpath.split_once(' ').expect("an x and a y");
        let y: String = rest.chars().take_while(char::is_ascii_digit).collect();
        let x: usize = x.parse().expect("an x");
        let y: usize = y.parse().expect("a y");
        assert!(
            x >= quiet && y >= quiet && x < limit && y < limit,
            "a module at ({x},{y}) is inside the quiet zone or outside the code"
        );
        checked += 1;
    }

    // THE CONTROL, again: a path with no subpaths passes the loop above without executing it.
    assert!(checked > 20, "only {checked} module runs were drawn");
}

#[test]
fn two_different_payloads_are_two_different_codes() {
    // The one property a caller relies on that has nothing to do with markup: the code is OF the
    // data. A renderer that ignored its argument would pass both tests above.
    let one = render_qr_svg("https://now.ever.co/maya").expect("encodes");
    let other = render_qr_svg("https://now.ever.co/ivan").expect("encodes");
    assert_ne!(one.svg, other.svg, "two different URLs drew the same code");

    // And it is deterministic, which is what lets the panel be cached and diffed.
    let again = render_qr_svg("https://now.ever.co/maya").expect("encodes");
    assert_eq!(one.svg, again.svg, "the same URL drew two different codes");
}

#[test]
fn nothing_and_too_much_are_refused_with_a_sentence() {
    let empty = render_qr_svg("");
    assert!(empty.is_err(), "an empty payload produced a QR code");

    // A payload no QR version can hold. The refusal is a sentence rather than a panic, because a
    // caller handing this in has made a mistake it can act on.
    let huge = "x".repeat(8_000);
    let refused = render_qr_svg(&huge);
    assert!(refused.is_err(), "8,000 bytes fitted into a QR code");

    // THE CONTROL: the boundary is real, not "everything fails". A long but legal payload works.
    let long = format!("https://now.ever.co/{}", "a".repeat(200));
    assert!(
        render_qr_svg(&long).is_ok(),
        "a 200-character handle URL was refused, so the limit is not where it should be"
    );
}

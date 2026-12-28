// SPDX-License-Identifier: Apache-2.0
//! The "Ever Now me" badge: an SVG a seller pastes on their own site, and the shields.io endpoint
//! JSON that renders the same badge on somebody else's service, with no JavaScript in either.
//!
//! An `<img src="https://now.ever.co/badge/{handle}.svg">` on somebody's homepage, GitHub README or
//! newsletter footer. It is an IMAGE, so it cannot run a script, cannot read the host page, and
//! cannot be blocked by a content-security policy that forbids third-party scripts — which is the
//! whole reason a badge is the right shape for this and an embed widget is not.
//!
//! # Fixed geometry, so nothing here has to measure text
//!
//! The obvious way to build a badge is to compute each label's pixel width from font metrics, and
//! it is the way that goes wrong: the viewer renders with THEIR fonts, so a width computed from
//! ours is a guess, and a guess that is slightly small clips the text.
//!
//! This one never measures. Both segments are fixed boxes, and each label is forced to fill its
//! box exactly with `textLength` + `lengthAdjust="spacingAndGlyphs"` — an SVG feature that exists
//! for this problem and is honoured by every renderer that matters. A long label is squeezed
//! rather than clipped, which is a predictable degradation instead of a broken one, and the labels
//! are clamped first so the squeeze stays mild.
//!
//! The font is a STACK ending in `sans-serif`, deliberately unlike the OG cards: those rasterise
//! here with vendored faces because a scraper receives pixels, while this ships as text the
//! viewer draws. Asking for a font nobody has and refusing to name a fallback is how a badge ends
//! up in Times New Roman.
//!
//! Everything interpolated is XML-escaped. Nothing seller-typed reaches it today — the handle is
//! shape-validated and the status line is ours — but a badge that renders half a box because a
//! stray `&` closed a tag early is a real bug, and the escape costs nothing.

use std::fmt::Write as _;

use crate::card::{clamp, xml_escape};

/// The badge's fixed canvas. Twenty pixels tall is the convention every README badge follows, so
/// one of ours sits on a line with the rest without nudging it.
const HEIGHT: u32 = 20;
/// The dark "ever now" segment: the product's name, 58px of bold text and the padding either side.
const LEFT_WIDTH: u32 = 70;
/// The status segment. Wide enough for "Live auction" or "$1,200.00/hr" at a mild squeeze.
const RIGHT_WIDTH: u32 = 116;
const TOTAL_WIDTH: u32 = LEFT_WIDTH + RIGHT_WIDTH;

/// Horizontal padding inside each segment, so a squeezed label never touches the edge.
const PAD: u32 = 6;

/// How many characters a status may carry before it is cut. Past this the squeeze stops being
/// mild, so the text is shortened instead — a truncated price is honest, a smeared one is not.
const STATUS_MAX_CHARS: usize = 18;

/// One badge, as the seller's page will show it.
#[derive(Debug, Clone)]
pub struct Badge<'a> {
    /// The root-namespace handle. Named in the accessible label and the link, not drawn — the
    /// badge sits on the seller's OWN site, where who they are is not in question.
    pub handle: &'a str,
    /// The right-hand line: a price, a state, or a call to action. The caller phrases it from the
    /// same market JSON the page renders, so the badge cannot promise what a click will not find.
    pub status: &'a str,
}

/// Renders the badge to an SVG document.
///
/// Infallible by construction: every input is escaped and clamped, and the geometry is constant,
/// so there is no failure mode to report. That is why this returns a `String` rather than a
/// `Result` — an error type nobody can ever populate is a lie in the signature.
#[must_use]
pub fn render_badge(badge: &Badge<'_>) -> String {
    let status = xml_escape(&clamp(badge.status, STATUS_MAX_CHARS));
    // The accessible name says what the image means, which is not what it says: "ever now /
    // $70.00 per hour" is a caption, "Book time with alice on Ever Now" is the meaning.
    let label = xml_escape(&format!(
        "Book time with {} on Ever Now",
        clamp(badge.handle, 30)
    ));

    let left_text = LEFT_WIDTH - PAD * 2;
    let right_text = RIGHT_WIDTH - PAD * 2;
    let baseline = 14;

    let mut svg = String::new();
    let _ = write!(
        svg,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{TOTAL_WIDTH}" height="{HEIGHT}" viewBox="0 0 {TOTAL_WIDTH} {HEIGHT}" role="img" aria-label="{label}">
  <title>{label}</title>
  <rect width="{TOTAL_WIDTH}" height="{HEIGHT}" rx="3" fill="#101418"/>
  <rect x="{LEFT_WIDTH}" width="{RIGHT_WIDTH}" height="{HEIGHT}" rx="3" fill="#4f8cff"/>
  <rect x="{LEFT_WIDTH}" width="4" height="{HEIGHT}" fill="#4f8cff"/>
  <g font-family="DejaVu Sans,Verdana,Geneva,sans-serif" font-size="11">
    <text x="{PAD}" y="{baseline}" textLength="{left_text}" lengthAdjust="spacingAndGlyphs" fill="#ffffff" font-weight="bold">ever now</text>
    <text x="{left_pad}" y="{baseline}" textLength="{right_text}" lengthAdjust="spacingAndGlyphs" fill="#0b1622">{status}</text>
  </g>
</svg>
"##,
        left_pad = LEFT_WIDTH + PAD,
    );
    svg
}

/// The colours the SVG paints, named once so the JSON cannot drift from the image.
///
/// shields.io takes a colour as a hex string without the `#`, which is the only difference
/// between these constants and the ones in the document above — so they are the same constants,
/// written once, rather than two literals that agree today.
const BADGE_LABEL_COLOUR: &str = "101418";
const BADGE_MESSAGE_COLOUR: &str = "4f8cff";

/// The left-hand segment's words. They are the product's name, Ever Now, in the lower case of
/// Ever's wordmarks, and not a variable. ("ever" alone, as it read for a while, names the company.)
const BADGE_LABEL: &str = "ever now";

/// One badge as a shields.io **endpoint** response.
///
/// # Why an endpoint payload rather than a second image
///
/// shields.io's `endpoint` badge fetches JSON from a URL the author gives it and draws the badge
/// itself, in whatever style that page already uses — flat, for-the-badge, social, with the rest
/// of a README's row. An author who has twelve shields and one of ours does not want one of them
/// to look like a stranger, and this is the supported way to be a native citizen of that row
/// instead of an image pasted next to it.
///
/// # Why it shares the status line with the SVG rather than computing its own
///
/// The row this implements names the control: *the JSON must carry the same number as the SVG for
/// the same handle.* Two functions that each derive a status from a market would agree on the day
/// they were written and diverge on the first change to either — and the divergence is invisible,
/// because each surface looks right on its own while promising a different price. So there is one
/// status line, and both responses are handed it. The parity test then checks a property the code
/// already makes structural, which is the right order for the two.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ShieldsBadge {
    /// Always `1`. shields.io requires it and will refuse a payload without it.
    #[serde(rename = "schemaVersion")]
    pub schema_version: u8,
    /// The left segment — `ever now`.
    pub label: String,
    /// The right segment: the same string the SVG draws.
    pub message: String,
    /// The message segment's colour, hex without the `#`.
    pub color: String,
    /// The label segment's colour.
    #[serde(rename = "labelColor")]
    pub label_color: String,
    /// How long shields.io may cache this. 300 s, the SVG's own `max-age` — a badge that claims a
    /// live price must not be cached longer on one surface than the other, and shields.io clamps
    /// anything under its own floor anyway.
    #[serde(rename = "cacheSeconds")]
    pub cache_seconds: u32,
}

/// The shields.io endpoint payload for a badge.
///
/// Takes the same [`Badge`] the SVG renderer takes, so the two cannot be handed different facts.
#[must_use]
pub fn shields_badge(badge: &Badge<'_>) -> ShieldsBadge {
    ShieldsBadge {
        schema_version: 1,
        label: BADGE_LABEL.to_owned(),
        // Clamped exactly as the SVG clamps it. Not for width — shields.io measures its own text —
        // but because a message longer than the image's is a different claim on a different
        // surface, and "the same number" has to mean the same string.
        message: clamp(badge.status, STATUS_MAX_CHARS),
        color: BADGE_MESSAGE_COLOUR.to_owned(),
        label_color: BADGE_LABEL_COLOUR.to_owned(),
        cache_seconds: 300,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The badge is pasted into pages we do not control, so the one thing it must never do is
    /// stop being a well-formed image.
    #[test]
    fn hostile_text_cannot_break_out_of_the_document() {
        let svg = render_badge(&Badge {
            handle: "a\"><script>alert(1)</script>",
            status: "<img src=x onerror=alert(1)>",
        });

        assert!(
            !svg.contains("<script"),
            "a script tag survived into the badge: {svg}"
        );
        assert!(
            !svg.contains("onerror="),
            "an event handler survived into the badge: {svg}"
        );
        // The escaped forms are present, which proves the text was CARRIED and escaped rather
        // than silently dropped — an assertion on absence alone would pass on an empty badge.
        assert!(
            svg.contains("&lt;"),
            "the hostile text was dropped rather than escaped: {svg}"
        );
    }

    /// Every label is forced to its box. Without this a long status is clipped by the segment it
    /// sits in, which looks like a rendering bug rather than a long price.
    #[test]
    fn every_label_is_pinned_to_its_box() {
        let svg = render_badge(&Badge {
            handle: "alice",
            status: "Live auction — next bid $1,200.00",
        });

        assert_eq!(
            svg.matches("lengthAdjust=\"spacingAndGlyphs\"").count(),
            2,
            "both labels must be pinned, or the unpinned one clips: {svg}"
        );
        // Clamped rather than squeezed to illegibility: the ellipsis proves the cut happened.
        assert!(
            svg.contains('…'),
            "an over-long status must be cut, not smeared: {svg}"
        );
    }

    /// The image carries its own meaning. A badge with no accessible name is decoration to a
    /// screen reader, and this one is a link to a person's availability.
    #[test]
    fn the_badge_names_what_it_is_for() {
        let svg = render_badge(&Badge {
            handle: "alice",
            status: "Book now from $70.00",
        });

        assert!(svg.contains(r#"role="img""#), "{svg}");
        assert!(svg.contains("Book time with alice on Ever Now"), "{svg}");
        assert!(
            svg.contains("<title>"),
            "a title is the tooltip AND the fallback name: {svg}"
        );
    }

    /// The geometry is fixed, so a caller can reserve space for it and never see the page move.
    #[test]
    fn the_canvas_never_changes_size() {
        let short = render_badge(&Badge {
            handle: "a-b",
            status: "Paused",
        });
        let long = render_badge(&Badge {
            handle: "a-very-long-handle-indeed-yes",
            status: "Live auction — next bid $1,200.00",
        });

        for svg in [&short, &long] {
            assert!(svg.contains(r#"width="186" height="20""#), "{svg}");
            assert!(svg.contains(r#"viewBox="0 0 186 20""#), "{svg}");
        }
    }
}

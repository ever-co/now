// SPDX-License-Identifier: Apache-2.0
//! The QR code behind a share panel, as an SVG with nothing outside it.
//!
//! # Why this draws its own SVG instead of asking `qrcode` for one
//!
//! The renderer is only asked for the module matrix. Everything the browser receives is written
//! here, and that is the point: a share panel's whole claim is that **no request leaves the
//! origin**. An SVG assembled elsewhere is an SVG whose `<image>`, `<use href>` or embedded font
//! could one day point outward, and nothing in this repository would notice — the panel would
//! still render, and the request would be a line in somebody's network tab. What is emitted here
//! is a `<path>` of rectangles and nothing else: no font, no external reference, no script.
//!
//! # Why one path rather than a rectangle per module
//!
//! A version-4 code is 33×33 and roughly half its modules are dark: about five hundred `<rect>`
//! elements, each with its own attributes. As a single path of `M x y h w v h h -w z` subpaths it
//! is several times smaller, and the share panel is inlined into a page that has a byte budget —
//! the alternative is a second request, which is the thing being avoided.
//!
//! # The quiet zone is not decoration
//!
//! Four modules of margin on every side is what the specification requires, and a scanner that
//! cannot find the code is indistinguishable from a code that was never drawn. It is included in
//! the `viewBox` rather than left to the page's CSS, because a panel that styles the SVG smaller
//! would otherwise silently eat it.

use core::fmt::Write as _;

use ever_now_core::{EverNowError, Result};
use qrcode::{EcLevel, QrCode};

/// Modules of empty space required on every side (ISO/IEC 18004 §6.3.8).
const QUIET_ZONE: usize = 4;

/// The rendered code: the SVG, and the facts a caller needs to talk about it.
#[derive(Debug, Clone)]
pub struct QrSvg {
    /// The complete `<svg>` element, self-contained and safe to inline.
    pub svg: String,
    /// Modules per side, excluding the quiet zone — 21 for version 1, 25 for version 2, and so on.
    pub modules: usize,
}

/// Renders `data` as a self-contained QR SVG.
///
/// Error correction is **medium** (≈15%): a share panel's code is read off a screen or a slide
/// rather than off a printed sticker that scuffs, and every level above M costs modules, which
/// costs either resolution or bytes.
///
/// # Errors
/// [`EverNowError::Invalid`] when `data` is empty or too long for any QR version — both are caller
/// mistakes rather than storage failures, and both are worth a sentence rather than a panic.
pub fn render_qr_svg(data: &str) -> Result<QrSvg> {
    if data.is_empty() {
        return Err(EverNowError::invalid(
            "a QR code of nothing is not a QR code",
        ));
    }
    let code =
        QrCode::with_error_correction_level(data.as_bytes(), EcLevel::M).map_err(|error| {
            EverNowError::invalid(format!("cannot encode this as a QR code: {error}"))
        })?;

    let modules = code.width();
    let side = modules + QUIET_ZONE * 2;
    let colours = code.to_colors();

    // One path, built as subpaths. Rows are scanned for RUNS of dark modules so a horizontal run
    // becomes one rectangle rather than several — on a URL-sized code that is a further third off
    // the byte count, and it changes nothing a scanner sees.
    let mut path = String::new();
    for row in 0..modules {
        let mut column = 0;
        while column < modules {
            let dark = colours[row * modules + column] == qrcode::Color::Dark;
            if !dark {
                column += 1;
                continue;
            }
            let start = column;
            while column < modules && colours[row * modules + column] == qrcode::Color::Dark {
                column += 1;
            }
            let run = column - start;
            // `write!` rather than `push_str(&format!(…))`: one allocation per run instead of two,
            // and on a version-4 code that is a few hundred of them. Writing to a String cannot
            // fail; the binding discards the Ok.
            let _ = write!(
                path,
                "M{} {}h{run}v1h-{run}z",
                start + QUIET_ZONE,
                row + QUIET_ZONE
            );
        }
    }

    // `shape-rendering="crispEdges"` because the modules are axis-aligned squares: antialiasing
    // them softens the very edges a scanner is looking for. `fill="currentColor"` so the panel's
    // own colour carries — a QR is only ever one colour on its background, and hard-coding black
    // would make it invisible in the dark theme this site defaults to.
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {side} {side}" width="{side}" height="{side}" shape-rendering="crispEdges" role="img" aria-label="QR code"><rect width="{side}" height="{side}" fill="none"/><path d="{path}" fill="currentColor"/></svg>"#
    );

    Ok(QrSvg { svg, modules })
}

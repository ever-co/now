// SPDX-License-Identifier: Apache-2.0
//! A seller's picture at the size a list draws it (spec 050 FR-010).
//!
//! A stored picture may be half a megabyte and over a thousand pixels wide; a row draws it 40 pixels
//! wide. The renderer is the card's own (`resvg`), so a small picture is the same decoding, the same
//! formats and no new dependency beyond the size reader `resvg` itself uses.

use ever_now_core::{EverNowError, Result};

use crate::card::{CardImage, base64, draw_svg, xml_escape};

/// The side of a small picture in pixels: a 40-pixel picture on a screen that draws two pixels for
/// one, and a little over.
pub const SIDE: u32 = 96;

/// How many pixels across are averaged into one. The renderer samples a few neighbours per pixel,
/// so drawing a 1,200-pixel photo straight at 96 would skip most of it and leave jagged edges.
const SAMPLES: u32 = 8;

/// The most pixels a picture may have and still be decoded here. A small file can claim to be
/// enormous, and decoding allocates what it claims.
const MAX_PIXELS: usize = 24_000_000;

/// The picture as a square PNG of [`SIDE`] pixels, cropped to its middle as a list crops it.
///
/// # Errors
/// [`EverNowError::Internal`] when the bytes cannot be decoded or claim more than the limit. The
/// caller has the stored picture to serve instead.
pub fn render_thumbnail(image: &CardImage<'_>) -> Result<Vec<u8>> {
    let size = imagesize::blob_size(image.bytes)
        .map_err(|error| EverNowError::internal(format!("the picture has no size: {error}")))?;
    if size.width.saturating_mul(size.height) > MAX_PIXELS {
        return Err(EverNowError::internal(
            "the picture has too many pixels to draw small",
        ));
    }
    let side = SIDE * SAMPLES;
    let large = draw_svg(
        &format!(
            r#"<svg width="{side}" height="{side}" xmlns="http://www.w3.org/2000/svg"><image width="{side}" height="{side}" preserveAspectRatio="xMidYMid slice" href="data:{};base64,{}"/></svg>"#,
            xml_escape(image.content_type),
            base64(image.bytes),
        ),
        side,
        side,
    )?;
    // An image the renderer cannot decode is left out of the drawing without an error.
    if large.data().iter().all(|byte| *byte == 0) {
        return Err(EverNowError::internal("the picture could not be decoded"));
    }
    averaged(&large)?
        .encode_png()
        .map_err(|error| EverNowError::internal(format!("the small picture failed: {error}")))
}

/// Every [`SAMPLES`] by [`SAMPLES`] block of `large` as one pixel: its average.
///
/// The channels are premultiplied by alpha, which is what makes a plain average right at a
/// transparent edge.
fn averaged(large: &resvg::tiny_skia::Pixmap) -> Result<resvg::tiny_skia::Pixmap> {
    let mut small = resvg::tiny_skia::Pixmap::new(SIDE, SIDE)
        .ok_or_else(|| EverNowError::internal("the small picture's allocation failed"))?;
    let samples = SAMPLES as usize;
    let row = large.width() as usize * 4;
    let across = SIDE as usize;
    for (index, pixel) in small.data_mut().chunks_exact_mut(4).enumerate() {
        let left = index % across * samples * 4;
        let top = index / across * samples;
        let mut sums = [0_u32; 4];
        for line in large.data().chunks_exact(row).skip(top).take(samples) {
            for sample in line[left..left + samples * 4].chunks_exact(4) {
                for (sum, channel) in sums.iter_mut().zip(sample) {
                    *sum += u32::from(*channel);
                }
            }
        }
        for (channel, sum) in pixel.iter_mut().zip(sums) {
            *channel = u8::try_from(sum / (SAMPLES * SAMPLES)).unwrap_or(u8::MAX);
        }
    }
    Ok(small)
}

#[cfg(test)]
mod tests {
    use super::{SIDE, render_thumbnail};
    use crate::card::{CardImage, draw_svg};

    /// A 600 by 300 picture: red, with a blue middle third.
    fn wide_picture() -> Vec<u8> {
        draw_svg(
            r##"<svg width="600" height="300" xmlns="http://www.w3.org/2000/svg"><rect width="600" height="300" fill="#ff0000"/><rect x="200" width="200" height="300" fill="#0000ff"/></svg>"##,
            600,
            300,
        )
        .expect("a drawing")
        .encode_png()
        .expect("a png")
    }

    fn small(bytes: &[u8]) -> resvg::tiny_skia::Pixmap {
        let png = render_thumbnail(&CardImage {
            bytes,
            content_type: "image/png",
        })
        .expect("a small picture");
        resvg::tiny_skia::Pixmap::decode_png(&png).expect("a png")
    }

    fn colour(picture: &resvg::tiny_skia::Pixmap, x: u32, y: u32) -> (u8, u8, u8) {
        let pixel = picture.pixel(x, y).expect("inside the picture");
        (pixel.red(), pixel.green(), pixel.blue())
    }

    #[test]
    fn a_picture_is_drawn_small_and_cropped_to_its_middle() {
        let picture = small(&wide_picture());
        assert_eq!((picture.width(), picture.height()), (SIDE, SIDE));
        // The middle 300 pixels of 600: blue between two red edges a sixth wide each.
        assert_eq!(colour(&picture, 48, 48), (0, 0, 255));
        assert_eq!(colour(&picture, 2, 48), (255, 0, 0));
        assert_eq!(colour(&picture, 93, 48), (255, 0, 0));
    }

    #[test]
    fn a_fine_pattern_becomes_its_average_and_not_a_pattern_of_its_own() {
        let stripes = (0..480)
            .map(|x| {
                format!(
                    r##"<rect x="{}" width="1" height="960" fill="#fff"/>"##,
                    x * 2
                )
            })
            .collect::<String>();
        let svg = format!(
            r##"<svg width="960" height="960" xmlns="http://www.w3.org/2000/svg"><rect width="960" height="960" fill="#000"/>{stripes}</svg>"##
        );
        let bytes = draw_svg(&svg, 960, 960)
            .expect("a drawing")
            .encode_png()
            .expect("a png");
        let picture = small(&bytes);
        for x in 10..80 {
            let (red, _, _) = colour(&picture, x, 48);
            assert!((108..=148).contains(&red), "column {x} is {red}, not grey");
        }
    }

    #[test]
    fn what_cannot_be_decoded_is_an_error_and_never_an_empty_picture() {
        for bytes in [
            &b"not a picture"[..],
            // A PNG header that claims 65,535 by 65,535 pixels, and one with nothing behind it.
            b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\xff\xff\x00\x00\xff\xff\x08\x02\x00\x00\x00",
            b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\x00\x10\x00\x00\x00\x10\x08\x02\x00\x00\x00",
        ] {
            let drawn = render_thumbnail(&CardImage {
                bytes,
                content_type: "image/png",
            });
            assert!(drawn.is_err(), "{} bytes", bytes.len());
        }
    }
}

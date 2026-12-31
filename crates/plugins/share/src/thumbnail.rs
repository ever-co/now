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
/// enormous, and decoding allocates what it claims: twice four bytes a pixel, 64 MB at this limit.
const MAX_PIXELS: usize = 8_000_000;

/// The picture as a square PNG of [`SIDE`] pixels, cropped to its middle as a list crops it.
///
/// # Errors
/// [`EverNowError::Internal`] when the bytes cannot be decoded, claim more than the limit, or would
/// be drawn wrong ([`is_drawn_as_shown`]). The caller has the stored picture to serve instead.
pub fn render_thumbnail(image: &CardImage<'_>) -> Result<Vec<u8>> {
    let claimed = imagesize::blob_size(image.bytes)
        .map_err(|error| EverNowError::internal(format!("the picture has no size: {error}")))?;
    let is_too_large = claimed.width.saturating_mul(claimed.height) > MAX_PIXELS;
    if is_too_large || has_a_size_of_its_own_inside(image.bytes) {
        return Err(EverNowError::internal(
            "the picture is too large to draw small, or does not say how large it is",
        ));
    }
    if !is_drawn_as_shown(image.bytes) {
        return Err(EverNowError::internal(
            "the picture is turned by its metadata, which the renderer does not read",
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

/// Whether this is a WebP of the extended form. It states a canvas size and holds a frame with a
/// size of its own, and the decoder decodes the whole frame before it compares the two: a canvas of
/// ten pixels may be followed by 268 million.
fn has_a_size_of_its_own_inside(bytes: &[u8]) -> bool {
    bytes.starts_with(b"RIFF") && bytes.get(8..16) == Some(b"WEBPVP8X")
}

/// Whether the pixels as stored are the picture as a browser shows it. A phone stores a portrait
/// lying on its side and a note to turn it; the browser follows the note and the renderer does not.
fn is_drawn_as_shown(bytes: &[u8]) -> bool {
    exif_orientation(bytes).is_none_or(|orientation| orientation == 1)
}

/// The orientation the EXIF block of a JPEG or a PNG states, 1 to 8, where 1 is upright.
fn exif_orientation(bytes: &[u8]) -> Option<u16> {
    const ORIENTATION: u16 = 0x0112;
    let name: &[u8] = if bytes.starts_with(b"\x89PNG") {
        b"eXIf"
    } else {
        b"Exif\0\0"
    };
    let start = bytes.windows(name.len()).position(|here| here == name)?;
    let block = bytes.get(start + name.len()..)?;
    let is_little = block.starts_with(b"II");
    let short = |at: usize| -> Option<u16> {
        let pair = [*block.get(at)?, *block.get(at + 1)?];
        Some(if is_little {
            u16::from_le_bytes(pair)
        } else {
            u16::from_be_bytes(pair)
        })
    };
    // The first directory's offset is four bytes; one past 65,535 is not a camera's.
    let directory = usize::from(short(if is_little { 4 } else { 6 })?);
    let entries = usize::from(short(directory)?);
    (0..entries)
        .map(|entry| directory + 2 + entry * 12)
        .find(|at| short(*at) == Some(ORIENTATION))
        .and_then(|at| short(at + 8))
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
    for (index, pixel) in small
        .data_mut()
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .enumerate()
    {
        let left = index % across * samples * 4;
        let top = index / across * samples;
        let mut sums = [0_u32; 4];
        for line in large.data().chunks_exact(row).skip(top).take(samples) {
            for sample in line[left..left + samples * 4].as_chunks::<4>().0 {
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
    use super::{SIDE, has_a_size_of_its_own_inside, is_drawn_as_shown, render_thumbnail};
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
        // Black and white columns, each one pixel wide.
        let svg = r##"<svg width="960" height="960" xmlns="http://www.w3.org/2000/svg"><rect width="960" height="960" fill="#000"/><path d="M0 480H960" stroke="#fff" stroke-width="960" stroke-dasharray="1 1"/></svg>"##;
        let bytes = draw_svg(svg, 960, 960)
            .expect("a drawing")
            .encode_png()
            .expect("a png");
        let picture = small(&bytes);
        for x in 10..80 {
            let (red, _, _) = colour(&picture, x, 48);
            assert!((108..=148).contains(&red), "column {x} is {red}, not grey");
        }
    }

    /// `png` with an EXIF chunk after its header. Its checksum is not a real one: the note is read
    /// before the picture is.
    fn with_note(png: &[u8], orientation: u8) -> Vec<u8> {
        const HEADER: usize = 33;
        let mut out = png[..HEADER].to_vec();
        out.extend_from_slice(b"\0\0\0\x1aeXIfMM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01");
        out.extend_from_slice(&[0, orientation, 0, 0, 0, 0, 0, 0]);
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.extend_from_slice(&png[HEADER..]);
        out
    }

    #[test]
    fn a_picture_its_metadata_turns_is_left_to_the_browser() {
        // A camera's EXIF block, in both byte orders: one entry, the orientation.
        let little = |orientation: u8| {
            let mut block = b"\xff\xd8\xff\xe1\x00\x22Exif\0\0II*\0\x08\0\0\0\x01\0".to_vec();
            block.extend_from_slice(b"\x12\x01\x03\0\x01\0\0\0");
            block.extend_from_slice(&[orientation, 0, 0, 0]);
            block
        };
        let big = |orientation: u8| {
            let mut block = b"\xff\xd8\xff\xe1\x00\x22Exif\0\0MM\0*\0\0\0\x08\0\x01".to_vec();
            block.extend_from_slice(b"\x01\x12\0\x03\0\0\0\x01");
            block.extend_from_slice(&[0, orientation, 0, 0]);
            block
        };
        for block in [little, big] {
            assert!(is_drawn_as_shown(&block(1)), "upright");
            assert!(!is_drawn_as_shown(&block(6)), "on its side");
            // Cut short anywhere, it is a picture with nothing said about it, never a panic.
            for end in 0..block(6).len() - 3 {
                assert!(is_drawn_as_shown(&block(6)[..end]), "{end} bytes");
            }
        }
        // A PNG can carry the same block. The picture draws without a note, and is refused when one
        // turns it.
        let plain = wide_picture();
        small(&plain);
        assert!(is_drawn_as_shown(&with_note(&plain, 1)));
        assert!(
            render_thumbnail(&CardImage {
                bytes: &with_note(&plain, 6),
                content_type: "image/png",
            })
            .is_err()
        );
    }

    #[test]
    fn a_webp_that_can_hide_its_size_is_not_decoded() {
        assert!(has_a_size_of_its_own_inside(
            b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0"
        ));
        assert!(!has_a_size_of_its_own_inside(
            b"RIFF\0\0\0\0WEBPVP8 \x0a\0\0\0"
        ));
        assert!(!has_a_size_of_its_own_inside(b"RIFF"));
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

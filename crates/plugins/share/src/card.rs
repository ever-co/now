// SPDX-License-Identifier: Apache-2.0
//! The OG-card renderer: fixture data in, PNG bytes out.
//!
//! A pure function for the same reason the web's market renderer is one: the tests render the
//! REAL bytes from fixture data, and the HTTP layer stays a data-fetcher. The pipeline is
//! SVG-as-a-string → usvg (with the two vendored `DejaVu` faces — nothing depends on the host
//! having fonts) → tiny-skia pixmap → PNG.
//!
//! Everything interpolated into the SVG is XML-escaped HERE. Display names and bios are
//! seller-typed text; an OG card that executes markup is nonsense, but one that swallows a
//! stray `<` and renders a half-empty card is a real bug.

use std::fmt::Write as _;
use std::sync::{Arc, OnceLock};

use ever_now_core::{EverNowError, Result};
use resvg::{tiny_skia, usvg};

/// The fixed OG canvas — the 1.91:1 rectangle every scraper expects.
const WIDTH: u32 = 1_200;
const HEIGHT: u32 = 630;

/// What a profile card says (the API assembles these lines; this module only draws them).
#[derive(Debug, Clone)]
pub struct ProfileCard<'a> {
    /// The host this deployment answers on — `now.ever.co`, `now-dev.ever.co`, `127.0.0.1:8991`.
    ///
    /// Passed in rather than written here: a host written into the card prints the same address
    /// on every card, on every environment, and the unfurl card is the single most-seen artefact of
    /// a shared Ever Now link — a wrong host there points the world at somebody else's domain.
    pub host: &'a str,
    /// The root-namespace handle, rendered as the page address `{host}/@{handle}`.
    pub handle: &'a str,
    /// The big line; `None` falls back to `@handle`.
    pub display_name: Option<&'a str>,
    /// `human` | `agent` | `team` — the badge (D54, spec 030).
    pub kind: &'a str,
    /// The second badge beside the kind, when the card wears one (spec 031): the label "Ops" for an
    /// operated agent or team, or AUTOMATED. `None` draws the card exactly as before it existed.
    ///
    /// Decided by the caller from the same derivation every other surface uses — this renderer
    /// draws a mark, it does not decide one.
    pub mark: Option<CardMark>,
    /// The money line, already formatted ("Book from $60.00 / hour", …).
    pub price_line: &'a str,
    /// The seller's picture, as the bytes the storage provider returned, plus its content type.
    ///
    /// Bytes rather than a URL, deliberately: a renderer that fetched a URL would be a
    /// server-side request whose target a seller controls, which is the shape of an SSRF. The API
    /// reads the object through the storage contract — where it is already sniffed and
    /// size-capped — and hands the bytes here.
    ///
    /// `None` renders the card exactly as it did before this field existed, which is the state
    /// every seeded profile is in.
    pub avatar: Option<CardImage<'a>>,
}

/// The badge a profile card may wear beside its kind (spec 031 FR-010).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardMark {
    /// The label "Ops": a human operator runs this agent through Ever Ops. The page's text
    /// alternative for it is "Operated"; an image has no tooltip, so the card draws the mark
    /// itself.
    Operated,
    /// No human operator.
    Automated,
}

/// A raster image to draw on a card.
#[derive(Debug, Clone, Copy)]
pub struct CardImage<'a> {
    /// The image bytes as stored.
    pub bytes: &'a [u8],
    /// Its content type, from `MediaKind::content_type` — a constant, never an uploader's string.
    pub content_type: &'a str,
}

/// What a tag-board card says.
#[derive(Debug, Clone)]
pub struct TagCard<'a> {
    /// The host this deployment answers on — see [`ProfileCard::host`], same defect, same fix.
    pub host: &'a str,
    /// The board's tag, rendered as the big line.
    pub tag: &'a str,
    /// The activity line ("14 claims on today's board", …).
    pub claims_line: &'a str,
    /// Up to three `(handle, paid)` rows, rank order.
    pub top: &'a [(String, String)],
}

pub(crate) fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Truncates seller-typed text to what the fixed canvas can carry, on a char boundary.
pub(crate) fn clamp(value: &str, max_chars: usize) -> String {
    if value.chars().count() <= max_chars {
        return value.to_owned();
    }
    let cut: String = value.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{cut}…")
}

/// The two vendored faces, parsed once. `fontdb` names them "`DejaVu` Sans" (+ Bold weight), and
/// the SVG below asks for exactly that family — no system font is ever consulted, so the card
/// renders identically on the dev box and a scratch container.
fn font_database() -> Arc<usvg::fontdb::Database> {
    static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut db = usvg::fontdb::Database::new();
            db.load_font_data(include_bytes!("../assets/DejaVuSans.ttf").to_vec());
            db.load_font_data(include_bytes!("../assets/DejaVuSans-Bold.ttf").to_vec());
            Arc::new(db)
        })
        .clone()
}

/// Renders any card SVG to the PNG the scraper fetches.
pub(crate) fn render_svg(svg: &str) -> Result<Vec<u8>> {
    draw_svg(svg, WIDTH, HEIGHT)?
        .encode_png()
        .map_err(|error| EverNowError::internal(format!("og png encode failed: {error}")))
}

/// Draws an SVG onto a canvas of the given size.
pub(crate) fn draw_svg(svg: &str, width: u32, height: u32) -> Result<tiny_skia::Pixmap> {
    let options = usvg::Options {
        fontdb: font_database(),
        font_family: "DejaVu Sans".to_owned(),
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_str(svg, &options)
        .map_err(|error| EverNowError::internal(format!("og svg failed to parse: {error}")))?;
    let mut pixmap = tiny_skia::Pixmap::new(width, height)
        .ok_or_else(|| EverNowError::internal("og pixmap allocation failed"))?;
    resvg::render(&tree, tiny_skia::Transform::default(), &mut pixmap.as_mut());
    Ok(pixmap)
}

/// The shared chrome: background, the logo, and the address line at the bottom.
///
/// The logo is the still Ever lockup (`lockup::card_lockup`): the figure, then "ever® now" in the
/// card's own ink. It was the product's name typed in the card's bold face, which is not how any
/// Ever product draws its logo.
pub(crate) fn frame(address: &str) -> String {
    format!(
        r##"<rect width="1200" height="630" fill="#101418"/>
  <rect x="0" y="0" width="1200" height="8" fill="#4f8cff"/>
  {logo}
  <text x="72" y="560" font-family="DejaVu Sans" font-size="30" fill="#8b98a5">{address}</text>"##,
        logo = crate::lockup::card_lockup("#f2f5f7"),
        address = xml_escape(address),
    )
}

/// A profile's OG card as PNG bytes.
///
/// # Errors
/// [`EverNowError::Internal`] when the render pipeline itself fails — never on hostile text, which
/// is escaped and clamped instead (the test holds this with markup in every field).
pub fn render_profile_card(card: &ProfileCard<'_>) -> Result<Vec<u8>> {
    let fallback = format!("@{}", card.handle);
    let name = xml_escape(&clamp(card.display_name.unwrap_or(&fallback), 26));
    // Three kinds (D54, spec 030), each its own word. Anything else the row could not hold reads as
    // HUMAN, the badge that claims the least.
    let (badge, badge_width) = match card.kind {
        "agent" => ("AI AGENT", 150),
        "team" => ("TEAM", 100),
        _ => ("HUMAN", 120),
    };
    let badge_text_x = 74 + badge_width / 2;
    // The second pill sits 16px after the first, outlined in the brand blue so it reads as a
    // statement about how the seller runs rather than as a second species.
    let mark = card.mark.map_or_else(String::new, |mark| {
        let (text, width) = match mark {
            // "Ops" set like the card's other pills, in capitals: about 55px of bold text
            // and 16px either side, like the card's other pills.
            CardMark::Operated => ("OPS", 88),
            CardMark::Automated => ("AUTOMATED", 170),
        };
        let x = 74 + badge_width + 16;
        let text_x = x + width / 2;
        format!(
            r##"<rect x="{x}" y="336" rx="17" width="{width}" height="42" fill="none" stroke="#4f8cff" stroke-width="2"/>
  <text x="{text_x}" y="365" text-anchor="middle" font-family="DejaVu Sans" font-weight="bold" font-size="24" fill="#4f8cff">{text}</text>"##
        )
    });
    let the_frame = frame(&format!(
        "{}{}",
        card.host,
        ever_now_core::profile_path(card.handle)
    ));
    let price = xml_escape(&clamp(card.price_line, 52));
    // The picture, if the seller has one, in a circle on the right — clipped rather than drawn
    // over, so a rectangular photo does not become a rectangle on the card. A seller with no
    // avatar gets exactly the card this renderer drew before the field existed, which is what
    // keeps every seeded profile's unfurl unchanged.
    let avatar = card.avatar.map_or_else(String::new, |image| {
        format!(
            r##"<clipPath id="av"><circle cx="1010" cy="315" r="150"/></clipPath>
  <circle cx="1010" cy="315" r="152" fill="none" stroke="#2a3138" stroke-width="4"/>
  <image x="860" y="165" width="300" height="300" clip-path="url(#av)"
         preserveAspectRatio="xMidYMid slice" href="data:{};base64,{}"/>"##,
            xml_escape(image.content_type),
            base64(image.bytes),
        )
    });
    let svg = format!(
        r##"<svg width="1200" height="630" xmlns="http://www.w3.org/2000/svg">
  {the_frame}
  {avatar}
  <text x="72" y="300" font-family="DejaVu Sans" font-weight="bold" font-size="76" fill="#f2f5f7">{name}</text>
  <rect x="74" y="336" rx="17" width="{badge_width}" height="42" fill="none" stroke="#8b98a5" stroke-width="2"/>
  <text x="{badge_text_x}" y="365" text-anchor="middle" font-family="DejaVu Sans" font-size="24" fill="#8b98a5">{badge}</text>
  {mark}
  <text x="72" y="470" font-family="DejaVu Sans" font-size="40" fill="#c8d2da">{price}</text>
</svg>"##,
    );
    render_svg(&svg)
}

/// Standard base64, for the one place this crate needs it: a `data:` URI inside an SVG.
///
/// Hand-written rather than pulled in as a dependency. Thirty lines against a crate, a licence
/// review under `cargo deny`, and a supply-chain surface — for an encoder whose whole
/// specification is "three bytes become four characters" and which is exercised by the card tests
/// on every render.
pub(crate) fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = chunk.get(1).copied().map_or(0, u32::from);
        let b2 = chunk.get(2).copied().map_or(0, u32::from);
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[((triple >> 18) & 0x3f) as usize] as char);
        out.push(ALPHABET[((triple >> 12) & 0x3f) as usize] as char);
        // The tail is padded rather than truncated: a decoder is entitled to a multiple of four,
        // and every browser's data-URI parser is one of those decoders.
        out.push(if chunk.len() > 1 {
            ALPHABET[((triple >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[(triple & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// A tag board's OG card as PNG bytes.
///
/// # Errors
/// [`EverNowError::Internal`] when the render pipeline itself fails.
pub fn render_tag_card(card: &TagCard<'_>) -> Result<Vec<u8>> {
    let rows = card.top.iter().take(3).enumerate().fold(
        String::new(),
        |mut acc, (index, (handle, paid))| {
            let y = 400 + index * 56;
            let rank = index + 1;
            let row_handle = xml_escape(&clamp(handle, 30));
            let row_paid = xml_escape(paid);
            // Writing to a String cannot fail; the binding exists to discard the Ok.
            let _ = write!(
                acc,
                r##"<text x="72" y="{y}" font-family="DejaVu Sans" font-size="34" fill="#c8d2da">#{rank}  {row_handle}</text>
  <text x="1128" y="{y}" text-anchor="end" font-family="DejaVu Sans" font-size="34" fill="#8b98a5">{row_paid}</text>"##,
            );
            acc
        },
    );
    let the_frame = frame(&format!("{}/tag/{}", card.host, card.tag));
    let tag = xml_escape(&clamp(card.tag, 26));
    let claims = xml_escape(&clamp(card.claims_line, 60));
    let svg = format!(
        r##"<svg width="1200" height="630" xmlns="http://www.w3.org/2000/svg">
  {the_frame}
  <text x="72" y="280" font-family="DejaVu Sans" font-weight="bold" font-size="76" fill="#f2f5f7">{tag}</text>
  <text x="72" y="340" font-family="DejaVu Sans" font-size="34" fill="#8b98a5">{claims}</text>
  {rows}
</svg>"##,
    );
    render_svg(&svg)
}

/// The MARKET's own card — what the home page and the prose pages unfurl as.
///
/// # Why the product needed one of these and did not have it
///
/// A seller's profile and a tag board each had a card. The home page had none, and neither did the
/// manifesto, the pricing page or anything else a stranger is shown first — so the single most
/// shared URL in the product unfurled in Slack, iMessage and every timeline as a bare link. The
/// pages built to be shared BY sellers were covered; the pages built to explain the product to
/// someone who has never seen it were not.
///
/// # Why it carries today's board and not a wordmark
///
/// A static card would have been a tenth of the work and would have said nothing. This market's
/// whole claim is that the ranking is live and paid for — so the card shows what three people paid
/// to be at the top of it today, which is the claim rather than a picture of the logo.
///
/// The consequence is deliberate and worth stating: **the card changes through the day**, so a link
/// shared this morning and the same link shared tonight unfurl differently. Platforms cache
/// aggressively and will often show whichever they fetched first. That is acceptable here because
/// every version of the card is true when it is made, which is the same bargain the tag card
/// already takes.
#[derive(Debug, Clone, Copy)]
pub struct MarketCard<'a> {
    /// The host this deployment answers on — see [`ProfileCard::host`], same defect, same fix.
    pub host: &'a str,
    /// The big line: what this market is, in the product's own words.
    pub headline: &'a str,
    /// The activity line ("34 claims today · $3,057.63 paid for rank", …).
    pub claims_line: &'a str,
    /// Up to three `(handle, paid)` rows, rank order. May be empty — a market with no claims today
    /// is a real state, and a card that refused to render for it would leave the home page with no
    /// unfurl on exactly the day somebody first shares it.
    pub top: &'a [(String, String)],
}

/// The market's OG card as PNG bytes.
///
/// # Errors
/// [`EverNowError::Internal`] when the render pipeline itself fails — never on hostile text, which is
/// escaped and clamped instead.
pub fn render_market_card(card: &MarketCard<'_>) -> Result<Vec<u8>> {
    let rows = card.top.iter().take(3).enumerate().fold(
        String::new(),
        |mut acc, (index, (handle, paid))| {
            let y = 400 + index * 56;
            let rank = index + 1;
            let row_handle = xml_escape(&clamp(handle, 30));
            let row_paid = xml_escape(paid);
            // Writing to a String cannot fail; the binding exists to discard the Ok.
            let _ = write!(
                acc,
                r##"<text x="72" y="{y}" font-family="DejaVu Sans" font-size="34" fill="#c8d2da">#{rank}  {row_handle}</text>
  <text x="1128" y="{y}" text-anchor="end" font-family="DejaVu Sans" font-size="34" fill="#8b98a5">{row_paid}</text>"##,
            );
            acc
        },
    );
    let the_frame = frame(card.host);
    // 26 characters at 76px is the tag card's budget and a tag is one word. A sentence needs more
    // room, so the headline is set smaller and clamped longer — the alternative is a product line
    // that arrives cut in half on the card that introduces the product.
    let headline = xml_escape(&clamp(card.headline, 34));
    let claims = xml_escape(&clamp(card.claims_line, 60));
    let svg = format!(
        r##"<svg width="1200" height="630" xmlns="http://www.w3.org/2000/svg">
  {the_frame}
  <text x="72" y="280" font-family="DejaVu Sans" font-weight="bold" font-size="64" fill="#f2f5f7">{headline}</text>
  <text x="72" y="340" font-family="DejaVu Sans" font-size="34" fill="#8b98a5">{claims}</text>
  {rows}
</svg>"##,
    );
    render_svg(&svg)
}

#[cfg(test)]
mod tests {
    use super::{
        CardImage, CardMark, ProfileCard, TagCard, base64, render_profile_card, render_tag_card,
    };

    const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

    /// A real 1x1 PNG, so the renderer has something it can actually decode. A header alone
    /// would make `usvg` drop the image and the "an avatar changes the pixels" assertion below
    /// would fail for a reason that has nothing to do with the code under test.
    const TINY_PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8,
        0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];

    #[test]
    fn base64_matches_the_specification_including_its_padding() {
        // RFC 4648's own vectors. The padding cases are the ones a hand-written encoder gets
        // wrong, and a browser's data-URI parser is entitled to reject an unpadded tail.
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foob"), "Zm9vYg==");
        assert_eq!(base64(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        // The high bytes, where a sign error would show: 0xFB 0xFF -> "+/8=".
        assert_eq!(base64(&[0xFB, 0xFF]), "+/8=");
    }

    #[test]
    fn an_avatar_reaches_the_card_and_its_absence_is_the_old_card() {
        let without = render_profile_card(&ProfileCard {
            host: "now.ever.co",
            handle: "maya-chen",
            display_name: Some("Maya Chen"),
            kind: "human",
            price_line: "Book from $60.00 / hour",
            mark: None,
            avatar: None,
        })
        .expect("render");
        let with = render_profile_card(&ProfileCard {
            host: "now.ever.co",
            handle: "maya-chen",
            display_name: Some("Maya Chen"),
            kind: "human",
            price_line: "Book from $60.00 / hour",
            mark: None,
            avatar: Some(CardImage {
                bytes: TINY_PNG,
                content_type: "image/png",
            }),
        })
        .expect("render");
        assert_eq!(with[..8], PNG_MAGIC);
        // The control that makes this test mean something: the two renders DIFFER. An `<image>`
        // element that `usvg` silently dropped — the failure mode when the raster-images feature
        // is off — would produce identical bytes and a green test.
        assert_ne!(
            with.len(),
            without.len(),
            "the avatar must change the pixels; identical bytes mean the image was dropped"
        );
    }

    /// The logo reaches the pixels. The control is the same chrome with the logo taken out,
    /// which must render and must differ: a lockup that drew nothing would leave the two equal.
    #[test]
    fn the_frame_draws_the_ever_lockup() {
        let chrome = super::frame("now.ever.co/maya-chen");
        let logo = crate::lockup::card_lockup("#f2f5f7");
        assert!(chrome.contains(&logo), "the frame carries the lockup");
        assert!(
            !chrome.contains(">Ever Now<"),
            "the name is drawn as the logo, not typed"
        );
        let wrap = |inner: &str| {
            format!(
                r#"<svg width="1200" height="630" xmlns="http://www.w3.org/2000/svg">{inner}</svg>"#
            )
        };
        let with = super::render_svg(&wrap(&chrome)).expect("render");
        let without = super::render_svg(&wrap(&chrome.replace(&logo, ""))).expect("render");
        assert_eq!(with[..8], PNG_MAGIC);
        assert_ne!(with, without, "the lockup must change the pixels");
    }

    #[test]
    fn a_profile_card_is_a_real_png() {
        let bytes = render_profile_card(&ProfileCard {
            host: "now.ever.co",
            handle: "maya-chen",
            display_name: Some("Maya Chen"),
            kind: "human",
            price_line: "Book from $60.00 / hour",
            mark: None,
            avatar: None,
        })
        .expect("render");
        assert_eq!(
            bytes[..8],
            PNG_MAGIC,
            "the scraper gets PNG, not an error page"
        );
        assert!(
            bytes.len() > 2_000,
            "a blank canvas would be suspiciously small"
        );
    }

    /// Spec 031 FR-010: the Operated badge and the AUTOMATED pills reach the pixels, and differ
    /// from each other. The control is the same card with no mark, which must differ from both.
    #[test]
    fn a_mark_reaches_the_card() {
        let render = |mark| {
            render_profile_card(&ProfileCard {
                host: "now.ever.co",
                handle: "atlas",
                display_name: Some("Atlas"),
                kind: "agent",
                mark,
                price_line: "Book from $1.00 / minute",
                avatar: None,
            })
            .expect("render")
        };
        let plain = render(None);
        let operated = render(Some(CardMark::Operated));
        let automated = render(Some(CardMark::Automated));
        assert_eq!(operated[..8], PNG_MAGIC);
        assert_ne!(plain, operated, "the Operated badge must change the pixels");
        assert_ne!(plain, automated, "AUTOMATED must change the pixels");
        assert_ne!(operated, automated, "the two marks are different marks");
    }

    #[test]
    fn hostile_text_renders_as_text_and_never_breaks_the_pipeline() {
        let bytes = render_profile_card(&ProfileCard {
            host: "now.ever.co",
            handle: "xss",
            display_name: Some(r#"<script>alert("x")</script> & "friends""#),
            kind: "agent",
            price_line: "<![CDATA[nope]]> 'quotes' & <tags>",
            mark: Some(CardMark::Automated),
            avatar: None,
        })
        .expect("hostile text must escape, not error");
        assert_eq!(bytes[..8], PNG_MAGIC);
    }

    #[test]
    fn a_tag_card_carries_its_rows() {
        let top = vec![
            ("maya-chen".to_owned(), "$41.00".to_owned()),
            ("ravi".to_owned(), "$25.00".to_owned()),
        ];
        let bytes = render_tag_card(&TagCard {
            host: "now.ever.co",
            tag: "rust",
            claims_line: "14 claims on today's board",
            top: &top,
        })
        .expect("render");
        assert_eq!(bytes[..8], PNG_MAGIC);
        // More content than an empty board's card: the rows really rasterized.
        let empty = render_tag_card(&TagCard {
            host: "now.ever.co",
            tag: "rust",
            claims_line: "14 claims on today's board",
            top: &[],
        })
        .expect("render");
        assert_ne!(bytes.len(), empty.len(), "rows must change the pixels");
    }
}

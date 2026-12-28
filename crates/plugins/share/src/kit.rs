// SPDX-License-Identifier: Apache-2.0
//! The share kit: every way to hand somebody a seller's page, as one value.
//!
//! The share panel on a seller's page, `GET /v1/profiles/{handle}/share-kit` and the MCP tool
//! `get_share_kit` all serialise what [`compose`] returns. That is the parity
//! asks for — *"an action the UI had and MCP lacked"* — held by there being ONE composer rather
//! than three copies that agree only on the day they are written. The panel does not build its
//! intent URLs in TypeScript: a second encoder is a second set of escaping rules, and the first to
//! drift would drift silently, because a mis-encoded share link still opens a composer, just with the
//! wrong text in it.
//!
//! Pure: data in, strings out. The API decides whether the seller exists and whether a settled
//! sale backs a moment card; this module phrases the kit and draws its QR.
//!
//! # What is deliberately not in it
//!
//! No click or view counts, and no buyer. A kit is what a seller hands to strangers, so it carries
//! only what the public page already shows — spec 018 FR-072's "public, settled, non-ambiguous"
//! facts — and a moment card URL only where the card route would answer.

use serde::Serialize;

use crate::qr::render_qr_svg;

/// One network's share intent — a navigation the reader chooses, never a request a page makes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Intent {
    /// Stable machine name: `x`, `linkedin`, `reddit` or `email`.
    pub network: &'static str,
    /// What a panel prints on the link.
    pub label: &'static str,
    /// The network's own intent URL with the page and title prefilled.
    pub href: String,
}

/// The badge a seller pastes on a page we will never load, in both spellings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BadgeKit {
    /// The `<img>`-ready SVG.
    pub svg: String,
    /// The shields.io endpoint payload, for a README that already has a row of shields.
    pub json: String,
    /// The paste-ready snippet: the SVG, linked to the seller's page.
    pub html: String,
}

/// The QR for the page, drawn by [`render_qr_svg`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KitQr {
    /// The absolute URL the code resolves to.
    pub url: String,
    /// The self-contained `<svg>` element: one path, nothing that can reach off-origin.
    pub svg: String,
    /// Modules per side, excluding the quiet zone.
    pub modules: usize,
}

/// Everything a person or an agent needs to pass a seller's page on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShareKit {
    /// The seller the kit is for.
    pub handle: String,
    /// The absolute URL of the seller's page.
    pub url: String,
    /// The line offered as the message.
    pub title: String,
    /// The per-network intents, in the order a panel shows them.
    pub intents: Vec<Intent>,
    /// Title and link on two lines, for an e-mail signature or a bio.
    pub signature: String,
    /// The QR, or `None` when the renderer refused — every other field stands without it.
    pub qr: Option<KitQr>,
    /// The unfurl image a network shows for the link.
    pub og_image: String,
    /// The badge, in both spellings, with its snippet.
    pub badge: BadgeKit,
    /// The printable poster page.
    pub poster: String,
    /// The settled-sale moment card, or `None` when nothing has settled to draw it from.
    pub moment_card: Option<String>,
}

/// The kit for `handle` on the deployment at `origin`.
///
/// `origin` is the deployment's own public origin (`EVER_NOW_WEB_URL`); a trailing slash is tolerated
/// rather than doubled into every URL. `has_settled_sale` must come from the same query the moment
/// card route answers from, so the kit can never offer a download that then 404s.
#[must_use]
pub fn compose(origin: &str, handle: &str, has_settled_sale: bool) -> ShareKit {
    let origin = origin.trim_end_matches('/');
    let segment = encode_uri_component(handle);
    // The page is `/@{handle}` (core's one spelling of it); the kit's other paths are not the page
    // and keep their own shape.
    let url = ever_now_core::profile_url(origin, handle);
    let title = format!("@{handle} on Ever Now");

    let qr = render_qr_svg(&url).ok().map(|drawn| KitQr {
        url: url.clone(),
        svg: drawn.svg,
        modules: drawn.modules,
    });

    let badge_svg = format!("{origin}/badge/{segment}.svg");
    let badge = BadgeKit {
        html: format!(
            "<a href=\"{}\"><img src=\"{}\" alt=\"Book time with {} on Ever Now\"></a>",
            attribute(&url),
            attribute(&badge_svg),
            attribute(handle),
        ),
        json: format!("{origin}/badge/{segment}.json"),
        svg: badge_svg,
    };

    ShareKit {
        handle: handle.to_owned(),
        intents: intents(&url, &title),
        signature: format!("{title}\n{url}"),
        qr,
        og_image: format!("{origin}/og/{segment}.png"),
        badge,
        poster: format!("{origin}/poster/{segment}"),
        moment_card: has_settled_sale.then(|| format!("{origin}/og/moment/{segment}.png")),
        url,
        title,
    }
}

/// The four intents, in the panel's order.
///
/// Intent endpoints, not SDKs: each is a page on that network that opens its composer prefilled.
/// Nothing is requested until a reader follows one.
fn intents(url: &str, title: &str) -> Vec<Intent> {
    let u = encode_uri_component(url);
    let t = encode_uri_component(title);
    vec![
        Intent {
            network: "x",
            label: "X",
            href: format!("https://x.com/intent/post?text={t}&url={u}"),
        },
        Intent {
            network: "linkedin",
            label: "LinkedIn",
            href: format!("https://www.linkedin.com/sharing/share-offsite/?url={u}"),
        },
        Intent {
            network: "reddit",
            label: "Reddit",
            href: format!("https://www.reddit.com/submit?url={u}&title={t}"),
        },
        Intent {
            network: "email",
            label: "Email",
            href: format!("mailto:?subject={t}&body={u}"),
        },
    ]
}

/// ECMAScript's `encodeURIComponent`, byte for byte.
///
/// Written out rather than taken from a crate because the contract IS that function: these links
/// were produced by it until the kit moved server-side, and `percent-encoding`'s sets would need a
/// custom one spelling out the same thirteen exceptions anyway — ten lines here, pinned by a test
/// against values `encodeURIComponent` produces, is the smaller dependency.
#[must_use]
pub fn encode_uri_component(text: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(text.len());
    for &byte in text.as_bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            )
        {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
    }
    out
}

/// Text made safe inside a double-quoted HTML attribute.
///
/// A claimable handle cannot carry any of these characters today, so for every real seller this is
/// the identity. It is here because the snippet is pasted into somebody else's page, and a quote
/// that closed an attribute there is a bug we would never see.
fn attribute(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGIN: &str = "https://now.ever.co";

    /// The encoder matches `encodeURIComponent` on the characters that decide a share link.
    ///
    /// Expected values were produced by `encodeURIComponent` in Node 24, not derived from the
    /// implementation above.
    #[test]
    fn the_encoder_is_encode_uri_component() {
        assert_eq!(
            encode_uri_component("https://now.ever.co/maya"),
            "https%3A%2F%2Fnow.ever.co%2Fmaya"
        );
        assert_eq!(
            encode_uri_component("@maya on Ever Now"),
            "%40maya%20on%20Ever%20Now"
        );
        assert_eq!(
            encode_uri_component("a+b&c=d?e#f%g"),
            "a%2Bb%26c%3Dd%3Fe%23f%25g"
        );
        assert_eq!(encode_uri_component("café"), "caf%C3%A9");
        // The control: the thirteen characters it leaves alone really are left alone, so the
        // assertions above are about what gets escaped and not about an encoder that escapes all.
        assert_eq!(encode_uri_component("AZaz09-_.!~*'()"), "AZaz09-_.!~*'()");
    }

    /// The four intents carry exactly the strings the panel links to.
    #[test]
    fn the_intents_are_the_panels_own() {
        let kit = compose(ORIGIN, "maya", false);
        let hrefs: Vec<(&str, &str)> = kit
            .intents
            .iter()
            .map(|intent| (intent.network, intent.href.as_str()))
            .collect();
        assert_eq!(
            hrefs,
            vec![
                (
                    "x",
                    "https://x.com/intent/post?text=%40maya%20on%20Ever%20Now&url=https%3A%2F%2Fnow.ever.co%2F%40maya"
                ),
                (
                    "linkedin",
                    "https://www.linkedin.com/sharing/share-offsite/?url=https%3A%2F%2Fnow.ever.co%2F%40maya"
                ),
                (
                    "reddit",
                    "https://www.reddit.com/submit?url=https%3A%2F%2Fnow.ever.co%2F%40maya&title=%40maya%20on%20Ever%20Now"
                ),
                (
                    "email",
                    "mailto:?subject=%40maya%20on%20Ever%20Now&body=https%3A%2F%2Fnow.ever.co%2F%40maya"
                ),
            ]
        );
    }

    #[test]
    fn every_url_names_this_deployment_and_this_seller() {
        let kit = compose(ORIGIN, "maya", true);
        assert_eq!(kit.url, "https://now.ever.co/@maya");
        assert_eq!(kit.title, "@maya on Ever Now");
        assert_eq!(
            kit.signature,
            "@maya on Ever Now\nhttps://now.ever.co/@maya"
        );
        assert_eq!(kit.og_image, "https://now.ever.co/og/maya.png");
        assert_eq!(kit.poster, "https://now.ever.co/poster/maya");
        assert_eq!(kit.badge.svg, "https://now.ever.co/badge/maya.svg");
        assert_eq!(kit.badge.json, "https://now.ever.co/badge/maya.json");
        assert_eq!(
            kit.badge.html,
            "<a href=\"https://now.ever.co/@maya\"><img src=\"https://now.ever.co/badge/maya.svg\" alt=\"Book time with maya on Ever Now\"></a>"
        );
        assert_eq!(
            kit.moment_card.as_deref(),
            Some("https://now.ever.co/og/moment/maya.png")
        );

        // The control: a different seller changes every one of them, so none is a constant.
        let other = compose(ORIGIN, "nora", true);
        assert_ne!(kit.url, other.url);
        assert_ne!(kit.intents, other.intents);
        assert_ne!(kit.badge, other.badge);
        assert_ne!(kit.moment_card, other.moment_card);
    }

    #[test]
    fn a_trailing_slash_on_the_origin_is_not_doubled() {
        let kit = compose("https://now.ever.co/", "maya", false);
        assert_eq!(kit.url, "https://now.ever.co/@maya");
        assert!(!kit.badge.html.contains("//badge"), "{}", kit.badge.html);
    }

    /// A moment card is offered only when a settled sale backs it.
    #[test]
    fn the_moment_card_follows_the_settled_sale() {
        assert_eq!(compose(ORIGIN, "maya", false).moment_card, None);
        // The control: the same seller WITH a settled sale gets the card, so `None` above is the
        // flag being read rather than a field that is never filled.
        assert!(compose(ORIGIN, "maya", true).moment_card.is_some());
    }

    /// The QR encodes the page URL the kit names, not something near it.
    #[test]
    fn the_qr_encodes_the_kits_own_url() {
        let kit = compose(ORIGIN, "maya", false);
        let qr = kit.qr.expect("a short URL always draws");
        assert_eq!(qr.url, kit.url);
        assert!(qr.svg.starts_with("<svg"), "{}", qr.svg);
        // The control: another seller's code is drawn differently.
        let other = compose(ORIGIN, "nora", false).qr.expect("draws");
        assert_ne!(qr.svg, other.svg);
    }
}

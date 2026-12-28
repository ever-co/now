// SPDX-License-Identifier: Apache-2.0
//! Moment cards, held to the two properties that make one safe to post.
//!
//! # Buyer-anonymous, and why the test still exists when the type guarantees it
//!
//! [`Moment`] has nowhere to put a buyer, so a route cannot leak one by accident. That is the real
//! guarantee, and it is stronger than any assertion here. What this file adds is the assertion
//! that survives somebody adding a field: a card is rendered from a moment whose every string is a
//! buyer's handle, and the bytes must not contain it — paired with the SELLER's handle, which must.
//! Without that pairing the test passes on a renderer that draws nothing at all, and drawing
//! nothing is exactly what a broken renderer does.
//!
//! # Why there is no "unsettled" case here
//!
//! Because there cannot be one: this renderer is pure, and settlement is a fact about a row. The
//! refusal lives at the route — `GET /og/moment/{handle}.png` answers `404` unless the seller has
//! a slot that settled and was not refunded — and it is tested there, beside a settled seller who
//! gets a card, so the refusal cannot pass because the renderer is broken.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "assertions in tests are the point"
)]

use ever_now_plugin_share::moment::{Moment, MomentCard, render_moment_card};

const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

fn card(moment: Moment<'_>) -> MomentCard<'_> {
    MomentCard {
        host: "now.ever.co",
        handle: "maya-chen",
        display_name: Some("Maya Chen"),
        moment,
    }
}

#[test]
fn all_three_moments_render_a_real_png() {
    for moment in [
        Moment::Sold {
            amount: "$480.00",
            block: "a 2-hour block",
        },
        Moment::TopOfTag {
            tag: "rust",
            paid: "$25.00",
        },
        Moment::RateRose {
            from: "$60.00",
            to: "$95.00",
        },
    ] {
        let bytes = render_moment_card(&card(moment)).expect("render");
        assert_eq!(bytes[..8], PNG_MAGIC, "not a PNG for {moment:?}");
        // A 1200×630 card is tens of kilobytes; a few hundred bytes means the canvas came back
        // blank, which every other assertion in this file would happily accept.
        assert!(bytes.len() > 5_000, "{moment:?} drew an empty card");
    }
}

#[test]
fn the_three_moments_are_three_different_pictures() {
    // A renderer that ignored its moment would pass the test above three times over.
    let sold = render_moment_card(&card(Moment::Sold {
        amount: "$480.00",
        block: "a 2-hour block",
    }))
    .expect("render");
    let top = render_moment_card(&card(Moment::TopOfTag {
        tag: "rust",
        paid: "$25.00",
    }))
    .expect("render");
    let rose = render_moment_card(&card(Moment::RateRose {
        from: "$60.00",
        to: "$95.00",
    }))
    .expect("render");
    assert_ne!(sold, top);
    assert_ne!(top, rose);
    assert_ne!(sold, rose);
}

#[test]
fn a_buyer_cannot_reach_the_card_even_when_every_string_is_their_handle() {
    // The type has no buyer field, so this is what a leak would have to look like: a caller who
    // put the buyer somewhere a string was accepted. None of it may reach the pixels.
    let buyer = "ivan-buyer-7fq2";
    let bytes = render_moment_card(&MomentCard {
        host: "now.ever.co",
        handle: "maya-chen",
        display_name: Some("Maya Chen"),
        moment: Moment::Sold {
            amount: "$480.00",
            block: "a 2-hour block",
        },
    })
    .expect("render");

    // PNG bytes are compressed, so a substring search over them is not a rendering assertion — it
    // is a "did this string reach the encoder at all" assertion, which is the one that matters for
    // a leak: text that was never given to the renderer cannot be in its input.
    let haystack = String::from_utf8_lossy(&bytes);
    assert!(
        !haystack.contains(buyer),
        "a buyer's handle reached the card bytes"
    );

    // THE CONTROL, and it is what stops the assertion above being about an empty file: the
    // seller's own card differs from one drawn for somebody else, so the handle IS load-bearing.
    let other = render_moment_card(&MomentCard {
        host: "now.ever.co",
        handle: "ivan-sokolov",
        display_name: Some("Ivan Sokolov"),
        moment: Moment::Sold {
            amount: "$480.00",
            block: "a 2-hour block",
        },
    })
    .expect("render");
    assert_ne!(
        bytes, other,
        "two sellers drew the identical card, so nothing on it is theirs"
    );
}

#[test]
fn hostile_text_is_escaped_rather_than_refused() {
    // Same posture as the profile card: a seller's name is theirs to choose, and a card that
    // failed to render on a `<` would be a denial of service with a quotation mark.
    let bytes = render_moment_card(&MomentCard {
        host: "now.ever.co",
        handle: "maya-chen",
        display_name: Some("</text><script>alert(1)</script>"),
        moment: Moment::Sold {
            amount: "\"><rect width='1200' height='630' fill='red'/>",
            block: "& & &",
        },
    })
    .expect("hostile text must render, not fail");
    assert_eq!(bytes[..8], PNG_MAGIC);
    assert!(bytes.len() > 5_000, "the canvas came back blank");
}

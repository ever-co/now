// SPDX-License-Identifier: Apache-2.0
//! Moment cards: the one image a seller wants to post, drawn only from money that actually moved.
//!
//! # The rule that shapes this module
//!
//! **A moment card may only ever state a settled fact.** "Just sold for $480" is a claim about
//! money, made in a picture that will outlive the page it came from, on a network where nobody can
//! check it. A card drawn from a pending sale is a claim the product cannot stand behind — and
//! unlike a wrong number on a page, an image cannot be corrected once it is posted.
//!
//! So this renderer is pure and the *decision* lives at the route: `GET /og/moment/{handle}.png`
//! answers `404` unless the seller has a slot with `settled_at IS NOT NULL` and a
//! `release_state` that is not `refunded` — the same population `/v1/stats` counts. The pairing is
//! deliberate: the refusal and the render are tested together, because a refusal that passes
//! because the renderer is broken is not a refusal.
//!
//! # Buyer-anonymous, structurally
//!
//! [`Moment`] has nowhere to put a buyer. Not "the caller must not pass one" — there is no field,
//! so a future route cannot pass one by accident, and the test that asserts a buyer's handle never
//! appears is checking a property the type already guarantees. A sale is two people and only one of
//! them chose to be on a board.

use core::fmt::Write as _;

use ever_now_core::Result;

use crate::card::{clamp, frame, render_svg, xml_escape};

/// What happened, in the only three shapes a seller has to shout about.
///
/// Every string is already formatted by the caller — money is formatted where the currency is
/// known, and this module never touches an amount it could round.
#[derive(Debug, Clone, Copy)]
pub enum Moment<'a> {
    /// A block sold and settled. The amount is what the SELLER was paid, never what the buyer
    /// was charged — a card advertising someone's fee should not quietly include the platform's.
    Sold {
        /// The settled amount, formatted — `"$480.00"`.
        amount: &'a str,
        /// The block, in words — `"a 2-hour block"`.
        block: &'a str,
    },
    /// Top of a tag board for the day.
    TopOfTag {
        /// The tag, without its `#`.
        tag: &'a str,
        /// What the rank cost, formatted.
        paid: &'a str,
    },
    /// The public rate moved up, which on Ever Now means somebody paid more than the last person did.
    RateRose {
        /// The previous rate, formatted.
        from: &'a str,
        /// The new rate, formatted.
        to: &'a str,
    },
}

/// A moment card: whose it is, and what happened.
#[derive(Debug, Clone, Copy)]
pub struct MomentCard<'a> {
    /// The host this deployment answers on, for the address line.
    pub host: &'a str,
    /// The seller's handle.
    pub handle: &'a str,
    /// The seller's display name; `None` falls back to `@handle`.
    pub display_name: Option<&'a str>,
    /// What happened.
    pub moment: Moment<'a>,
}

/// The headline and the line under it, for one moment.
fn lines(moment: Moment<'_>) -> (String, String) {
    match moment {
        Moment::Sold { amount, block } => (
            xml_escape(&clamp(amount, 18)),
            format!("sold {}", xml_escape(&clamp(block, 40))),
        ),
        Moment::TopOfTag { tag, paid } => (
            format!("#1 in {}", xml_escape(&clamp(tag, 20))),
            format!("rank bought for {}", xml_escape(&clamp(paid, 18))),
        ),
        Moment::RateRose { from, to } => (
            xml_escape(&clamp(to, 18)),
            format!("rate rose from {}", xml_escape(&clamp(from, 18))),
        ),
    }
}

/// A moment card as PNG bytes.
///
/// # Errors
/// [`EverNowError::Internal`] when the render pipeline itself fails — never on hostile text, which is
/// escaped and clamped, exactly as the profile and tag cards are.
pub fn render_moment_card(card: &MomentCard<'_>) -> Result<Vec<u8>> {
    let fallback = format!("@{}", card.handle);
    let name = xml_escape(&clamp(card.display_name.unwrap_or(&fallback), 26));
    let (headline, under) = lines(card.moment);
    let the_frame = frame(&format!(
        "{}{}",
        card.host,
        ever_now_core::profile_path(card.handle)
    ));

    // The headline is the number and it is the biggest thing on the card, because that is the
    // whole reason somebody posts one. The name sits above it in the seller's own colour and the
    // qualifier below in the muted one, so the three read in the order they matter.
    let mut svg = String::new();
    let _ = write!(
        svg,
        r##"<svg width="1200" height="630" xmlns="http://www.w3.org/2000/svg">
  {the_frame}
  <text x="72" y="250" font-family="DejaVu Sans" font-size="38" fill="#8b98a5">{name}</text>
  <text x="72" y="360" font-family="DejaVu Sans" font-weight="bold" font-size="96" fill="#f2f5f7">{headline}</text>
  <text x="72" y="420" font-family="DejaVu Sans" font-size="36" fill="#c8d2da">{under}</text>
  <text x="1128" y="250" text-anchor="end" font-family="DejaVu Sans" font-size="26" fill="#4f8cff">SETTLED</text>
</svg>"##,
    );
    render_svg(&svg)
}

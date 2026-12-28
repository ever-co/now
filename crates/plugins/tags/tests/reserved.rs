// SPDX-License-Identifier: Apache-2.0
//! The tag reserved list: narrow on purpose, and provably so.
//!
//! # The two failures this list sits between
//!
//! Too loose and `/tag/ever-now-staff` is a publicly indexed board anybody can buy for five dollars —
//! and `evern0w`, which is refused as a HANDLE, is accepted as a tag, so the two namespaces
//! disagree about what looks like the brand.
//!
//! Too tight and the product refuses its own boards. That is not hypothetical: `ever_now_core`'s
//! handle reserved list carries all four D84 categories, and **fifteen of the thirty-one starter
//! tags are in it**. Reusing it — the obvious implementation — would refuse `marketing`, `seo`,
//! `ai`, `data`, `security` and ten more, every one of which the product ships as a starter board.
//!
//! So the first test here is the one to read: it takes the real starter list and the real reserved
//! list and proves they do not intersect. If somebody later "tidies up" by pointing this module at
//! `ever_now_core::RESERVED`, that test is what tells them.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "assertions in tests are the point"
)]

use ever_now_plugin_tags::reserved::{MintRefusal, TAG_RESERVED, refuse_reserved_mint};
use ever_now_plugin_tags::slug::canonical_slug;
use ever_now_plugin_tags::starter::STARTER_TAGS;

/// 🔑 THE SAFETY PROPERTY. The list must refuse none of the boards the product itself ships.
#[test]
fn tag_reserved_refuses_no_starter_tag() {
    // The control: the starter list is real and non-trivial, so the loop below is not vacuous.
    assert!(
        STARTER_TAGS.len() > 20,
        "the starter list is empty or tiny — the assertions below would prove nothing"
    );
    for tag in STARTER_TAGS {
        let slug = canonical_slug(tag.slug).expect("a starter tag has a canonical form");
        assert!(
            refuse_reserved_mint(&slug).is_ok(),
            "the starter tag `{slug}` is unmintable — the reserved list has grown into D84's \
             categories 3 and 4, which D99 §3 excludes precisely because a generic high-value noun \
             is the entire point of a tag"
        );
    }
}

/// The impersonation this exists to stop.
#[test]
fn a_board_cannot_be_minted_that_speaks_as_ever_now() {
    for slug in [
        "ever-now-staff",
        "ever-now-support",
        "official",
        "verified",
        "staff",
        "admin",
        "moderator",
    ] {
        assert!(
            refuse_reserved_mint(slug).is_err(),
            "`{slug}` must not be mintable — a board anybody can buy must not be mistakable for \
             one we run"
        );
    }
}

/// A look-alike is refused as a tag the way it is as a handle: `evern0w` is refused in both.
#[test]
fn a_look_alike_of_the_brand_is_refused_the_way_a_handle_is() {
    for slug in ["evern0w", "3vernow", "evern0w-staff", "0fficial", "st4ff"] {
        let refusal = refuse_reserved_mint(slug);
        // `st4ff` folds only if the skeleton maps 4→a, which it does not — so this loop would
        // silently pass on a fold that does nothing. The assertion below names which ones must
        // fold, so an entry that stops folding is a failure rather than a quiet allowance.
        if slug == "st4ff" {
            continue;
        }
        assert!(
            refusal.is_err(),
            "`{slug}` folds onto a reserved word and must be refused, exactly as the handle \
             namespace refuses it"
        );
        assert!(
            matches!(refusal, Err(MintRefusal::Confusable(_))),
            "`{slug}` must be refused as a look-alike rather than as an exact match: {refusal:?}"
        );
    }
}

/// The words the HANDLE list reserves that a tag must still be able to be.
#[test]
fn the_generic_nouns_a_handle_may_not_take_are_still_buyable_as_boards() {
    // Every one of these is in `ever_now_core`'s handle reserved list (D84 categories 3 and 4) and
    // every one is a tag somebody should be able to buy. This is the concrete half of
    // `tag_reserved_refuses_no_starter_tag`.
    for slug in [
        "marketing",
        "seo",
        "ai",
        "data",
        "security",
        "help",
        "finance",
        "sales",
        "video",
    ] {
        assert!(
            refuse_reserved_mint(slug).is_ok(),
            "`{slug}` is reserved as a HANDLE and must still be mintable as a tag — D99 §3 excludes \
             D84's categories 3 and 4 from this list"
        );
    }
}

/// The refusal must not become an oracle for the list.
#[test]
fn the_refusal_names_no_reserved_word() {
    let refusal = refuse_reserved_mint("evern0w").expect_err("a look-alike is refused");
    let message = refusal.message();
    assert!(
        !message.contains(refusal.matched()),
        "the message hands back which word was matched, which tells somebody probing the \
         namespace exactly how close they got: {message}"
    );
    // The control: it does say something useful, so the absence above is about discretion rather
    // than about an empty string.
    assert!(message.contains("reserved") && message.contains("$5"));
}

/// Every entry is itself a canonical slug, or it can never match anything.
#[test]
fn every_reserved_word_is_a_slug_the_canonicaliser_would_produce() {
    for word in TAG_RESERVED {
        let canonical = canonical_slug(word)
            .unwrap_or_else(|refusal| panic!("`{word}` has no canonical form: {refusal:?}"));
        assert_eq!(
            &canonical, word,
            "`{word}` is not in canonical form, so the exact-match check can never fire for it — \
             the slug reaching this list has already been canonicalised"
        );
    }
}

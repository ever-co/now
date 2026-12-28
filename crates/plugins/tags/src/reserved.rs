// SPDX-License-Identifier: Apache-2.0
//! Which tags nobody may mint (D74 §2.15 as re-scoped by D99 §3).
//!
//! # What this list is, and — more importantly — what it is not
//!
//! Any payer may mint any tag. That is the design, not an oversight: a tag board is a generic
//! high-value noun by definition, and the first person to pay for `marketing` gets it. D99 §3
//! scopes the exception narrowly to **Ever Now's own brand and authority terms** — the words that let
//! somebody stand up `/tag/ever-now-staff` for five dollars and be mistaken for us.
//!
//! 🛑 It deliberately does NOT reuse `ever_now_core`'s handle reserved list, and the reason is
//! measurable rather than stylistic: that list carries all four D84 categories, including the
//! third-party trademark seed and the generic high-value nouns held back from first-come sale.
//! **Fifteen of this product's own thirty-one starter tags are in it** — `marketing`, `seo`,
//! `ai`, `data`, `security`, `help` among them. A tag namespace that refused those would refuse
//! the boards the product ships with, which is the failure mode this module is written to avoid.
//! `tag_reserved_refuses_no_starter_tag` holds that, and it is the test to read first.
//!
//! # The `/tag/` route collisions D99 §3 also names
//!
//! There are none today: `/tag/{slug}` is a single dynamic segment with no static siblings under
//! it. That is a fact about the router now and not a permanent one, so the same reservation-first
//! regime the handle list documents applies here — **a static child of `/tag/` enters this list
//! before it ships**, never after.
//!
//! # And what this module leaves to the screen
//!
//! D99 §3 also names the AUP's content blocklist. That is not built here, deliberately: the AUP's
//! prohibitions are semantic CATEGORIES with prose descriptions (`ever_now_moderation_api::
//! Category`), not an enumerable word list, and deriving one from the prose would mean inventing
//! the very kind of broad word filter that would start refusing legitimate generic nouns. Content
//! is the moderation screen's job and it already runs on this path. Recorded as a deliberate
//! narrowing rather than an omission.

use ever_now_core::handle_skeleton;

/// Ever Now's brand and authority terms (D84 category 2), which nobody may mint as a tag board.
///
/// Every entry here answers one question: **could a reader mistake this board for Ever Now speaking?**
/// Business domains are not on it however official they sound — `billing`, `payments`, `legal` and
/// `finance` are things a person genuinely sells, and `finance` is a starter tag.
///
/// Additive and never subtractive without a ruling, exactly as the handle list is: releasing a
/// reserved slug is a later feature, not a file edit (D84 §b).
pub const TAG_RESERVED: &[&str] = &[
    // The brand itself.
    "ever-now",
    "evernow",
    "ever-now-com",
    // Speaking AS Ever Now.
    "ever-now-staff",
    "ever-now-team",
    "ever-now-support",
    "ever-now-official",
    "ever-now-admin",
    "ever-now-help",
    "ever-now-security",
    // Authority terms, unqualified. A board called `official` or `verified` is a claim about
    // standing that only the market can make.
    "official",
    "verified",
    "staff",
    "admin",
    "admins",
    "administrator",
    "administrators",
    "moderator",
    "moderators",
    "sysadmin",
    "root",
    "abuse",
    "trust-and-safety",
    "noreply",
    "no-reply",
];

/// Why a tag may not be minted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MintRefusal {
    /// The slug is one of Ever Now's own brand or authority terms.
    Reserved(&'static str),
    /// The slug is a look-alike of one — `evern0w` for `evernow` (D97 §4's fold).
    Confusable(&'static str),
}

impl MintRefusal {
    /// What to tell the person who typed it.
    ///
    /// Both variants say the same thing on purpose. Telling a claimant *which* reserved word their
    /// slug folded to is telling somebody probing the namespace exactly how close they got, and
    /// the difference is of no use to an honest claimant — who needs a different tag either way.
    #[must_use]
    pub const fn message(self) -> &'static str {
        "that tag is reserved: it names Ever Now itself or speaks with our authority, and a board \
         anybody could buy must not be mistakable for one we run. Any other tag is yours for $5."
    }

    /// The reserved word matched, for a log or a test. Never for the claimant.
    #[must_use]
    pub const fn matched(self) -> &'static str {
        match self {
            Self::Reserved(word) | Self::Confusable(word) => word,
        }
    }
}

/// May this canonical slug be minted as a tag board?
///
/// Call at the MINT — the claim that would create the board — and never on a read. A reserved slug
/// that somehow exists must still render: refusing it on the read path would turn a board holding
/// real money into a 422, which is a worse outcome than the board existing.
///
/// The confusable fold is the handle path's own [`handle_skeleton`], reused rather than
/// reimplemented: `evern0w` and `3vernow` fold to `evernow` there and must fold to it here, or the two
/// namespaces disagree about what looks like the brand: `evern0w` would be refused as a handle and
/// accepted as a tag.
///
/// # Errors
/// [`MintRefusal`] when the slug is reserved or folds onto something that is.
pub fn refuse_reserved_mint(slug: &str) -> Result<(), MintRefusal> {
    if let Some(word) = TAG_RESERVED.iter().copied().find(|word| *word == slug) {
        return Err(MintRefusal::Reserved(word));
    }
    let skeleton = handle_skeleton(slug);
    if let Some(word) = TAG_RESERVED
        .iter()
        .copied()
        .find(|word| handle_skeleton(word) == skeleton)
    {
        return Err(MintRefusal::Confusable(word));
    }
    Ok(())
}

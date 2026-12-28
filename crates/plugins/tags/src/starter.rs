// SPDX-License-Identifier: Apache-2.0
//! The thirty starter tags (D100), as **data**.
//!
//! # Why this list is code and not a document
//!
//! D84 §c fixed the count, D99 §2 fixed the process and D100 fixed the list itself. This
//! array is that list, in code. A table in a
//! document cannot be seeded, cannot be asserted against, and cannot stop a thirty-first tag from
//! quietly joining the set: the rule is "exactly the 30", and the array
//! gives a test something to count.
//!
//! So the list lives here, beside [`crate::slug`], which is the one module that already decides
//! what a legal tag looks like. Every entry is canonical under [`crate::slug::canonical`] and a
//! test in `tests/starter_tags.rs` proves it, which means the seeded set can never contain a slug
//! the product would refuse at its own door.
//!
//! # What being a starter tag does and does not mean
//!
//! **It does not reserve anything.** A starter tag is claimable by anyone on the same terms as a
//! tag minted this morning; there is no privileged rank, no protected slug and no different fee.
//! The set exists so that early claimants converge on
//! `marketing` instead of inventing `marketing-services`, `growth-marketing` and `mktg` and
//! splitting one bidding war three ways.
//!
//! **It is the one thing D61 permits Ever Now to seed.** That ruling is blunt — *"for MVP let's forget
//! about the idea of pre-seeding anything except tags / boards"* — because a tag contains no
//! personal data and describes nobody. Seeding a *person* is post-MVP and private-until-claimed;
//! seeding a *concept* is this list. Nothing in this module may ever grow a display name, a rate
//! or a seller.
//!
//! # The groups are here for the same reason the slugs are
//!
//! D100 arranges the thirty into seven groups, and every surface that shows the set — the tag
//! index, the claim picker, the cold-start docs — wants that arrangement. Rebuilding it from a
//! hand-written switch on each surface is how two pages end up disagreeing about whether `seo` is
//! Marketing or Software.

/// One of D100's seven groupings. The order of the variants is the order D100 lists them in, and
/// [`STARTER_TAGS`] is stored in that order so a caller that wants the document's arrangement gets
/// it by iterating rather than by sorting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum StarterGroup {
    /// Software.
    Software,
    /// Design & product.
    DesignAndProduct,
    /// Marketing.
    Marketing,
    /// Business.
    Business,
    /// Creator & coaching.
    CreatorAndCoaching,
    /// Trades & local.
    TradesAndLocal,
    /// AI & agents.
    AiAndAgents,
}

impl StarterGroup {
    /// The group's name, spelled the way D100 spells it.
    ///
    /// Reader-facing copy, so it is the document's words and not a de-camel-cased variant name.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Software => "Software",
            Self::DesignAndProduct => "Design & product",
            Self::Marketing => "Marketing",
            Self::Business => "Business",
            Self::CreatorAndCoaching => "Creator & coaching",
            Self::TradesAndLocal => "Trades & local",
            Self::AiAndAgents => "AI & agents",
        }
    }
}

/// A starter tag: its canonical slug and the group D100 files it under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StarterTag {
    /// The canonical slug — already legal under [`crate::slug::canonical`].
    pub slug: &'static str,
    /// D100's grouping.
    pub group: StarterGroup,
}

/// How many starter tags there are. Named rather than left implicit because D84 §c ruled the
/// *count*, and a reader of a failing test deserves to see the ruling's number rather than infer
/// it from an array length.
pub const STARTER_TAG_COUNT: usize = 30;

/// D100's thirty, in D100's order.
///
/// 🛑 **Do not add to this list to "help" a demo look busier.** The count is a ruling: D61 explains
/// that every one of these boards is empty on day one, and more starter tags means claimants spread
/// thinner across deader boards. Changing the set is a ruling, recorded in the decision
/// log, and `tests/starter_tags.rs` will fail until the document and this array agree.
pub const STARTER_TAGS: [StarterTag; STARTER_TAG_COUNT] = [
    // Software
    tag("engineering", StarterGroup::Software),
    tag("backend", StarterGroup::Software),
    tag("frontend", StarterGroup::Software),
    tag("mobile", StarterGroup::Software),
    tag("security", StarterGroup::Software),
    tag("data", StarterGroup::Software),
    // Design & product
    tag("design", StarterGroup::DesignAndProduct),
    tag("product", StarterGroup::DesignAndProduct),
    tag("ux", StarterGroup::DesignAndProduct),
    tag("branding", StarterGroup::DesignAndProduct),
    // Marketing
    tag("marketing", StarterGroup::Marketing),
    tag("seo", StarterGroup::Marketing),
    tag("content", StarterGroup::Marketing),
    tag("social", StarterGroup::Marketing),
    // Business
    tag("strategy", StarterGroup::Business),
    tag("finance", StarterGroup::Business),
    tag("hr", StarterGroup::Business),
    tag("sales", StarterGroup::Business),
    // Creator & coaching
    tag("coaching", StarterGroup::CreatorAndCoaching),
    tag("career", StarterGroup::CreatorAndCoaching),
    tag("writing", StarterGroup::CreatorAndCoaching),
    tag("video", StarterGroup::CreatorAndCoaching),
    // Trades & local
    tag("electrical", StarterGroup::TradesAndLocal),
    tag("plumbing", StarterGroup::TradesAndLocal),
    tag("photography", StarterGroup::TradesAndLocal),
    tag("translation", StarterGroup::TradesAndLocal),
    // AI & agents
    tag("ai", StarterGroup::AiAndAgents),
    tag("prompt-engineering", StarterGroup::AiAndAgents),
    tag("automation", StarterGroup::AiAndAgents),
    tag("compute", StarterGroup::AiAndAgents),
];

/// Terser than a struct literal thirty times over, and `const` so the array stays a compile-time
/// constant rather than something built at first use.
const fn tag(slug: &'static str, group: StarterGroup) -> StarterTag {
    StarterTag { slug, group }
}

/// Just the slugs, in D100's order — the shape a seeder or an index wants.
#[must_use]
pub fn starter_slugs() -> Vec<&'static str> {
    STARTER_TAGS.iter().map(|entry| entry.slug).collect()
}

/// Whether a slug is one of the thirty.
///
/// Takes the slug **as given** and does not canonicalise it: the caller decides whether it is
/// asking about raw input (canonicalise first) or about a slug the store already holds. Silently
/// canonicalising here would make `is_starter("Marketing")` true while `/tag/Marketing` 404s, and
/// the two answers must not differ.
#[must_use]
pub fn is_starter(slug: &str) -> bool {
    STARTER_TAGS.iter().any(|entry| entry.slug == slug)
}

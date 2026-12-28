// SPDX-License-Identifier: Apache-2.0
//! The canonical form of a tag slug.
//!
//! # Why this exists at all
//!
//! A tag is paid into existence: the first claim that clears $5 mints it. Without a canonical
//! form the slug would be whatever arrived in the URL path, unexamined — so `Marketing`,
//! `marketing` and `marketing-` would be three different boards, each with its own claims, its own
//! ranking and its own money.
//!
//! That is not a tidiness problem, it is a revenue problem: *"`seo`,
//! `search-engine-optimization` and `seo-services` splitting one bidding war into three tepid
//! boards."* One board with six bidders is worth more to everybody on it — including Ever Now — than
//! three boards with two. Case and punctuation are the split this module can close on its own; the
//! synonym half needs the picker's "did you mean" step and the merge tool needs an admin who can
//! authorise it, so neither is here.
//!
//! # The rules, and where each comes from
//!
//! Doc 03 §2.6 states the canonical form: lowercase ASCII `[a-z0-9-]`, 2–40 characters, no leading
//! or trailing hyphens and no doubled ones, Unicode transliterated at entry, and **no
//! auto-singularisation** — `sales` and `sale` stay different tags, because guessing that they are
//! the same is wrong often enough to merge two real boards by accident.
//!
//! # Transliteration: what this does, and what it refuses
//!
//! NFKD decomposition splits an accented letter into its base plus a combining mark, so keeping
//! only the ASCII survivors turns `café` into `cafe` and `Müller` into `muller` without a lookup
//! table to maintain or get wrong. It is generic over every Latin diacritic rather than a list
//! somebody remembered to extend.
//!
//! Scripts with no ASCII decomposition — CJK, Cyrillic, Arabic — survive nothing, and this module
//! **refuses** them rather than inventing a slug. That is deliberate and it is a deviation from
//! §2.6's bare word "transliterated", so it is stated rather than hidden: mapping `日本語` through
//! a romanisation table would produce a slug its own claimant cannot recognise, and mapping it to
//! hyphens would silently mint the tag `---`. A refusal that says *this tag needs a Latin name* is
//! the honest answer until somebody rules otherwise, and it is a smaller mistake to correct than a
//! board full of claims under a name nobody meant.

use unicode_normalization::UnicodeNormalization as _;

/// The shortest a canonical slug may be. Measured AFTER canonicalisation, so `a---`
/// is one character rather than four.
pub const SLUG_MIN: usize = 2;
/// The longest a canonical slug may be, measured the same way.
pub const SLUG_MAX: usize = 40;

/// Why a slug has no canonical form. Each variant is a different thing to tell the claimant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlugRefusal {
    /// Nothing survived canonicalisation — punctuation only, or a script with no ASCII form.
    NoAsciiForm,
    /// Fewer than [`SLUG_MIN`] characters survived.
    TooShort,
    /// More than [`SLUG_MAX`] characters survived.
    TooLong,
}

impl SlugRefusal {
    /// What to tell the person who typed it. Says what to do, not merely what was wrong.
    #[must_use]
    pub const fn message(self) -> &'static str {
        match self {
            Self::NoAsciiForm => {
                "that tag has no Latin form. Tags are lowercase letters, digits and hyphens"
            }
            Self::TooShort => "that tag is too short. Tags are 2 to 40 characters",
            Self::TooLong => "that tag is too long. Tags are 2 to 40 characters",
        }
    }
}

/// The canonical form of `input`, or why it has no canonical form.
///
/// Idempotent by construction: canonicalising a canonical slug returns it unchanged, which is the
/// property that lets a caller apply this on both the read and the write path without a stored
/// slug ever drifting from what a fresh request would produce.
///
/// # Errors
/// [`SlugRefusal`] when nothing usable survives, or when what survives is outside 2–40 characters.
pub fn canonical_slug(input: &str) -> Result<String, SlugRefusal> {
    // NFKD first, then keep only ASCII: the decomposition puts the base letter and its combining
    // mark next to each other, and the mark is never ASCII. Compatibility decomposition (K) also
    // folds the typographic look-alikes a claimant's editor inserts for them — a full-width `Ｍ`
    // becomes `M`, a ligature `ﬁ` becomes `fi` — which would otherwise mint a second board that
    // looks identical to the first in every place it is ever displayed.
    let folded: String = input.nfkd().filter(char::is_ascii).collect();

    let mut slug = String::with_capacity(folded.len());
    for character in folded.chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
        } else if !slug.ends_with('-') {
            // Every run of anything else collapses to ONE hyphen, and the `ends_with` guard is
            // what makes "doubled hyphens" impossible rather than merely checked for afterwards.
            // A leading run pushes nothing, because `slug` is still empty and does not end with a
            // hyphen — so it is trimmed below rather than never written. Both orders are correct;
            // this one keeps the loop to a single branch.
            slug.push('-');
        }
    }

    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        return Err(SlugRefusal::NoAsciiForm);
    }
    if trimmed.len() < SLUG_MIN {
        return Err(SlugRefusal::TooShort);
    }
    if trimmed.len() > SLUG_MAX {
        return Err(SlugRefusal::TooLong);
    }
    Ok(trimmed.to_owned())
}

/// Whether `slug` is already canonical — cheap, and the question a redirect asks.
///
/// A caller that only needs "should I 301 this?" should not have to compare two allocations and
/// decide what an error means.
#[must_use]
pub fn is_canonical(slug: &str) -> bool {
    canonical_slug(slug).is_ok_and(|canonical| canonical == slug)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_and_punctuation_collapse_to_one_board() {
        // The split this module exists to close: four spellings, one board.
        for spelling in ["Marketing", "marketing", "MARKETING", " marketing "] {
            assert_eq!(
                canonical_slug(spelling).as_deref(),
                Ok("marketing"),
                "{spelling}"
            );
        }
    }

    #[test]
    fn hyphens_never_lead_trail_or_double() {
        assert_eq!(canonical_slug("-seo-").as_deref(), Ok("seo"));
        assert_eq!(
            canonical_slug("seo--services").as_deref(),
            Ok("seo-services")
        );
        assert_eq!(
            canonical_slug("seo   services").as_deref(),
            Ok("seo-services")
        );
        assert_eq!(canonical_slug("--a--b--").as_deref(), Ok("a-b"));
    }

    #[test]
    fn latin_diacritics_fold_to_their_base_letters() {
        // Generic through NFKD rather than a table: no entry to forget.
        assert_eq!(canonical_slug("café").as_deref(), Ok("cafe"));
        assert_eq!(canonical_slug("Müller").as_deref(), Ok("muller"));
        assert_eq!(
            canonical_slug("naïve-search").as_deref(),
            Ok("naive-search")
        );
    }

    #[test]
    fn look_alikes_an_editor_inserts_fold_too() {
        // Compatibility decomposition. Without the K these mint a second board that is visually
        // identical to the first everywhere it is ever shown.
        assert_eq!(canonical_slug("Ｍarketing").as_deref(), Ok("marketing"));
        assert_eq!(canonical_slug("ﬁnance").as_deref(), Ok("finance"));
    }

    #[test]
    fn a_script_with_no_ascii_form_is_refused_rather_than_mangled() {
        // The alternative is minting the tag `---`, or a romanisation its own claimant would not
        // recognise. Both are worse than saying no.
        assert_eq!(canonical_slug("日本語"), Err(SlugRefusal::NoAsciiForm));
        assert_eq!(canonical_slug("!!!"), Err(SlugRefusal::NoAsciiForm));
        assert_eq!(canonical_slug(""), Err(SlugRefusal::NoAsciiForm));
    }

    #[test]
    fn the_length_bounds_are_measured_after_canonicalisation_not_before() {
        // "a" is one character before and after; "a---" is four before and one after. Measuring
        // the INPUT would accept the second, mint a one-character tag, and put it out of reach of
        // every rule that assumes two.
        assert_eq!(canonical_slug("a"), Err(SlugRefusal::TooShort));
        assert_eq!(canonical_slug("a---"), Err(SlugRefusal::TooShort));
        assert_eq!(
            canonical_slug(&"x".repeat(SLUG_MAX)).map(|s| s.len()),
            Ok(SLUG_MAX)
        );
        assert_eq!(
            canonical_slug(&"x".repeat(SLUG_MAX + 1)),
            Err(SlugRefusal::TooLong)
        );
    }

    #[test]
    fn sales_and_sale_stay_different_tags() {
        // §2.6, explicitly: no auto-singularisation, "too error-prone". Guessing these are the
        // same merges two real boards and the money on them.
        assert_ne!(
            canonical_slug("sales").expect("canonical"),
            canonical_slug("sale").expect("canonical")
        );
    }

    /// Idempotence is what lets a caller apply this on the read AND the write path. Without it a
    /// stored slug could differ from what a fresh request canonicalises to, and a board would
    /// answer for a name it does not have.
    #[test]
    fn canonicalising_a_canonical_slug_changes_nothing() {
        for input in ["Marketing", "seo--services", "café", " -- a -- b -- "] {
            let once = canonical_slug(input).expect("canonical");
            let twice = canonical_slug(&once).expect("canonical again");
            assert_eq!(once, twice, "{input}");
            assert!(is_canonical(&once), "{once} should report as canonical");
        }
    }

    /// The control for `is_canonical`: it must say NO to something, or it is a constant.
    #[test]
    fn is_canonical_refuses_the_forms_it_exists_to_catch() {
        for input in [
            "Marketing",
            "seo--services",
            "-seo",
            "seo-",
            "café",
            "日本語",
        ] {
            assert!(!is_canonical(input), "{input} must not report as canonical");
        }
    }
}

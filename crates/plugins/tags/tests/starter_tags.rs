// SPDX-License-Identifier: Apache-2.0
//! The starter set is exactly D100's thirty, and every one of them is a slug the product accepts.
//!
//! Matrix row 74 asks for "exactly the 30". Before [`ever_now_plugin_tags::starter`] existed there
//! was nothing to count: the list lived in a markdown table, and a thirty-first entry — or a
//! `Marketing` with a capital M, or a duplicate — would have reached a live board before anyone
//! noticed.
//!
//! Every assertion here carries a control, because the failure these tests exist to catch is the
//! vacuous pass. "No tag is illegal" is trivially true of an empty list, so the count is asserted
//! first and separately; "the set is what the document says" is worth nothing unless a tag the
//! document does NOT list is shown to be absent.

use std::collections::BTreeSet;

use ever_now_plugin_tags::slug::canonical_slug;
use ever_now_plugin_tags::starter::{
    STARTER_TAG_COUNT, STARTER_TAGS, StarterGroup, is_starter, starter_slugs,
};

#[test]
fn the_starter_set_is_exactly_thirty() {
    assert_eq!(
        STARTER_TAGS.len(),
        30,
        "D84 §c ruled the count and D100 ruled the list; changing either takes a new ruling"
    );
    assert_eq!(
        STARTER_TAG_COUNT,
        STARTER_TAGS.len(),
        "the named count and the array have drifted apart, so one of them is lying to a reader"
    );
}

#[test]
fn every_starter_tag_is_already_canonical() {
    // The control first: if `canonical_slug` were accidentally the identity function this test
    // would pass on any input at all, which is the shape of a vacuous gate.
    assert_eq!(
        canonical_slug("Marketing Services").as_deref(),
        Ok("marketing-services"),
        "the canonicaliser is not doing anything, so the assertions below prove nothing"
    );

    for entry in STARTER_TAGS {
        assert_eq!(
            canonical_slug(entry.slug).as_deref(),
            Ok(entry.slug),
            "starter tag `{}` is not in canonical form, so `/tag/{}` would 301 away from the \
             slug we seeded",
            entry.slug,
            entry.slug
        );
    }
}

#[test]
fn no_starter_tag_appears_twice() {
    let unique: BTreeSet<&str> = starter_slugs().into_iter().collect();
    assert_eq!(
        unique.len(),
        STARTER_TAGS.len(),
        "a duplicated starter tag splits one board's claims across two seeded entries — the exact \
         fragmentation the set exists to prevent"
    );
}

#[test]
fn the_set_is_stored_in_the_documents_group_order() {
    // D100 lists the seven groups in this order and the document's table is read top to bottom by
    // every surface that renders it. An array sorted some other way would silently re-order the
    // tag index without anybody editing the tag index.
    let mut seen: Vec<StarterGroup> = Vec::new();
    for entry in STARTER_TAGS {
        if seen.last() != Some(&entry.group) {
            assert!(
                !seen.contains(&entry.group),
                "group `{}` appears in two separate runs of the array; the document groups it once",
                entry.group.label()
            );
            seen.push(entry.group);
        }
    }
    assert_eq!(
        seen,
        vec![
            StarterGroup::Software,
            StarterGroup::DesignAndProduct,
            StarterGroup::Marketing,
            StarterGroup::Business,
            StarterGroup::CreatorAndCoaching,
            StarterGroup::TradesAndLocal,
            StarterGroup::AiAndAgents,
        ],
        "the group order no longer matches D100's table"
    );
}

#[test]
fn membership_is_by_exact_slug_and_a_non_starter_is_refused() {
    assert!(is_starter("engineering"), "a listed tag must be recognised");
    // The controls. `devops` is one of D100's twelve documented CUTS — it is the single most
    // likely thing for somebody to re-add "because it is obviously a category", so it is named
    // here on purpose. `Engineering` proves membership is not silently case-folded: if it were,
    // `is_starter` would answer yes for a string `/tag/Engineering` 404s on.
    assert!(
        !is_starter("devops"),
        "`devops` was cut by D100 (it splits `engineering`); re-adding it needs a ruling"
    );
    assert!(
        !is_starter("Engineering"),
        "membership must be by exact canonical slug, or it disagrees with the route"
    );
}

#[test]
fn the_thirty_slugs_are_the_thirty_the_decision_log_lists() {
    // Written out rather than derived from the array, deliberately: a test that reads the same
    // constant it is checking can only ever agree with itself. This is the transcription of
    // D100's list, and it is what turns an edit of that array into a red
    // test instead of a silent change of the seeded market.
    let expected = [
        "engineering",
        "backend",
        "frontend",
        "mobile",
        "security",
        "data",
        "design",
        "product",
        "ux",
        "branding",
        "marketing",
        "seo",
        "content",
        "social",
        "strategy",
        "finance",
        "hr",
        "sales",
        "coaching",
        "career",
        "writing",
        "video",
        "electrical",
        "plumbing",
        "photography",
        "translation",
        "ai",
        "prompt-engineering",
        "automation",
        "compute",
    ];
    assert_eq!(starter_slugs(), expected, "D100's list has changed");
}

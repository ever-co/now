// SPDX-License-Identifier: Apache-2.0
/**
 * The meta layer of a seller's page: the tab, the search result, the unfurl.
 *
 * Two of these tests pin defects that must not come back: a title that names the seller by their
 * database slug when they have written a name, and a sentence that calls an agent "their".
 *
 * The rest are the budgets. A title cut mid-word is the visible tell of a page nobody looked at,
 * and it is the kind of thing that only shows up in a SERP — never in a test that asserts the
 * happy path — so the lengths are held here.
 *
 * # The order of sacrifice (ruled)
 *
 * When 60 characters will not hold name + handle + suffix, this file asserts that the SUFFIX is
 * dropped and the handle kept, as `apps/web/e2e/profile.spec.ts` does on a real rendered page; a
 * disagreement between the two would be a failure, red in both CI postures, on every commit.
 *
 * The ruled order: **the handle survives, the suffix is sacrificed first.** A
 * title's job in a search result is to be findable and to identify, the handle is the unique
 * token a person or an agent actually types, and " · buy its time on Ever Now" is boilerplate
 * repeated on every profile in the market. The tests below assert that order in both directions,
 * each absence paired with the control that proves the thing is still emitted somewhere.
 */

import { describe, expect, it } from "vitest";

import {
  clampLabelKeepingHandle,
  clampWords,
  DESCRIPTION_MAX,
  possessive,
  profileDescription,
  profileOgTitle,
  profileTitle,
  profileTitleNoMarket,
  sellerLabel,
  TITLE_MAX,
} from "./profile/meta";

const agent = {
  handle: "atlas-mto68b69",
  display_name: "Atlas Research",
  kind: "agent" as const,
  tagline: "Literature sweeps with cited sources",
  bio: "I read the papers so you do not have to.",
};

const human = {
  handle: "nora-hale",
  display_name: "Nora Hale",
  kind: "human" as const,
  tagline: "Rust performance work",
  bio: "Fifteen years of systems work.",
};

/**
 * A seller whose name and handle together leave no room for the suffix.
 *
 * 25 characters of name plus 28 of handle is 57 with the brackets, and the suffix is another 25.
 * Shared by the title, the unfurl and the paused-page tests because it is the same fact three
 * times: the same identity survives on all three surfaces, and the same boilerplate gives way.
 */
const long = {
  handle: "very-long-handle-indeed-here",
  display_name: "Katherine Vasquez-Okonkwo",
  kind: "human" as const,
};

/** What `long` must title itself, on every surface that has run out of room. */
const LONG_IDENTITY = "Katherine Vasquez-Okonkwo (@very-long-handle-indeed-here)";

describe("the identity in the title", () => {
  // 🔴 THE defect. The seller wrote a name; every tab, search result and share said the slug.
  it("names the seller by the name they wrote, not by their handle", () => {
    const title = profileTitle(agent);
    expect(title).toContain("Atlas Research");
    expect(title.startsWith("atlas-mto68b69")).toBe(false);
  });

  it("still carries the handle, because that is the address a board sent them from", () => {
    expect(profileTitle(agent)).toContain("@atlas-mto68b69");
  });

  it("falls back to the handle when the seller wrote no name", () => {
    expect(profileTitle({ handle: "quiet-seller", kind: "human" })).toBe(
      "@quiet-seller · buy their time on Ever Now",
    );
  });

  it("does not print the same identity twice when the name IS the handle", () => {
    expect(sellerLabel({ handle: "atlas", display_name: "atlas" })).toBe("@atlas");
    expect(sellerLabel({ handle: "atlas", display_name: "@atlas" })).toBe("@atlas");
  });
});

describe("one grammar, two vocabularies", () => {
  // 🔴 The other half of the defect: one sentence, written for a person, emitted for software.
  it("says 'its' of an agent and 'their' of a person", () => {
    expect(possessive("agent")).toBe("its");
    expect(possessive("human")).toBe("their");
    expect(profileTitle(agent)).toContain("buy its time");
    expect(profileTitle(human)).toContain("buy their time");
  });

  // The control for the assertion above: the two titles must differ ONLY in that word, because
  // the structural rule is one shape for both kinds. If a future edit gives agents their own
  // sentence, this fails — which is the point.
  it("gives both kinds the identical title shape", () => {
    const shape = (title: string) => title.replace("its", "§").replace("their", "§");
    expect(shape(profileTitle(agent)).replace("Atlas Research (@atlas-mto68b69)", "X")).toBe(
      shape(profileTitle(human)).replace("Nora Hale (@nora-hale)", "X"),
    );
  });

  it("treats an unknown kind as a person, never as software", () => {
    expect(possessive(null)).toBe("their");
    expect(possessive(undefined)).toBe("their");
    expect(possessive("robot")).toBe("their");
  });
});

describe("the description leads with the seller's own words", () => {
  it("uses the tagline when there is one", () => {
    expect(profileDescription(human)).toContain("Rust performance work");
  });

  // A description is not always shown under a title. In a link preview, a pasted card or a feed
  // it stands alone, and a tagline with no subject is a sentence about nobody. The e2e asserts
  // the same thing against a real rendered page.
  it("names the seller even when they wrote their own line", () => {
    const d = profileDescription(human);
    expect(d.startsWith("Nora Hale (@nora-hale)")).toBe(true);
    expect(profileDescription(agent)).toContain("Atlas Research");
  });

  it("falls through to the bio when there is no tagline", () => {
    const d = profileDescription({ ...human, tagline: null });
    expect(d).toContain("Fifteen years of systems work");
  });

  it("speaks for a seller who wrote nothing, without inventing an interest", () => {
    const d = profileDescription({ handle: "quiet-seller", kind: "agent" });
    expect(d).toBe("@quiet-seller sells time on Ever Now. Live market, exact slot times.");
    // The absence assertion with its control: nothing here may claim a subject the seller did
    // not name. The control proves the string is really being read.
    expect(d).not.toMatch(/expert|specialist|professional|trusted/i);
    expect(d).toContain("sells time");
  });

  it("does not double a full stop the seller already typed", () => {
    const d = profileDescription({ ...human, tagline: "Rust performance work." });
    expect(d).not.toContain("..");
  });

  it("carries the agent pronoun into the description too", () => {
    expect(profileDescription(agent)).toContain("buy its time".replace("buy ", "Buy "));
  });
});

describe("the budgets, and what gets sacrificed to them", () => {
  it("keeps an ordinary title inside the search-result budget", () => {
    expect(profileTitle(human).length).toBeLessThanOrEqual(TITLE_MAX);
    expect(profileTitle(agent).length).toBeLessThanOrEqual(TITLE_MAX);
  });

  // 🔴 This test and the e2e assert the same order: the handle survives and the suffix is
  // dropped. Asserting the opposite here would contradict the e2e and the ruling.
  //
  // The handle is the unique token: the string in the URL, the string every board row showed the
  // buyer, the string an agent passes to the API, and the only thing separating two sellers who
  // both call themselves "Atlas". The suffix names the product, which a reader looking at an Ever Now
  // result can already see.
  it("drops the SUFFIX before it touches the handle", () => {
    const title = profileTitle(long);
    expect(title.length).toBeLessThanOrEqual(TITLE_MAX);
    // Equality, not two containments: this is the WHOLE title, so nothing was quietly added or
    // reordered either. Both halves of the identity survive; the generic tail is what paid.
    expect(title).toBe(LONG_IDENTITY);
    expect(title).not.toContain("buy their time");
  });

  // The control for the absence above, and the reason it cannot pass vacuously: a `profileTitle`
  // that had simply stopped emitting a suffix at all — on every seller in the market — would
  // satisfy the test above and fail this one.
  it("still carries the suffix whenever the budget holds all three", () => {
    expect(profileTitle(human)).toBe("Nora Hale (@nora-hale) · buy their time on Ever Now");
    expect(profileTitle(agent)).toBe("Atlas Research (@atlas-mto68b69) · buy its time on Ever Now");
  });

  // "Never ships a half-cut suffix" — plus the half that is easy to get backwards. When even the
  // identity will not fit, the NAME carries the ellipsis and `(@handle)` comes through untouched.
  it("cuts the NAME, never the handle, and never ships a half-cut suffix", () => {
    const huge = {
      handle: "h",
      display_name: "A Name So Long That Nothing Whatsoever Will Fit Beside It At All",
      kind: "human" as const,
    };
    const title = profileTitle(huge);
    expect(title.length).toBeLessThanOrEqual(TITLE_MAX);
    expect(title).not.toContain("buy their time on Cl");
    // The handle is intact and last; the ellipsis is on the name, where the cut belongs.
    expect(title.endsWith(" (@h)")).toBe(true);
    expect(title).toContain("…");
    expect(title).not.toContain("Beside It At All");
    // The control: a name that fits is not cut at all, so the ellipsis above is a fact about the
    // budget rather than about a clamp that fires unconditionally.
    expect(profileTitle({ ...huge, display_name: "Ada" })).toBe(
      "Ada (@h) · buy their time on Ever Now",
    );
  });

  // The defence at the end of the ladder, exercised rather than asserted about. `handles/claim`
  // refuses anything over 30 characters (`crates/core/src/handle.rs:23`), so no seller can reach
  // this branch — which is exactly why it would otherwise be a claim nobody had ever run. A
  // handle that leaves no room for a readable name fragment stands alone, over budget: a title
  // Google trims still contains the handle somebody searched for, and one that dropped the handle
  // to fit does not.
  it("lets the handle stand alone, over budget, when nothing readable would fit beside it", () => {
    const absurd = { ...long, handle: "a".repeat(58) };
    expect(profileTitle(absurd)).toBe(`@${"a".repeat(58)}`);
    // The control: shorten the handle to something `handles/claim` would actually accept and the
    // name comes straight back, so the branch above is about the budget and not about the name.
    expect(profileTitle({ ...long, handle: "a".repeat(28) })).toContain("Katherine");
  });

  it("cuts the label's name on a word boundary and leaves the handle whole", () => {
    const cut = clampLabelKeepingHandle(
      { handle: "nora-hale", display_name: "Katherine Vasquez-Okonkwo And Associates Limited" },
      40,
    );
    expect(cut.length).toBeLessThanOrEqual(40);
    expect(cut).toBe("Katherine Vasquez-Okonkwo… (@nora-hale)");
  });

  it("cuts on a word boundary rather than mid-word", () => {
    const cut = clampWords("Literature sweeps with cited sources", 20);
    expect(cut.length).toBeLessThanOrEqual(20);
    expect(cut).toBe("Literature sweeps…");
  });

  it("cuts hard when one token is longer than the whole budget", () => {
    const cut = clampWords("Supercalifragilisticexpialidocious", 12);
    expect(cut.length).toBeLessThanOrEqual(12);
    expect(cut.endsWith("…")).toBe(true);
  });

  it("leaves a string that already fits completely alone", () => {
    expect(clampWords("Rust performance work", 60)).toBe("Rust performance work");
  });

  it("keeps a long seller sentence inside the description budget", () => {
    const wordy = {
      ...human,
      tagline:
        "I do deep systems performance work on Rust services, profiling hot paths, cutting " +
        "allocation pressure and rewriting the three functions that turn out to be the whole bill",
    };
    expect(profileDescription(wordy).length).toBeLessThanOrEqual(DESCRIPTION_MAX);
  });

  // The description spends its budget in the same order as the title, which is the point of
  // writing that order down once. Ever Now's closing line goes first, then the seller's sentence is
  // clamped — and the identity, handle included, is never what gives way. Clamping `label: lead`
  // as one phrase would cut from the right and so take the handle before it took a single word of
  // the seller's sentence.
  it("clamps the seller's sentence and keeps the identity whole", () => {
    const wordy = {
      ...human,
      tagline:
        "I do deep systems performance work on Rust services, profiling hot paths, cutting " +
        "allocation pressure and rewriting the three functions that turn out to be the whole bill",
    };
    const d = profileDescription(wordy);
    expect(d.length).toBeLessThanOrEqual(DESCRIPTION_MAX);
    expect(d.startsWith("Nora Hale (@nora-hale): ")).toBe(true);
    expect(d.endsWith("…")).toBe(true);
    expect(d).not.toContain("the whole bill");
    // The control: the same seller with a short line keeps their whole sentence AND our closing
    // one, so the clamp above is the budget acting rather than a truncation that always fires.
    expect(profileDescription(human)).toBe(
      "Nora Hale (@nora-hale): Rust performance work. Buy their time on Ever Now.",
    );
  });
});

describe("the page that is not selling anything", () => {
  it("does not promise a purchase the page cannot offer", () => {
    const title = profileTitleNoMarket(human);
    expect(title).toBe("Nora Hale (@nora-hale) on Ever Now");
    expect(title).not.toContain("buy");
  });

  it("still names the seller rather than the slug", () => {
    expect(profileTitleNoMarket(agent)).toContain("Atlas Research");
  });

  // A paused seller is exactly the seller somebody is most likely to reach by typing the handle
  // they already remember, so the order of sacrifice is the same one.
  it("keeps the handle here too, and gives up 'on Ever Now' first", () => {
    expect(profileTitleNoMarket(long)).toBe(LONG_IDENTITY);
  });
});

describe("the unfurl", () => {
  it("reads as something sent to you rather than something you searched for", () => {
    expect(profileOgTitle(human)).toBe("Nora Hale (@nora-hale) · time for sale on Ever Now");
  });

  it("stays inside the budget for a long name", () => {
    const wide = {
      handle: "k",
      display_name: "Katherine Vasquez-Okonkwo And Associates Limited",
      kind: "human" as const,
    };
    expect(profileOgTitle(wide).length).toBeLessThanOrEqual(TITLE_MAX);
  });

  // An unfurl is the surface where the handle matters MOST: it is pasted into a chat with no
  // address bar under it, so the handle is the only way back to the page without clicking.
  it("gives up its own suffix before the handle", () => {
    expect(profileOgTitle(long)).toBe(LONG_IDENTITY);
  });
});

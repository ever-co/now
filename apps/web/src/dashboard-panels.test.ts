// SPDX-License-Identifier: Apache-2.0
/**
 * What a capped dashboard panel tells the person whose rows they are.
 *
 * Sales, Purchases and Bids are capped at fifty rows by `crates/api/src/my.rs::PANEL_LIMIT` and
 * said nothing about it: a seller with a hundred and thirty-seven sales counted fifty and had no
 * way to learn from the page that eighty-seven were missing. Their own money history, understated,
 * with no signal that it was.
 *
 * The property under test is not "a note appears". It is **a note appears exactly when rows were
 * withheld, and never otherwise** — a note on a complete panel is a note nobody reads, which is
 * the state this note must not be in on the one day it is true.
 */

import { describe, expect, it } from "vitest";

import { type PanelPage, panelHref, panelNote, trialRequestsHref } from "./dashboard/panels";

const FULL: PanelPage = {
  shown: 50,
  total: 137,
  limit: 50,
  truncated: true,
  next: "2026-09-15T00:00:00Z|slot-50",
};
const WHOLE: PanelPage = { shown: 12, total: 12, limit: 50, truncated: false, next: null };

describe("a panel's ceiling note", () => {
  it("says both numbers, because 'there are more' is a different sentence from 'there are 137'", () => {
    const note = panelNote(FULL, "sale");
    // Only the second sentence lets a reader tell a page that is nearly their whole history from
    // one showing a third of it — which is the question somebody doing their own accounting asks.
    expect(note).toContain("50");
    expect(note).toContain("137");
    expect(note).toContain("sales");
  });

  it("stops at the count, because the control is beside it now", () => {
    // It does not end "Older sales are not reachable from this page yet": `next` and `panelHref`
    // reach them. Prose describing a limitation the product does not have
    // is worse than no prose: a reader believes it and stops looking for the link that is there.
    const note = panelNote(FULL, "sale");
    expect(note).not.toMatch(/not reachable|cannot|yet/i);
    // And the control, so the assertion above is not satisfied by an empty sentence.
    expect(note).toMatch(/50.*137/);
  });

  it("says NOTHING when the panel is showing everything", () => {
    // The whole value of this note is that seeing it means something. A panel that carries it
    // always carries no information.
    expect(panelNote(WHOLE, "purchase")).toBeNull();
    expect(panelNote({ ...WHOLE, shown: 0, total: 0 }, "bid")).toBeNull();
  });

  it("says nothing for a payload that carries no panel facts at all", () => {
    // A browser holding a cached page, or an agent that stored a response, may be reading a
    // payload from before the field existed. Manufacturing "showing all of them" out of its
    // absence would be exactly the false completeness this note exists to end.
    expect(panelNote(undefined, "sale")).toBeNull();
    expect(panelNote(null, "sale")).toBeNull();
  });

  it("pluralises the caller's noun rather than holding three copies of the sentence", () => {
    expect(panelNote(FULL, "purchase")).toContain("purchases");
    expect(panelNote(FULL, "bid")).toContain("bids");
  });

  it("trusts the server's `truncated`, not its own arithmetic over shown and total", () => {
    // `truncated` is computed in `my.rs::panel_json` from the same two reads that produced the
    // page. A client recomputing it would be a second copy of the rule — and the case that
    // separates them is the race the API already clamps for: a row deleted between the page and
    // the count, where `total` cannot fall below `shown` but the flag is still the server's to
    // set. Honouring the flag is what keeps one answer.
    expect(
      panelNote({ shown: 50, total: 50, limit: 50, truncated: true, next: null }, "sale"),
    ).toContain("50");
    expect(
      panelNote({ shown: 10, total: 99, limit: 50, truncated: false, next: null }, "sale"),
    ).toBeNull();
  });
});

/**
 * **The link that makes the note's count worth reading.**
 *
 * A panel that says "showing 50 of 137" and offers no way to see the other 87 has told a seller
 * the size of a room they cannot enter. `next` is the cursor for the page after this one, and
 * `panelHref` is the address that fetches it.
 */
describe("paging a panel", () => {
  it("carries the view, so a cursor cannot page a panel out of sight", () => {
    // The dashboard shows one panel at a time. A link that moved the cursor and dropped the view
    // would send a seller back to the overview, having paged something they can no longer see.
    const href = panelHref("sales", "2026-09-15T00:00:00Z|slot-50");
    expect(href).toContain("view=sales");
    expect(href).toContain("sales_before=");
  });

  it("names the cursor after its own panel, so three panels page independently", () => {
    // One `?before=` shared by three panels would move all of them at once — a seller paging
    // their sales would silently lose their place in purchases and bids.
    expect(panelHref("bids", "x|y")).toContain("bids_before=");
    expect(panelHref("bids", "x|y")).not.toContain("sales_before=");
  });

  it("encodes a cursor that contains a URL metacharacter", () => {
    // The cursor is `{rfc3339}|{id}` and RFC3339 carries `:` and `+`. A `+` reaching the query
    // string raw decodes to a SPACE upstream, which would turn a valid timestamp into a parse
    // failure — and a parse failure is silently the first page, so the seller would page forever
    // without moving.
    const href = panelHref("purchases", "2026-09-15T00:00:00+01:00|slot-1");
    expect(href).not.toMatch(/\+01:00/);
    expect(href).toContain("%2B01%3A00");
  });

  it("drops the cursor entirely for the way back", () => {
    // "Back to newest" is the companion control. It must clear the parameter rather than set it
    // to an empty string: an empty cursor is still the parameter being present, and a reader
    // cannot tell a first page from a resumed one by looking at the URL.
    const href = panelHref("sales", null);
    expect(href).toBe("?view=sales");
  });

  it("says where to resume from, and says nothing at the end of the history", () => {
    // The two facts are separate on purpose: `truncated` is about the corpus and `next` about the
    // page. They disagree on the LAST page of a long history — still truncated, nothing after it
    // — and a surface deriving one from the other would offer a link to an empty page there.
    expect(FULL.next).toBeTruthy();
    expect(WHOLE.next).toBeNull();
    const lastPage: PanelPage = { shown: 37, total: 137, limit: 50, truncated: true, next: null };
    expect(panelNote(lastPage, "sale")).toContain("137");
    expect(lastPage.next).toBeNull();
  });
});

describe("trialRequestsHref", () => {
  it("keeps the Sales view and its trial requests on screen on every page of them", () => {
    expect(trialRequestsHref("2026-10-26T12:00:00Z|01J")).toBe(
      "?view=sales&trials_before=2026-10-26T12%3A00%3A00Z%7C01J#trial-requests",
    );
    expect(trialRequestsHref(null)).toBe("?view=sales#trial-requests");
  });
});

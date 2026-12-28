// SPDX-License-Identifier: Apache-2.0
/**
 * Tests for the `/tags` helpers (`src/server/tags.ts`).
 *
 * Only the pure halves are tested here — the filter the route runs server-side, and the money
 * formatter the loader applies before rows cross to the page. The fetch itself is one URL and a
 * cast; the e2e suite exercises it against the real API, where a mocked `fetch` would only prove
 * the mock agrees with itself.
 */
import { describe, expect, it } from "vitest";

import { filterTags, money, splitPage, type TagRow } from "./server/tags";

// One claim of $5 on the tag, so the market and the biggest standing on it are the same figure —
// these fixtures exercise the filter and the pager, neither of which reads the money at all.
const row = (tag: string): TagRow => ({
  tag,
  claims_today: 1,
  paid_today_minor: 500,
  top_today_minor: 500,
});

const TAGS: readonly TagRow[] = [
  row("rust"),
  row("rust-consulting"),
  row("tax-advice"),
  row("Portrait-Photography"),
];

describe("filterTags", () => {
  it("returns everything for an empty query — no filter is not an empty filter", () => {
    expect(filterTags(TAGS, "")).toEqual(TAGS);
  });

  it("matches as a substring anywhere in the slug, not only as a prefix", () => {
    expect(filterTags(TAGS, "consult").map((t) => t.tag)).toEqual(["rust-consulting"]);
    expect(filterTags(TAGS, "advice").map((t) => t.tag)).toEqual(["tax-advice"]);
  });

  it("is case-insensitive in both directions", () => {
    // Query cased, slug lower.
    expect(filterTags(TAGS, "RUST").map((t) => t.tag)).toEqual(["rust", "rust-consulting"]);
    // Slug cased, query lower.
    expect(filterTags(TAGS, "portrait").map((t) => t.tag)).toEqual(["Portrait-Photography"]);
  });

  it("trims whitespace, because a pasted query arrives with it", () => {
    expect(filterTags(TAGS, "  rust ").map((t) => t.tag)).toEqual(["rust", "rust-consulting"]);
    // Whitespace-only is the empty query, not a query for a space.
    expect(filterTags(TAGS, "   ")).toEqual(TAGS);
  });

  it("preserves the incoming order — the API's paid order IS the ranking", () => {
    const hits = filterTags(TAGS, "t");
    expect(hits.map((t) => t.tag)).toEqual([
      "rust",
      "rust-consulting",
      "tax-advice",
      "Portrait-Photography",
    ]);
  });

  it("returns nothing for a query nothing contains", () => {
    expect(filterTags(TAGS, "zzz-none")).toEqual([]);
  });
});

describe("splitPage", () => {
  const page = (...tags: string[]) => tags.map(row);

  it("hands back the page and no cursor when the over-fetch came back short", () => {
    // Two asked for three, got two: there is nothing after them, so offering a next page would
    // send the reader to an empty one.
    expect(splitPage(page("a", "b"), 3)).toEqual({ rows: page("a", "b"), next: null });
  });

  it("offers no cursor when the population ENDS exactly on a page boundary", () => {
    // The case a "was the page full?" check gets wrong every time, and the reason the fetch asks
    // for one row more than it renders: three of three is full and also final.
    expect(splitPage(page("a", "b", "c"), 3)).toEqual({ rows: page("a", "b", "c"), next: null });
  });

  it("trims the over-fetched row and points the cursor at the last row it SHOWED", () => {
    const split = splitPage(page("a", "b", "c", "d"), 3);
    expect(split.rows).toEqual(page("a", "b", "c"));
    // "c", not "d": the cursor is exclusive, so naming the unrendered row would skip it.
    expect(split.next).toBe("c");
  });

  it("survives an empty index without inventing a cursor", () => {
    expect(splitPage([], 3)).toEqual({ rows: [], next: null });
  });
});

describe("money", () => {
  it("formats minor units as whole dollars, like the board's paid column", () => {
    expect(money(500)).toBe("$5");
    expect(money(123_400)).toBe("$1,234");
  });

  it("shows zero as $0 — an index row exists because money moved, but the format must not lie", () => {
    expect(money(0)).toBe("$0");
  });

  it("rounds sub-dollar remainders instead of truncating them", () => {
    // 550 minor is $5.50; whole-dollar display rounds half up to $6, matching Intl's default —
    // the same behaviour the board's own formatter has, which is the point: one reading.
    expect(money(550)).toBe("$6");
    expect(money(549)).toBe("$5");
  });
});

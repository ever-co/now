// SPDX-License-Identifier: Apache-2.0
/**
 * What the crawler surfaces advertise, and what they must never advertise.
 *
 * ## Why these three files had no test at all
 *
 * `sitemap.xml`, `sitemap-static.xml` and `sitemap-tags.xml` are the product's whole
 * machine-readable index, and besides this file the only thing checking them is `meta-pages.spec.ts`,
 * which asserts that the index names its children and that a tag URL appears. Neither of the two
 * rules spec 016 is most explicit about is covered there:
 *
 *  - **FR-076** — a sitemap "MUST omit query duplicates, aliases, redirects, current-day aliases
 *    selected against indexing, empty boards, errors, drafts marked noindex, private pages,
 *    transactional pages …". `/today`'s own `rel=canonical` names `/`, which makes listing it the
 *    alias case verbatim.
 *  - **FR-075** — a `lastmod` "MUST come from an authoritative content or snapshot watermark; an
 *    unknown value MUST be omitted, never fabricated from crawl or generation time". Every file
 *    currently omits it, which SATISFIES the rule — and is exactly the kind of correct-by-absence
 *    property that a well-meaning "add lastmod so Google recrawls faster" commit undoes without
 *    anything going red.
 *
 * An absence is only held by a test that would fail if it ended. That is what the `lastmod`
 * assertions below are for; they are written to fail on a generated date and to keep passing on a
 * real source-derived one, so they gate the fabrication rather than the feature.
 *
 * ## And why the index is now asserted through `body()` rather than `GET`
 *
 * The index grew two more children — the daily archive and the profile chunks — and the chunk
 * COUNT is a fact only the API knows, so `GET` became async and network-bound. The document's
 * shape is not about the network, though: it is about what `body()` emits for a corpus of 0, 1
 * and 10 chunks, which is the off-by-one that would advertise a chunk answering 404. Asserting
 * the pure function keeps those three cases testable at all; `meta-pages.spec.ts` fetches every
 * child the live index names and proves each one answers, which is the half a unit test cannot
 * reach.
 *
 * ## Why the SSR project
 *
 * These are route modules that import `~/site-origin` and `~/meta-format`, and the `~` alias is
 * configured on the `ssr` vitest project only. Nothing here renders JSX; the `.tsx` extension is
 * what the project's `include` glob matches.
 */

import { beforeAll, describe, expect, it } from "vitest";
import { body as indexBody } from "./routes/sitemap.xml";
import {
  ALIASED_STATIC_PAGES,
  INDEXABLE_STATIC_PAGES,
  body as staticBody,
} from "./routes/sitemap-static.xml";
import { PROFILE_SITEMAP_CHUNK, profileSitemapChunks } from "./sitemap-chunks";

const ORIGIN = "https://now-test.ever.co";

beforeAll(() => {
  process.env.EVER_NOW_WEB_URL = ORIGIN;
});

/** Every `<loc>` in a sitemap document, in order. */
function locs(xml: string): string[] {
  return [...xml.matchAll(/<loc>([^<]*)<\/loc>/g)].map((m) => m[1] ?? "");
}

describe("the sitemap index", () => {
  it("is an index of children, not a list of pages", () => {
    const xml = indexBody();

    // The control first: an index that failed to render would satisfy every "does not contain"
    // assertion below by containing nothing.
    expect(xml).toContain("<sitemapindex");
    expect(locs(xml).length).toBeGreaterThan(0);
    // A `<urlset>` here would mean the index had quietly become a flat sitemap, which is the
    // shape the 50,000-URL protocol cap makes unworkable at this corpus size.
    expect(xml).not.toContain("<urlset");
  });

  it("names every child on the deployment's own origin", () => {
    for (const loc of locs(indexBody([1, 2]))) {
      expect(loc.startsWith(`${ORIGIN}/`), loc).toBe(true);
    }
  });

  it("fabricates no lastmod", () => {
    expect(indexBody([1])).not.toContain("<lastmod>");
  });

  it("names the daily archive, which the whole archive existed to be found through", () => {
    // `routes/daily/[date].tsx` says it in as many words — "the archive exists to be indexed" —
    // and without it nothing tells a crawler those boards are there.
    expect(locs(indexBody())).toContain(`${ORIGIN}/sitemap-daily.xml`);
  });

  it("keeps the two children it already had", () => {
    // 016 FR-074's suite is additive. A refactor that swapped one child for another would still
    // produce a plausible index, and only this assertion would notice.
    const paths = locs(indexBody());
    expect(paths).toContain(`${ORIGIN}/sitemap-static.xml`);
    expect(paths).toContain(`${ORIGIN}/sitemap-tags.xml`);
  });

  it("advertises one profile child per chunk, and none when there are no profiles", () => {
    // The empty case is the one worth pinning: an index that names `1.xml` on an empty corpus
    // gets a 404 back, and Google reports that against the whole suite rather than the one file.
    expect(locs(indexBody([]))).not.toContain(`${ORIGIN}/sitemap-profiles/1.xml`);

    const three = locs(indexBody([1, 2, 3]));
    expect(three).toContain(`${ORIGIN}/sitemap-profiles/1.xml`);
    expect(three).toContain(`${ORIGIN}/sitemap-profiles/3.xml`);
    expect(three).not.toContain(`${ORIGIN}/sitemap-profiles/4.xml`);
    // One-based, because the number is part of a public URL that people read.
    expect(three).not.toContain(`${ORIGIN}/sitemap-profiles/0.xml`);
  });
});

describe("the profile chunk arithmetic", () => {
  it("advertises nothing for an empty corpus", () => {
    expect(profileSitemapChunks(0)).toEqual([]);
  });

  it("advertises one chunk for one profile, and for a chunk exactly full", () => {
    expect(profileSitemapChunks(1)).toEqual([1]);
    // The off-by-one that matters: at exactly one full chunk there is no second chunk to name,
    // and naming it would be a 404 in the index.
    expect(profileSitemapChunks(PROFILE_SITEMAP_CHUNK)).toEqual([1]);
    expect(profileSitemapChunks(PROFILE_SITEMAP_CHUNK + 1)).toEqual([1, 2]);
  });

  it("covers 018 FR-082's stated scale", () => {
    // The spec's own number: 100,000 eligible profiles at 10,000 per chunk.
    expect(profileSitemapChunks(100_000)).toHaveLength(10);
    expect(profileSitemapChunks(100_000).at(-1)).toBe(10);
  });

  it("divides by the size the API states, not by its own constant", () => {
    // If the API ever cuts chunks differently, the index must follow it — the child route asks
    // upstream for the offsets, so a disagreement here advertises chunks that are not there.
    expect(profileSitemapChunks(250, 100)).toEqual([1, 2, 3]);
  });

  it("treats a broken upstream number as no profile children, never as a huge index", () => {
    for (const broken of [Number.NaN, Number.POSITIVE_INFINITY, -1]) {
      expect(profileSitemapChunks(broken), String(broken)).toEqual([]);
    }
  });
});

describe("the static sitemap", () => {
  it("advertises only pages that are their own canonical address", () => {
    // The control: the table really was read, so the absence below is about a filter rather than
    // about an empty list.
    expect(INDEXABLE_STATIC_PAGES.length).toBeGreaterThan(5);
    expect(INDEXABLE_STATIC_PAGES).toContain("/");
    expect(INDEXABLE_STATIC_PAGES).toContain("/tags");
  });

  it("withholds the alias, and says which one it withheld", () => {
    // `/today` renders the home board under a second address and points its canonical at `/`.
    // A sitemap that lists both asks a crawler to reconcile a page with itself.
    expect(ALIASED_STATIC_PAGES).toEqual(["/today"]);
    expect(INDEXABLE_STATIC_PAGES).not.toContain("/today");
  });

  it("keeps the alias out of the served document", () => {
    const xml = staticBody();
    const paths = locs(xml).map((loc) => loc.slice(ORIGIN.length));

    expect(paths).toEqual([...INDEXABLE_STATIC_PAGES]);
    expect(paths).not.toContain("/today");
    // And the page it is an alias FOR is there — the rule drops a duplicate, not the home page.
    expect(paths).toContain("/");
  });

  it("advertises nothing that is noindex, private or transactional", () => {
    const xml = staticBody();
    // The legal drafts carry `noindex` until the text is approved; `/login`, `/start`,
    // `/dashboard`, `/claim` and `/pay` are doors, private, or mid-payment. `robots.txt`
    // disallows the last three outright, so listing them would be the file contradicting itself.
    for (const forbidden of [
      "/tos",
      "/privacy",
      "/cookies",
      "/dpa",
      "/subprocessors",
      "/security",
      "/login",
      "/start",
      "/dashboard",
      "/claim",
      "/pay",
      "/out/",
    ]) {
      expect(xml, forbidden).not.toContain(`${ORIGIN}${forbidden}<`);
    }
  });

  it("fabricates no lastmod", () => {
    // The rule this gates is FR-075's second half. A build-time date would make every URL look
    // freshly modified on every deploy, which is worse than silence: it trains a crawler to
    // ignore the signal entirely.
    const xml = staticBody();
    expect(xml).not.toContain("<lastmod>");
    expect(xml).not.toMatch(new RegExp(`${new Date().getUTCFullYear()}-\\d\\d-\\d\\d`));
  });

  it("states absolute URLs on the configured origin, and nowhere else", () => {
    const xml = staticBody();
    for (const loc of locs(xml)) {
      expect(loc.startsWith(`${ORIGIN}/`) || loc === ORIGIN, loc).toBe(true);
    }
    // The literal the whole `site-origin` module exists to keep out of served bytes: a sitemap
    // naming the hosted service from any other deployment sends every crawler there.
    expect(xml).not.toContain("https://now.ever.co");
    expect(xml).not.toContain("now-stage.ever.co");
  });
});

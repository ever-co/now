// SPDX-License-Identifier: Apache-2.0
/**
 * A7 (spec 032): the cache entry for `?market=teams` is not the cache entry for the Humans board.
 *
 * # Where the web's cache key is
 *
 * Spec 016 FR-061 keys every cache entry by, among other things, its market. The web keeps no page
 * cache of its own — `serve.mjs` sends no shared-cache header on a page — so the cache it does keep
 * is the router's: every board loader is a `query(fn, name)`, and its entry is keyed
 * `name + hashKey(args)`, which `loader.keyFor(...args)` computes. The arguments come from the URL,
 * through the page's own reader (`homeBoardArgs`, `tagBoardArgs`, `dailyParams`, `tagsArgs`). So
 * the key builder is that pair — URL to arguments, arguments to key — and either half can lose the
 * market: a reader that folded `teams` into `human` (the fall-open stance `marketFrom` takes for a
 * typo), or an argument list that left the market out, would hand the Humans board's entry out
 * under the Teams board's address, and nothing on the page would look wrong.
 *
 * # The test
 *
 * Every view a board URL can name — each market, crossed with that page's other coordinates — is
 * written with the page's own URL builder, read back with the page's own reader, and keyed. Two
 * properties: the reader gives back exactly the coordinates the builder was handed (so the market
 * survives the round trip, and `team` is never a fallback), and no two distinct views share a key.
 *
 * The control is the same injectivity check run on a fixture key builder that drops the market: it
 * must report the Humans / Teams collision, or the check is one that cannot fail.
 */

import { describe, expect, it } from "vitest";

import { canonicalFilter, RATE, RUN } from "./board-filter";
import { type BoardScope, type BoardSort, boardHref, MARKETS, type Market } from "./board-format";
import { dailyHref, dailyParams, loadDaily } from "./daily/page";
import { homeBoardArgs, loadHome, loadQuote } from "./routes/index";
import { loadBoards, tagBoardArgs, tagHref } from "./routes/tag/[slug]";
import { loadTags, tagsArgs, tagsHref } from "./routes/tags";

const SCOPES: readonly BoardScope[] = ["today", "all"];
const SORTS: readonly BoardSort[] = ["paid", "hours", "earned"];
const PAGES = [1, 2] as const;

/** A URL's query as the router hands it to a page: one string per name. */
function queryOf(href: string): Record<string, string> {
  return Object.fromEntries(new URL(href, "http://ever.test").searchParams);
}

/** Every board at its first page, with one market's page set. */
function pagesWith(market: Market, page: number): Record<Market, number> {
  return { human: 1, agent: 1, team: 1, [market]: page };
}

/** Pairs of distinct views that share one key — empty exactly when the keying is injective. */
function collisions<V>(views: readonly V[], keyOf: (view: V) => string): [V, V][] {
  const seen = new Map<string, V>();
  const found: [V, V][] = [];
  for (const view of views) {
    const key = keyOf(view);
    const first = seen.get(key);
    if (first === undefined) seen.set(key, view);
    else found.push([first, view]);
  }
  return found;
}

/** Whether a collision list holds a Humans view and a Teams view sharing an entry. */
function humansMeetTeams(found: [{ market: Market }, { market: Market }][]): boolean {
  return found.some(
    ([a, b]) =>
      (a.market === "human" && b.market === "team") ||
      (a.market === "team" && b.market === "human"),
  );
}

type HomeView = { market: Market; scope: BoardScope; sort: BoardSort; page: number };

const HOME_VIEWS: HomeView[] = MARKETS.flatMap((market) =>
  SCOPES.flatMap((scope) =>
    SORTS.flatMap((sort) => PAGES.map((page) => ({ market, scope, sort, page }))),
  ),
);

/** The front-page URL for a view, as the page's own switch, orderings and pager write it. */
const homeUrl = (view: HomeView) =>
  boardHref({ ...view, pages: pagesWith(view.market, view.page) });

/** The cache key the front page's board read is stored under, for the URL it was reached by. */
const homeKey = (view: HomeView) => loadHome.keyFor(...homeBoardArgs(queryOf(homeUrl(view))));

describe("the front page's board entry (`loadHome`)", () => {
  it("reads every URL back to the view it was written for — the market included", () => {
    for (const view of HOME_VIEWS) {
      expect(homeBoardArgs(queryOf(homeUrl(view))), homeUrl(view)).toEqual([
        view.scope,
        view.market,
        view.sort,
        view.page,
        // No filter on these URLs: the fifth coordinate (spec 036) is the empty one.
        "",
      ]);
    }
    // Both spellings of the Teams board are the Teams board — the singular is the API's word and
    // what a hand-typed link carries — and neither is the Humans one.
    expect(homeBoardArgs(queryOf("/?market=team"))[1]).toBe("team");
    expect(homeBoardArgs(queryOf("/?market=teams"))[1]).toBe("team");
    // `tp` pages the Teams board and no other: the same number under `hp` is the Humans board's.
    expect(homeBoardArgs(queryOf("/?market=teams&tp=3"))[3]).toBe(3);
    expect(homeBoardArgs(queryOf("/?market=teams&hp=3"))[3]).toBe(1);
  });

  it("keys every view apart: `?market=teams` is never the Humans board's entry", () => {
    expect(collisions(HOME_VIEWS, homeKey)).toEqual([]);
    expect(homeKey({ market: "team", scope: "today", sort: "paid", page: 1 })).not.toBe(
      homeKey({ market: "human", scope: "today", sort: "paid", page: 1 }),
    );
    // Synonyms of one view are one entry: a second spelling must not be a second fetch.
    const keyOfUrl = (href: string) => loadHome.keyFor(...homeBoardArgs(queryOf(href)));
    expect(keyOfUrl("/?market=team")).toBe(keyOfUrl("/?market=teams"));
    expect(keyOfUrl("/?market=humans")).toBe(keyOfUrl("/"));
  });

  it("fails the same check on a key that drops the market — the control", () => {
    const dropsMarket = (view: HomeView) => {
      const [scope, , sort, page] = homeBoardArgs(queryOf(homeUrl(view)));
      return loadHome.keyFor(scope, "human", sort, page);
    };
    const found = collisions(HOME_VIEWS, dropsMarket);
    expect(found.length).toBeGreaterThan(0);
    expect(humansMeetTeams(found)).toBe(true);
  });
});

type TagView = { market: Market; sort: BoardSort; page: number };

const TAG_VIEWS: TagView[] = MARKETS.flatMap((market) =>
  SORTS.flatMap((sort) => PAGES.map((page) => ({ market, sort, page }))),
);

const tagUrl = (view: TagView) =>
  tagHref("rust", view.sort, pagesWith(view.market, view.page), view.market);
const tagKey = (view: TagView) => loadBoards.keyFor(...tagBoardArgs("rust", queryOf(tagUrl(view))));

describe("a tag board's entry (`loadBoards`)", () => {
  it("reads every URL back to its view, and keys every view apart", () => {
    for (const view of TAG_VIEWS) {
      const [, sort, pages, market] = tagBoardArgs("rust", queryOf(tagUrl(view)));
      expect({ sort, page: pages[market], market }, tagUrl(view)).toEqual({
        sort: view.sort,
        page: view.page,
        market: view.market,
      });
    }
    expect(collisions(TAG_VIEWS, tagKey)).toEqual([]);
  });

  it("collides Humans with Teams once the market is dropped — the control", () => {
    const dropsMarket = (view: TagView) => {
      const [slug, sort, pages] = tagBoardArgs("rust", queryOf(tagUrl(view)));
      return loadBoards.keyFor(slug, sort, pages, "human");
    };
    expect(humansMeetTeams(collisions(TAG_VIEWS, dropsMarket))).toBe(true);
  });
});

type DayView = { market: Market; day: string | null; page: number };

const DAY_VIEWS: DayView[] = MARKETS.flatMap((market) =>
  [null, "2026-10-18"].flatMap((day) => PAGES.map((page) => ({ market, day, page }))),
);

const dayUrl = (view: DayView) => {
  const pages = pagesWith(view.market, view.page);
  return dailyHref(view.day, {
    market: view.market,
    hp: pages.human,
    ap: pages.agent,
    tp: pages.team,
    month: null,
  });
};
const dayKey = (view: DayView) => loadDaily.keyFor(view.day, dailyParams(queryOf(dayUrl(view))));

describe("a daily board's entry (`loadDaily`)", () => {
  it("reads every URL back to its market and page, and keys every view apart", () => {
    for (const view of DAY_VIEWS) {
      const params = dailyParams(queryOf(dayUrl(view)));
      expect(params.market, dayUrl(view)).toBe(view.market);
      expect({ hp: params.hp, ap: params.ap, tp: params.tp }).toEqual({
        hp: pagesWith(view.market, view.page).human,
        ap: pagesWith(view.market, view.page).agent,
        tp: pagesWith(view.market, view.page).team,
      });
    }
    expect(collisions(DAY_VIEWS, dayKey)).toEqual([]);
  });

  it("collides Humans with Teams once the market is dropped — the control", () => {
    const dropsMarket = (view: DayView) =>
      loadDaily.keyFor(view.day, { ...dailyParams(queryOf(dayUrl(view))), market: "human" });
    expect(humansMeetTeams(collisions(DAY_VIEWS, dropsMarket))).toBe(true);
  });
});

type IndexView = { market: Market; q: string; from: string };

const INDEX_VIEWS: IndexView[] = MARKETS.flatMap((market) =>
  ["", "ru"].flatMap((q) => ["", "go"].map((from) => ({ market, q, from }))),
);

const indexUrl = (view: IndexView) => tagsHref("/tags", view);
const indexKey = (view: IndexView) => loadTags.keyFor(...tagsArgs(queryOf(indexUrl(view))));

describe("the tag index's entry (`loadTags`) and the claim widget's quote (`loadQuote`)", () => {
  it("keys every index view apart, and every market's quote apart", () => {
    for (const view of INDEX_VIEWS) {
      expect(tagsArgs(queryOf(indexUrl(view))), indexUrl(view)).toEqual([
        view.q,
        view.from,
        view.market,
      ]);
    }
    expect(collisions(INDEX_VIEWS, indexKey)).toEqual([]);
    expect(collisions([...MARKETS], (market) => loadQuote.keyFor(market))).toEqual([]);
  });

  it("collides Humans with Teams once the market is dropped — the control", () => {
    const dropsMarket = (view: IndexView) => {
      const [q, from] = tagsArgs(queryOf(indexUrl(view)));
      return loadTags.keyFor(q, from, "human");
    };
    expect(humansMeetTeams(collisions(INDEX_VIEWS, dropsMarket))).toBe(true);
  });
});

/**
 * Spec 036 FR-011 / spec 016 FR-061's "normalized filter": a filtered board is its own cache entry.
 * Every board's view is crossed with a set of filters — none, each `run`, each `rate`, both, and an
 * operator host — and keyed as the page keys it, from the URL its own links write. No two views
 * share an entry, a filter never shares the unfiltered board's, and one filter is one entry
 * whatever spelling of the board's OTHER coordinates carries it.
 */
const FILTERS: Record<string, string>[] = [
  {},
  ...RUN.map((run) => ({ run })),
  ...RATE.map((rate) => ({ rate })),
  { rate: "lt25", run: "operated" },
  { operated_by: "ever.tech" },
];

type FilteredView = { market: Market; sort: BoardSort; filter: Record<string, string> };

const FILTERED_VIEWS: FilteredView[] = MARKETS.flatMap((market) =>
  SORTS.flatMap((sort) => FILTERS.map((filter) => ({ market, sort, filter }))),
);

/** A URL with its filter on, as `withFilter` writes it: the board's coordinates, then the filter. */
function filtered(href: string, filter: Record<string, string>): string {
  const query = canonicalFilter(filter);
  return query === "" ? href : `${href}${href.includes("?") ? "&" : "?"}${query}`;
}

const searchOf = (href: string) => new URL(href, "http://ever.test").search;

describe("a filtered board's entry (spec 036)", () => {
  const homeFiltered = (view: FilteredView) =>
    filtered(boardHref({ market: view.market, scope: "today", sort: view.sort }), view.filter);
  const tagFiltered = (view: FilteredView) =>
    filtered(tagHref("rust", view.sort, pagesWith(view.market, 1), view.market), view.filter);
  const homeKeyOf = (href: string) =>
    loadHome.keyFor(...homeBoardArgs(queryOf(href), searchOf(href)));
  const tagKeyOf = (href: string) =>
    loadBoards.keyFor(...tagBoardArgs("rust", queryOf(href), searchOf(href)));

  it("keys every filtered view apart on the front page and on a tag board", () => {
    expect(collisions(FILTERED_VIEWS, (view) => homeKeyOf(homeFiltered(view)))).toEqual([]);
    expect(collisions(FILTERED_VIEWS, (view) => tagKeyOf(tagFiltered(view)))).toEqual([]);
    // The filter coordinate is the canonical filter string, on both pages.
    expect(
      homeBoardArgs(queryOf("/?market=teams&run=operated"), "?market=teams&run=operated")[4],
    ).toBe("run=operated");
    expect(
      tagBoardArgs(
        "rust",
        queryOf("/tag/rust?market=teams&rate=lt25"),
        "?market=teams&rate=lt25",
      )[4],
    ).toBe("rate=lt25");
  });

  it("keeps one filter one entry across the board's other spellings", () => {
    expect(homeKeyOf("/?market=team&run=operated")).toBe(homeKeyOf("/?market=teams&run=operated"));
    expect(homeKeyOf("/?utm_source=x&rate=lt25")).toBe(homeKeyOf("/?rate=lt25"));
    // Control: the filter itself is a coordinate — the same board without it is another entry.
    expect(homeKeyOf("/?market=teams&run=operated")).not.toBe(homeKeyOf("/?market=teams"));
  });

  it("collides a filtered view with the unfiltered one once the filter is dropped — the control", () => {
    const dropsFilter = (view: FilteredView) => {
      const [scope, market, sort, page] = homeBoardArgs(queryOf(homeFiltered(view)));
      return loadHome.keyFor(scope, market, sort, page, "");
    };
    expect(collisions(FILTERED_VIEWS, dropsFilter).length).toBeGreaterThan(0);
  });
});

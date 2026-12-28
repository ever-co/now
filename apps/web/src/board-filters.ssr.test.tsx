// SPDX-License-Identifier: Apache-2.0
/**
 * Board filters as the server sends them (spec 036 phase B): the front page's today board and a
 * tag board, rendered with no JavaScript at all, the way a crawler and a script-less reader get
 * them.
 *
 * What is held, each with the control that proves the assertion can fail:
 *
 *  1. The filter bar is an ordinary `GET` form in the first byte, whose address and hidden fields
 *     keep the board's coordinates (spec 016 FR-032), labelled as FR-013 says — and it offers only
 *     what the board shown can read: nothing about how a seller is run on the people's board, no
 *     billing mode anywhere (FR-003).
 *  2. A valid query spelled any way but the canonical one is ONE `308` to the canonical URL,
 *     decided before a board is read; the canonical URL itself is answered (FR-002).
 *  3. A filter the API refuses is the board's error state: a 422 carrying the API's own sentence,
 *     never a 500 and never the unfiltered board in its place. A value this side refuses is sent
 *     as typed, so the sentence is still the API's.
 *  4. A filtered page is `noindex`, with the unfiltered board as its canonical; an unfiltered one
 *     is neither (FR-012).
 *  5. It says how much of the board it is ("3 of 12 … match"), and how far it looked when the
 *     search stopped at the bound; an empty one says so in the board's word, with "Clear filters"
 *     — never a blank, never a 404 (US 1.1, 1.3, 3.1).
 *  6. Filtered rows keep the rank the API sent ("#4"), and the list subscribes to the board's own
 *     topic with its order held, so the patcher cannot renumber those ranks (US 1.1, D64).
 *
 * The API is faked at `fetch`, as in `home-filters.ssr.test.tsx` and for the same reason: the
 * front page reads a board, a quote and the feed at once, and two concurrent first `import()`s of a
 * mocked module race vitest's mocker.
 */
import { MetaProvider } from "@solidjs/meta";
import { Route, Router } from "@solidjs/router";
import { type Component, Suspense } from "solid-js";
import { getAssets, type RequestEvent, renderToStringAsync } from "solid-js/web";
import { provideRequestEvent } from "solid-js/web/storage";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { isFacet, type Population } from "./board-filter";

process.env.EVER_NOW_API_URL = "http://api.test";
process.env.EVER_NOW_WEB_URL = "https://now-test.ever.co";

vi.mock("~/claim-door/target", async () => {
  const solid = await vi.importActual<typeof import("@solidjs/router")>("@solidjs/router");
  return { loadClaimTarget: solid.query(async () => "dashboard" as const, "claim-target") };
});

import GlobalBoardPage from "./routes/index";
import { body as staticSitemap } from "./routes/sitemap-static.xml";
import { GET as tagSitemap } from "./routes/sitemap-tags.xml";
import TagBoard from "./routes/tag/[slug]";

/** Every board read the page asked the API for. */
let asked: URL[] = [];
/** The ranks a FILTERED read answers with — the rows' places on the unfiltered board. */
let filteredRanks: number[] = [];
/** What a filtered read searched; `matched` is the count the pages are cut from. */
let population: Population = { bound: 1_000, searched: 12, matched: 3 };
/** When set, every filtered read is refused with this sentence, as the API refuses (422). */
let refusal: string | null = null;
/** A tag board's claims today, the whole board's. */
let totalClaims = 12;

/** The facet pairs a read carried, in order. */
const facetsOf = (url: URL) => [...url.searchParams].filter(([name]) => isFacet(name));

function globalEntry(rank: number, market: string) {
  return {
    rank,
    seller: `${market}-seller-${rank}`,
    paid_minor: 500 * (20 - rank),
    currency: "USD",
    seconds_sold: 3600,
    earned_minor: 6000,
    block_nanos: null,
    display_name: null,
    bio: null,
    links: [],
    tags: [],
    kind: market,
    concurrency: 1,
    distinct_buyers: 2,
    paused: false,
    basis: "paid",
    span_earned_minor: 0,
  };
}

function tagEntry(rank: number, market: string) {
  return {
    rank,
    handle: `${market}-seller-${rank}`,
    kind: market,
    displayName: null,
    bio: null,
    links: [],
    amountMinor: 500 * (20 - rank),
    slotPreset: "hour",
    secondsSold: 3600,
    earnedMinor: 6000,
    concurrency: 1,
    rankedSince: null,
    lastClaimedAt: "2026-10-30T09:00:00Z",
  };
}

function json(body: unknown): Response {
  return new Response(JSON.stringify(body), {
    status: 200,
    headers: { "content-type": "application/json" },
  });
}

beforeEach(() => {
  asked = [];
  filteredRanks = [4, 7, 9];
  population = { bound: 1_000, searched: 12, matched: 3 };
  refusal = null;
  totalClaims = 12;
  vi.stubGlobal("fetch", async (input: string | URL) => {
    const url = new URL(String(input));
    const market = url.searchParams.get("market") ?? "human";
    const facets = facetsOf(url);
    const filtered = facets.some(([, value]) => value !== "");
    const tag = /^\/v1\/tags\/([^/]+)\/board$/.exec(url.pathname)?.[1];
    if (url.pathname.startsWith("/v1/boards/") && url.pathname !== "/v1/boards/preview") {
      asked.push(url);
    }
    if (tag !== undefined) asked.push(url);
    // The API's own refusal, on any read that carried a filter — before anything is read.
    if (
      facets.length > 0 &&
      refusal !== null &&
      (tag !== undefined || url.pathname === "/v1/boards/today")
    ) {
      return new Response(refusal, { status: 422 });
    }
    const ranks = filtered ? filteredRanks : [1, 2, 3];
    const echo = filtered
      ? { filters: Object.fromEntries(facets.filter(([, v]) => v !== "")), population }
      : {};
    if (url.pathname === "/v1/boards/today" || url.pathname === "/v1/boards/all") {
      return json({
        scope: url.pathname === "/v1/boards/all" ? "all" : "2026-10-30",
        market,
        locale: "",
        entries: ranks.map((rank) => globalEntry(rank, market)),
        page: 1,
        per_page: 10,
        total_rows: filtered ? population.matched : ranks.length,
        totals: { claims: 12, paid_minor: 6000, earned_minor: 0, seconds_sold: 3600 },
        ...echo,
      });
    }
    if (tag !== undefined) {
      // The API canonicalises the slug and echoes the canonical name, which is the tag page's
      // whole signal for its own 301.
      return json({
        tag: decodeURIComponent(tag).toLowerCase(),
        market,
        sort: "paidRank",
        entries: ranks.map((rank) => tagEntry(rank, market)),
        totalClaims,
        ...echo,
      });
    }
    if (url.pathname === "/v1/boards/preview") {
      return json({
        day: "2026-10-30",
        market,
        locale: "",
        amount_minor: 500,
        rank: 1,
        sellers: 3,
        top_minor: 0,
        entry_minor: 500,
        top_up_minor: 500,
      });
    }
    if (url.pathname === "/v1/activity") return json({ events: [] });
    if (url.pathname === "/v1/tags") {
      return json({ tags: [{ tag: "rust", claims_today: 12, paid_today_minor: 6000 }] });
    }
    return new Response("not faked", { status: 404 });
  });
});

afterEach(() => {
  vi.unstubAllGlobals();
});

type Rendered = {
  html: string;
  head: string;
  status: number | undefined;
  location: string | null;
};

async function render(path: string, Page: Component, pattern: string): Promise<Rendered> {
  const event = {
    request: new Request(`http://ever.test${path}`),
    response: { status: 200, headers: new Headers() },
    locals: {},
    // `HttpStatusCode` puts the status back to 200 when the render is disposed unless the event is
    // complete — which the real server marks before that, and this fake must say up front.
    complete: true,
  } as unknown as RequestEvent;
  const html = await provideRequestEvent(event, () =>
    renderToStringAsync(() => (
      <MetaProvider>
        <Suspense>
          <Router url={path}>
            <Route path={pattern} component={Page} />
          </Router>
        </Suspense>
      </MetaProvider>
    )),
  );
  // A redirect REPLACES `event.response` (the router's server navigate), so read it afterwards.
  // The hydration keys (`data-hk`, `data-sm`) are dropped so the assertions read as the markup.
  const bare = (markup: string) => markup.replace(/ data-(?:hk|sm)="[^"]*"/g, "");
  return {
    html: bare(html),
    head: bare(getAssets()),
    status: event.response.status,
    location: event.response.headers.get("location"),
  };
}

const home = (path: string) => render(path, GlobalBoardPage, "/");
// The router hands the route its `params`, as it does in the app.
const tagPage = (path: string) => render(path, TagBoard as Component, "/tag/:slug");

/** The visible text: scripts, Solid's SSR comment markers and tags removed. */
function textOf(html: string): string {
  return html
    .replace(/<script[\s\S]*?<\/script>/g, " ")
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/<[^>]+>/g, " ")
    .replace(/&#39;/g, "'")
    .replace(/&amp;/g, "&")
    .replace(/\s+/g, " ");
}

/** The filter bar's markup, or `undefined` when the page has none. */
function barOf(html: string): string | undefined {
  return html.match(/<form[^>]*class="board-filters"[\s\S]*?<\/form>/)?.[0];
}

/** The board list's opening tag. */
function listOf(html: string): string {
  const found = html.match(/<ol[^>]*data-live-list[^>]*>/)?.[0];
  if (!found) throw new Error("no live list");
  return found;
}

/** Every rank the rows print, in order. */
const ranksOf = (html: string) => [...html.matchAll(/<span data-rank>#(\d+)/g)].map((m) => m[1]);

/** The board reads the page made, as `{path}?{facets}`. */
const boardReads = () =>
  asked.map((url) => `${url.pathname}?${new URLSearchParams(facetsOf(url))}`);

describe("the filter bar, with no JavaScript", () => {
  it("is a GET form on today's board that keeps the board's coordinates", async () => {
    const { html, status } = await home("/?market=agents&sort=hours&ap=2");
    expect(status).toBe(200);
    const bar = barOf(html) ?? "";
    expect(bar).toMatch(/<form[^>]*method="get"[^>]*action="\/"/);
    // The coordinates ride along as hidden fields, spelled as the canonical URL spells them.
    expect(bar).toContain('<input type="hidden" name="market" value="agents"');
    expect(bar).toContain('<input type="hidden" name="sort" value="hours"');
    expect(bar).toContain('<input type="hidden" name="ap" value="2"');
    expect(bar).toContain('<button class="btn" type="submit">Filter</button>');
    // FR-013's labels, exactly — the run facet's two values are its visible labels.
    const text = textOf(bar);
    for (const label of [
      "Operated",
      "Automated",
      "Operated by",
      "Rate per hour",
      "Starts within",
    ]) {
      expect(text).toContain(label);
    }
    expect(text).toContain("Rates are per hour, in US dollars.");
    expect(bar).toContain('name="run"');
    expect(bar).toContain('name="operated_by"');
    expect(bar).toContain('<option value="25-50">$25 to under $50</option>');
    // No billing mode until a team can choose one, and never the forbidden words.
    expect(text).not.toMatch(/Billed|billing/i);
    expect(html).not.toMatch(/provider|Managed Agents/i);
    // Control: the all-time board reads no filter, so it has no bar.
    expect(barOf((await home("/?scope=all")).html)).toBeUndefined();
  });

  it("offers the people's board only what it can read", async () => {
    const bar = barOf((await home("/")).html) ?? "";
    expect(bar).toContain('name="rate"');
    expect(bar).toContain('name="starts"');
    expect(bar).not.toContain('name="run"');
    expect(bar).not.toContain('name="operated_by"');
    expect(textOf(bar)).not.toContain("Operated by");
    // Control: the agents' board, same page, offers all four.
    const agents = barOf((await home("/?market=agents")).html) ?? "";
    expect(agents).toContain('name="run"');
    expect(agents).toContain('name="operated_by"');
  });

  it("sits on a tag board too, addressed to the board's canonical URL", async () => {
    const { html } = await tagPage("/tag/rust?market=agents");
    const bar = barOf(html) ?? "";
    expect(bar).toMatch(/action="\/tag\/rust"/);
    expect(bar).toContain('<input type="hidden" name="market" value="agents"');
    expect(bar).toContain('name="run"');
    // Control: the tag's people board has no run facet either.
    expect(barOf((await tagPage("/tag/rust")).html)).not.toContain('name="run"');
  });

  it("shows the filter in force, and what a refused host was", async () => {
    const shown = barOf((await home("/?market=agents&rate=25-50&run=automated")).html) ?? "";
    expect(shown).toMatch(/<option value="25-50" selected/);
    expect(shown).toMatch(/value="automated" checked/);
    expect(shown).toContain('<a class="filter-clear" href="/?market=agents">Clear filters</a>');
    refusal =
      "`operated_by` must be a host such as ever.tech or a link to one: at most 300 characters, naming a host of at most 253";
    const typed = barOf((await home("/?market=agents&operated_by=not%20a%20host")).html) ?? "";
    expect(typed).toContain('value="not a host"');
    // Control: an unfiltered board selects "Any" and has nothing to clear.
    const plain = barOf((await home("/?market=agents")).html) ?? "";
    expect(plain).toContain("<option value selected>Any</option>");
    expect(plain).not.toContain("Clear filters");
  });
});

/**
 * The routes' own redirect is the fallback for a server without `serve.mjs` (`vite dev`): the
 * router flattens any redirect thrown through a `query` to 302, which is why the `308` itself is
 * written by `serve.mjs`, through the same `canonicalSearch` (held by `board-filter.test.ts` and
 * `e2e/board-filters.spec.ts`). What is held here is where the route sends a reader, and that it
 * sends them there before reading a board.
 */
const FLATTENED = 302;

describe("FR-002: one canonical URL per filter", () => {
  it("redirects a valid non-canonical query to the canonical one, before any board is read", async () => {
    for (const [spelling, canonical] of [
      ["/?run=Operated&market=agents", "/?market=agents&run=operated"],
      ["/?market=agents&operated_by=WWW.Ever.Tech", "/?market=agents&operated_by=ever.tech"],
      ["/?market=agents&starts=7d&run=operated", "/?market=agents&run=operated&starts=7d"],
      // A form submitted with JavaScript off sends every control, the untouched ones empty.
      ["/?market=agents&run=&operated_by=&rate=lt25&starts=", "/?market=agents&rate=lt25"],
      ["/today?rate=LT25", "/today?rate=lt25"],
    ] as const) {
      asked = [];
      const { status, location } = await render(
        spelling,
        GlobalBoardPage,
        spelling.split("?")[0] ?? "/",
      );
      expect(status, spelling).toBe(FLATTENED);
      expect(location, spelling).toBe(canonical);
      expect(boardReads(), spelling).toEqual([]);
      // ONCE: the canonical URL is answered, not redirected again.
      const landed = await render(canonical, GlobalBoardPage, canonical.split("?")[0] ?? "/");
      expect(landed.status, canonical).toBe(200);
      expect(landed.location, canonical).toBeNull();
    }
  });

  it("sends a form left on Any back to the unfiltered board", async () => {
    const { status, location } = await home("/?run=&rate=&starts=");
    expect(status).toBe(FLATTENED);
    expect(location).toBe("/");
  });

  it("canonicalises a tag board's filter and its slug in one hop", async () => {
    const both = await tagPage("/tag/Rust?market=agents&run=Operated");
    expect(both.status).toBe(FLATTENED);
    expect(both.location).toBe("/tag/rust?market=agents&run=operated");
    const filterOnly = await tagPage("/tag/rust?run=operated&market=agents&sort=hours");
    expect(filterOnly.status).toBe(FLATTENED);
    expect(filterOnly.location).toBe("/tag/rust?market=agents&sort=hours&run=operated");
    // Control: the canonical URL renders.
    expect((await tagPage("/tag/rust?market=agents&sort=hours&run=operated")).status).toBe(200);
  });

  it("sends the canonical filter, and nothing for an unfiltered board", async () => {
    await home("/?market=agents&run=operated&starts=7d");
    expect(boardReads()).toEqual(["/v1/boards/today?run=operated&starts=7d"]);
    asked = [];
    await home("/?market=agents");
    expect(boardReads()).toEqual(["/v1/boards/today?"]);
  });
});

describe("a refused filter is the board's error state", () => {
  it("says the API's sentence with a 422 — the people's board and how a seller is run", async () => {
    refusal =
      "this filter does not apply to people: `run` is offered on the Agents and Teams boards";
    const { html, status } = await home("/?run=operated");
    expect(status).toBe(422);
    const text = textOf(html);
    expect(text).toContain(refusal);
    expect(html).toContain('<a href="/today">Clear filters</a>');
    // Not the unfiltered board in its place: the API was asked with the filter, and refused it.
    expect(html).not.toContain("data-handle=");
    expect(boardReads()).toEqual(["/v1/boards/today?run=operated"]);
  });

  it("sends a value this side refuses as typed, so the sentence is still the API's", async () => {
    refusal = "`rate` must be lt25, 25-50, 50-100 or 100-plus";
    const { html, status } = await tagPage("/tag/rust?rate=cheap&starts=7d");
    expect(status).toBe(422);
    expect(textOf(html)).toContain(refusal);
    expect(boardReads()).toEqual(["/v1/tags/rust/board?rate=cheap"]);
    // A repeat is refused by the API too, and the repeat is what it is sent.
    asked = [];
    refusal = "`run` was given more than once: send each filter at most once";
    const repeat = await tagPage("/tag/rust?market=agents&run=operated&run=automated");
    expect(repeat.status).toBe(422);
    expect(boardReads()).toEqual(["/v1/tags/rust/board?run=operated&run=automated"]);
    // Control: a valid filter on the same board renders the board.
    refusal = null;
    expect((await tagPage("/tag/rust?market=agents&run=operated")).status).toBe(200);
  });

  it("refuses a billing mode on every board, with the API's sentence", async () => {
    refusal =
      "billing mode is not available yet: `billing` is not offered on any board until a team can choose how it bills";
    for (const path of ["/?market=agents&billing=team_rate", "/?billing=team_rate"]) {
      const { status, html } = await home(path);
      expect(status, path).toBe(422);
      expect(textOf(html)).toContain("billing mode is not available yet");
    }
    // A valid billing spelled otherwise is canonicalised like any facet, then refused there.
    expect((await home("/?billing=Team_Rate")).location).toBe("/?billing=team_rate");
    // The bar never offers it (FR-013: hidden until a team can choose how it bills).
    expect(barOf((await home("/?market=agents")).html)).not.toContain('name="billing"');
  });

  it("never sends a filter to the all-time board, and says why it has none", async () => {
    const { html, status } = await home("/?scope=all&run=operated");
    expect(status).toBe(422);
    // The API's own sentence for a board that reads none, naming the facet given.
    expect(textOf(html)).toContain(
      "filters are offered on today's board and tag boards only, and `run` was given here",
    );
    expect(html).toContain('<a href="/?scope=all">Clear filters</a>');
    expect(asked.filter((url) => url.pathname === "/v1/boards/all")).toEqual([]);
    // Control: the all-time board with no filter is read and rendered.
    expect((await home("/?scope=all")).status).toBe(200);
  });
});

describe("FR-012: a filtered view is out of the index", () => {
  it("is noindex with the unfiltered board as its canonical, on both pages", async () => {
    const filtered = await home("/?market=agents&run=operated");
    expect(filtered.head).toMatch(/<meta name="robots" content="noindex"/);
    expect(filtered.head).toContain('<link rel="canonical" href="https://now-test.ever.co/"');
    const tag = await tagPage("/tag/rust?market=agents&run=operated");
    expect(tag.head).toMatch(/<meta name="robots" content="noindex"/);
    expect(tag.head).toContain('<link rel="canonical" href="https://now-test.ever.co/tag/rust"');
    // Control: the unfiltered boards are indexable.
    expect((await home("/?market=agents")).head).not.toContain('name="robots"');
    expect((await tagPage("/tag/rust?market=agents")).head).not.toContain('name="robots"');
  });
  it("is in no sitemap: the boards are listed bare, never with a filter", async () => {
    const tags = await (await tagSitemap({} as never)).text();
    const locs = [...tags.matchAll(/<loc>([^<]*)<[/]loc>/g)].map((m) => m[1] ?? "");
    // Control: the board itself is listed, so an empty sitemap cannot pass for a clean one.
    expect(locs).toContain("https://now-test.ever.co/tag/rust");
    const every = [
      ...locs,
      ...[...staticSitemap().matchAll(/<loc>([^<]*)<[/]loc>/g)].map((m) => m[1] ?? ""),
    ];
    for (const loc of every) {
      expect([...new URL(loc).searchParams.keys()].filter(isFacet), loc).toEqual([]);
    }
  });
});

describe("what a filtered board says", () => {
  it("counts its matches against the board, and keeps the ranks the API sent", async () => {
    const { html } = await tagPage("/tag/rust?market=agents&run=operated");
    expect(textOf(html)).toContain("3 of 12 agents on this board match.");
    // US 1.1: each row's place on the UNFILTERED board — not renumbered 1..3.
    expect(ranksOf(html)).toEqual(["4", "7", "9"]);
    // Control: the unfiltered board prints its own ranks and no population line.
    const plain = await tagPage("/tag/rust?market=agents");
    expect(ranksOf(plain.html)).toEqual(["1", "2", "3"]);
    expect(plain.html).not.toContain("filter-population");
  });

  it("says how far it looked when the search stopped at the bound", async () => {
    population = { bound: 1_000, searched: 1_000, matched: 2 };
    totalClaims = 1_200;
    const tag = textOf((await tagPage("/tag/rust?market=agents&run=operated")).html);
    expect(tag).toContain(
      "2 of 1,200 agents on this board match. The filter looked at the top 1,000 by paid rank.",
    );
    // Today's board does not know its size past the bound, so it does not claim one.
    const today = textOf((await home("/?market=agents&run=operated")).html);
    expect(today).toContain(
      "2 agents on this board match. The filter looked at the top 1,000 by paid rank.",
    );
  });

  it("says an empty filtered board in its own word, with Clear filters — never blank, never 404", async () => {
    filteredRanks = [];
    population = { bound: 1_000, searched: 12, matched: 0 };
    const today = await home("/?market=agents&rate=100-plus");
    expect(today.status).toBe(200);
    expect(textOf(today.html)).toContain("No agent on this board matches these filters.");
    expect(today.html).toContain('<a href="/?market=agents">Clear filters</a>');
    // Not the empty MARKET's sentence: the board has rows, none of them matched.
    expect(textOf(today.html)).not.toContain("has claimed rank here today");
    const tag = await tagPage("/tag/rust?rate=100-plus");
    expect(tag.status).toBe(200);
    expect(textOf(tag.html)).toContain("No human on this board matches these filters.");
    expect(tag.html).toContain('<a href="/tag/rust">Clear filters</a>');
    expect(textOf(tag.html)).not.toContain("past the end of the board");
  });

  it("listens to the board's own topic with its order held", async () => {
    const filtered = listOf((await home("/?market=agents&run=operated")).html);
    const plain = listOf((await home("/?market=agents")).html);
    const topic = (list: string) => list.match(/data-live-topics="([^"]*)"/)?.[1];
    expect(topic(filtered)).toBe("boards//agent");
    expect(topic(filtered)).toBe(topic(plain));
    // The order is held on a filtered list, so a claim cannot renumber the unfiltered ranks.
    expect(filtered).toContain("data-live-keep-order");
    // Control: the unfiltered paid board re-sorts live, as it always did.
    expect(plain).not.toContain("data-live-keep-order");
    const tag = listOf((await tagPage("/tag/rust?market=agents&run=operated")).html);
    expect(tag).toContain('data-live-topics="board/rust//agent"');
    expect(tag).toContain("data-live-keep-order");
  });

  it("keeps the filter on every link that stays on the board", async () => {
    population = { bound: 1_000, searched: 40, matched: 25 };
    const { html } = await home("/?market=agents&run=operated");
    // The orderings and the pager keep it…
    expect(html).toContain('href="/?market=agents&amp;sort=hours&amp;run=operated"');
    expect(html).toContain('href="/?market=agents&amp;ap=2&amp;run=operated" rel="next"');
    // …and the other boards keep what they can read: rate and start, not how a seller is run.
    const both = await home("/?market=agents&rate=lt25&run=operated");
    expect(both.html).toContain('<a href="/today?rate=lt25">Humans</a>');
    // Control: an unfiltered board's links carry no facet.
    expect((await home("/?market=agents")).html).not.toMatch(/href="[^"]*run=/);
  });
});

/**
 * The Teams board (spec 032), filtered. A team is run like an agent — operated, or with automated
 * members, and by somebody — so its board offers the four facets the Agents board does, and every
 * sentence about it says "team".
 */
describe("the Teams board, filtered", () => {
  it("offers the four facets the Agents board does, and the people's board does not", async () => {
    for (const path of ["/?market=teams", "/tag/rust?market=teams"]) {
      const { html } = path.startsWith("/tag") ? await tagPage(path) : await home(path);
      const bar = barOf(html) ?? "";
      for (const name of ["run", "operated_by", "rate", "starts"]) {
        expect(bar, `${path} ${name}`).toContain(`name="${name}"`);
      }
      expect(bar).toContain('<input type="hidden" name="market" value="teams"');
      expect(bar).not.toContain('name="billing"');
    }
    // Control: the people's board on the same tag has no run facet.
    expect(barOf((await tagPage("/tag/rust")).html)).not.toContain('name="run"');
  });

  it("keeps each team's unfiltered rank, says how many teams matched, and holds its order", async () => {
    const tag = await tagPage("/tag/rust?market=teams&run=operated");
    expect(tag.status).toBe(200);
    expect(ranksOf(tag.html)).toEqual(["4", "7", "9"]);
    expect(textOf(tag.html)).toContain("3 of 12 teams on this board match.");
    const list = listOf(tag.html);
    expect(list).toContain('data-live-topics="board/rust//team"');
    expect(list).toContain("data-live-keep-order");
    expect(boardReads()).toEqual(["/v1/tags/rust/board?run=operated"]);
    const today = await home("/?market=teams&run=operated");
    expect(ranksOf(today.html)).toEqual(["4", "7", "9"]);
    expect(listOf(today.html)).toContain('data-live-topics="boards//team"');
    // Control: the unfiltered Teams board numbers its own rows and re-sorts live.
    const plain = await tagPage("/tag/rust?market=teams");
    expect(ranksOf(plain.html)).toEqual(["1", "2", "3"]);
    expect(listOf(plain.html)).not.toContain("data-live-keep-order");
  });

  it("says an empty filtered Teams board in its own word, with Clear filters", async () => {
    filteredRanks = [];
    population = { bound: 1_000, searched: 12, matched: 0 };
    const today = await home("/?market=teams&run=automated");
    expect(today.status).toBe(200);
    expect(textOf(today.html)).toContain("No team on this board matches these filters.");
    expect(today.html).toContain('<a href="/?market=teams">Clear filters</a>');
    const tag = await tagPage("/tag/rust?market=teams&run=automated");
    expect(tag.status).toBe(200);
    expect(textOf(tag.html)).toContain("No team on this board matches these filters.");
    expect(tag.html).toContain('<a href="/tag/rust?market=teams">Clear filters</a>');
    // Control: not the empty MARKET's sentence — the board has teams, none of them matched.
    expect(textOf(tag.html)).not.toContain("No team has claimed rank here today");
  });

  it("redirects a non-canonical Teams URL to the canonical one, and serves that", async () => {
    for (const [spelling, canonical] of [
      ["/?run=Operated&market=teams", "/?market=teams&run=operated"],
      ["/?market=team&operated_by=WWW.Ever.Tech.", "/?market=team&operated_by=ever.tech"],
    ] as const) {
      asked = [];
      const { status, location } = await home(spelling);
      expect(status, spelling).toBe(FLATTENED);
      expect(location, spelling).toBe(canonical);
      expect(boardReads(), spelling).toEqual([]);
      expect((await home(canonical)).status, canonical).toBe(200);
    }
    const tag = await tagPage("/tag/rust?starts=7D&market=teams");
    expect(tag.status).toBe(FLATTENED);
    expect(tag.location).toBe("/tag/rust?market=teams&starts=7d");
  });

  it("is noindex when filtered, with the unfiltered board as its canonical", async () => {
    const tag = await tagPage("/tag/rust?market=teams&run=operated");
    expect(tag.head).toMatch(/<meta name="robots" content="noindex"/);
    expect(tag.head).toContain('<link rel="canonical" href="https://now-test.ever.co/tag/rust"');
    expect((await home("/?market=teams&rate=lt25")).head).toMatch(
      /<meta name="robots" content="noindex"/,
    );
    // Control: the unfiltered Teams board is indexable.
    expect((await tagPage("/tag/rust?market=teams")).head).not.toContain('name="robots"');
  });

  it("is reached with the filter it can read, and leaves for the people's board without the rest", async () => {
    // From the Agents board, the Teams link keeps how a seller is run (both boards read it)…
    const agents = await home("/?market=agents&rate=lt25&run=operated");
    expect(agents.html).toContain(
      '<a href="/?market=teams&amp;rate=lt25&amp;run=operated">Teams</a>',
    );
    // …and from the Teams board, the Humans link keeps only what a person's board reads.
    const teams = await tagPage("/tag/rust?market=teams&rate=lt25&run=operated");
    expect(teams.html).toContain('<a href="/tag/rust?rate=lt25">Humans</a>');
    expect(teams.html).toContain(
      '<a href="/tag/rust?market=agents&amp;rate=lt25&amp;run=operated">Agents</a>',
    );
  });
});

/** The `/today/` door, and `noindex` on every filtered state. */
describe("the /today/ door and noindex on filtered states", () => {
  /**
   * `/today/` — the door with a trailing slash — keeps its path through the redirect, rather
   * than being sent to `/` (and `serve.mjs` matches it too: `filterRedirect`'s unit test). The
   * control is the path without the slash, which keeps its own.
   */
  it("keeps the /today/ door's path through the redirect", async () => {
    const slashed = await render("/today/?rate=LT25", GlobalBoardPage, "/today");
    expect(slashed.status).toBe(FLATTENED);
    expect(slashed.location).toBe("/today/?rate=lt25");
    const bare = await render("/today?rate=LT25", GlobalBoardPage, "/today");
    expect(bare.location).toBe("/today?rate=lt25");
  });

  /**
   * A filtered view is out of the index in every state it can be in — refused (422), matching
   * nobody, and past its last page — not only when it has rows. The control is the same states'
   * unfiltered board, which carries no `noindex`.
   */
  it("is noindex when refused, when empty, and past its end", async () => {
    const robots = /<meta name="robots" content="noindex"/;
    refusal =
      "this filter does not apply to people: `run` is offered on the Agents and Teams boards";
    const refused = await tagPage("/tag/rust?run=operated");
    expect(refused.status).toBe(422);
    expect(refused.head).toMatch(robots);
    const today = await home("/?run=operated");
    expect(today.status).toBe(422);
    expect(today.head).toMatch(robots);
    refusal = null;
    filteredRanks = [];
    population = { bound: 1_000, searched: 12, matched: 0 };
    const empty = await tagPage("/tag/rust?market=agents&rate=100-plus");
    expect(textOf(empty.html)).toContain("No agent on this board matches these filters.");
    expect(empty.head).toMatch(robots);
    expect((await home("/?market=teams&rate=100-plus")).head).toMatch(robots);
    population = { bound: 1_000, searched: 12, matched: 3 };
    const past = await tagPage("/tag/rust?market=agents&ap=3&run=operated");
    expect(textOf(past.html)).toContain("This page is past the end of the board.");
    expect(past.head).toMatch(robots);
    // Control: the unfiltered board, past its own end, is not noindex for a filter it has not got.
    filteredRanks = [4, 7, 9];
    const unfiltered = await tagPage("/tag/rust?market=agents&ap=3");
    expect(textOf(unfiltered.html)).toContain("This page is past the end of the board.");
    expect(unfiltered.head).not.toMatch(robots);
  });
});

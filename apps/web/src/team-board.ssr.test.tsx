// SPDX-License-Identifier: Apache-2.0
/**
 * The Teams board on the web (spec 032 phase B), rendered on the server the way a visitor with
 * JavaScript off receives it: the HTML string below is the whole page such a visitor gets, and the
 * patcher only ever writes values into nodes already in it.
 *
 * What is held here, each with the control that proves its assertion can fail:
 *
 *  1. Every board page and the tag index offer Humans · Agents · Teams as ordinary links that keep
 *     the page's other coordinates, Humans the default (FR-009, US2.1, spec 016 FR-032).
 *  2. A6: a team row wears the Team badge, the badges spec 031 derives, "×N" above one, and the paid
 *     and earned figures an agent row wears; a person's row wears no "×N" (FR-010, US2.2).
 *  3. The Teams board is live on its own topic, and the API is asked for the Teams board — never
 *     the Humans one standing in for it (FR-011, spec 016 FR-061).
 *  4. An empty Teams board says so — "No team has claimed rank here today" — with the claim call to
 *     action, never a blank, and names the boards that DO hold rank on the tag (US2.3).
 *  5. The activity feed reads a team's claim as a team's and links the board it was paid onto
 *     (US2.4); search and the seller's tag index label and link a team's boards as the Teams board.
 *
 * The API is faked at `fetch`, as in `home-filters.ssr.test.tsx` and for the reason it gives: these
 * pages start several reads at once, and two concurrent first `import()`s of a mocked server module
 * race vitest's mocker. Faking the wire leaves no module to race.
 */
import { MetaProvider } from "@solidjs/meta";
import { Route, Router } from "@solidjs/router";
import { type Component, Suspense } from "solid-js";
import { type RequestEvent, renderToStringAsync } from "solid-js/web";
import { provideRequestEvent } from "solid-js/web/storage";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { ActivityEvent } from "./server/activity";

process.env.EVER_NOW_API_URL = "http://api.test";

vi.mock("~/claim-door/target", async () => {
  const solid = await vi.importActual<typeof import("@solidjs/router")>("@solidjs/router");
  return { loadClaimTarget: solid.query(async () => ({ element: false }), "claim-target") };
});

import { servesInParallel } from "./board/rows";
import DailyDay from "./routes/daily/[date]";
import GlobalBoardPage from "./routes/index";
import SearchPage from "./routes/search";
import { heldBoards, heldKey, standingBoard } from "./routes/sell/tags";
import TagBoard from "./routes/tag/[slug]";
import TagsPage from "./routes/tags";
import TodayBoard from "./routes/today";

/** A closed day, before any clock this suite runs under. */
const DAY = "2026-10-18";

/** Rows on each global board, keyed `{today|all|day}:{market}`; absent is an empty board. */
let globals: Record<string, number> = {};
/** Rows on each tag board, keyed `{tag}:{market}`; absent is no board (the API's 404). */
let tagBoards: Record<string, number> = {};
let events: ActivityEvent[] = [];
/** What `/v1/search` answers. */
let found: unknown = { query: "", sellers: [], tags: [], limit: 25, matching: "", bounded: true };
/** Every board read the page made: `{today|all|day|preview}:{market}` or `tag:{tag}:{market}`. */
let asked: string[] = [];

/**
 * What a seller of each kind serves at once: a team three engagements, an agent four — and a
 * person three as well, the figure a stored card could carry (the API refuses it on write, but a
 * row renders what it is sent). So "a person's row has no ×N" is the row's own rule at work, and
 * a row that printed ×N for any figure above one fails it.
 */
const AT_ONCE: Record<string, number> = { human: 3, agent: 4, team: 3 };

/** One global row, as `/v1/boards/*` sends it; a team's carries Pro, from spec 031's set. */
function globalEntry(market: string, rank: number) {
  return {
    rank,
    seller: `${market}-seller-${rank}`,
    paid_minor: 500 * (10 - rank),
    currency: "USD",
    seconds_sold: 7200,
    seconds_counted: 7200,
    seconds_withheld: 0,
    seconds_excluded: 0,
    hours_capped: false,
    hours_definition: "v1",
    earned_minor: 6000,
    earned_counted_minor: 6000,
    earned_excluded_minor: 0,
    earned_unattributed_minor: 0,
    earned_definition: "v1",
    block_nanos: null,
    display_name: null,
    bio: null,
    kind: market,
    concurrency: AT_ONCE[market] ?? 1,
    badges: market === "team" ? ["team", "pro"] : [market],
    operated_by: null,
    distinct_buyers: 2,
    paused: false,
    basis: "paid",
    span_earned_minor: 0,
    links: [],
    tags: [{ tag: "design", rank: 2 }],
  };
}

/** One tag-board row, as `/v1/tags/{slug}/board` sends it (camelCase). */
function tagEntry(market: string, rank: number) {
  return {
    rank,
    handle: `${market}-seller-${rank}`,
    kind: market,
    displayName: null,
    bio: null,
    links: [],
    amountMinor: 500 * (10 - rank),
    slotPreset: "hour",
    secondsSold: 7200,
    secondsCounted: 7200,
    secondsWithheld: 0,
    secondsExcluded: 0,
    hoursCapped: false,
    hoursDefinition: "v1",
    earnedMinor: 6000,
    earnedCountedMinor: 6000,
    earnedExcludedMinor: 0,
    earnedUnattributedMinor: 0,
    earnedDefinition: "v1",
    distinctBuyers: 2,
    paused: false,
    concurrency: AT_ONCE[market] ?? 1,
    badges: market === "team" ? ["team", "pro"] : [market],
    operatedBy: null,
    rankedSince: "2026-09-20T10:00:00Z",
    lastClaimedAt: "2026-10-20T14:02:00Z",
    tags: [{ tag: "design", rank: 2 }],
  };
}

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

beforeEach(() => {
  globals = { "today:human": 2, "today:team": 2, "all:human": 2, "all:team": 2 };
  tagBoards = { "rust:human": 2, "rust:team": 2 };
  events = [];
  asked = [];
  vi.stubGlobal("fetch", async (input: string | URL) => {
    const url = new URL(String(input));
    const market = url.searchParams.get("market") ?? "human";
    const tagBoard = /^\/v1\/tags\/([^/]+)\/board$/.exec(url.pathname)?.[1];
    if (tagBoard) {
      const tag = decodeURIComponent(tagBoard);
      asked.push(`tag:${tag}:${market}`);
      const count = tagBoards[`${tag}:${market}`] ?? 0;
      if (count === 0) return new Response("no board", { status: 404 });
      const limit = Number(url.searchParams.get("limit") ?? 10);
      return json({
        tag,
        market,
        sort: "paidRank",
        totalClaims: count,
        entries: Array.from({ length: Math.min(count, limit) }, (_, i) => tagEntry(market, i + 1)),
      });
    }
    const board = /^\/v1\/boards\/(today|all|preview|\d{4}-\d{2}-\d{2})$/.exec(url.pathname)?.[1];
    if (board === "preview") {
      asked.push(`preview:${market}`);
      return json({
        day: "2026-10-20",
        market,
        locale: "",
        amount_minor: 500,
        rank: 1,
        sellers: globals[`today:${market}`] ?? 0,
        top_minor: 0,
        entry_minor: 500,
        top_up_minor: 500,
        below_minimum: false,
        currency: "USD",
      });
    }
    if (board) {
      asked.push(`${board}:${market}`);
      const count = globals[`${board}:${market}`] ?? 0;
      return json({
        scope: board === "today" ? "2026-10-20" : board,
        market,
        locale: "",
        entries: Array.from({ length: count }, (_, i) => globalEntry(market, i + 1)),
        page: 1,
        per_page: 10,
        total_rows: count,
        totals: { claims: count, paid_minor: 500 * count, earned_minor: 0, seconds_sold: 0 },
      });
    }
    if (url.pathname === "/v1/days") return json({ days: [DAY] });
    if (url.pathname === "/v1/activity") return json({ events });
    if (url.pathname === "/v1/search") return json(found);
    if (url.pathname === "/v1/tags") {
      // The index counts one market's boards; a tag is on it when that market
      // holds rank on it.
      const tags = Object.entries(tagBoards)
        .filter(([key, count]) => key.endsWith(`:${market}`) && count > 0)
        .map(([key, count]) => ({
          tag: key.slice(0, key.lastIndexOf(":")),
          claims_today: count,
          paid_today_minor: 500 * count,
          top_today_minor: 500,
        }));
      return json({ tags, market, total: tags.length });
    }
    return new Response("not faked", { status: 404 });
  });
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

async function render(
  path: string,
  Page: Component,
  pattern: string,
): Promise<{ html: string; status: number | undefined }> {
  const event = {
    request: new Request(`http://ever.test${path}`),
    response: { status: 200, headers: new Headers() },
    locals: {},
    // `HttpStatusCode` resets the status on dispose unless the event is complete, which the real
    // server marks before that (as `daily.ssr.test.tsx` explains).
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
  return { html, status: event.response.status };
}

const home = async (path: string) => (await render(path, GlobalBoardPage, "/")).html;
const today = async (path: string) => (await render(path, TodayBoard, "/today")).html;
const tag = (path: string) => render(path, TagBoard as Component, "/tag/:slug");
const daily = (path: string) => render(path, DailyDay as Component, "/daily/:date");
const tagsIndex = async (path: string) => (await render(path, TagsPage, "/tags")).html;

/** The visible text: scripts, Solid's SSR comment markers and tags removed. */
function textOf(html: string): string {
  return html
    .replace(/<script[\s\S]*?<\/script>/g, " ")
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/<[^>]+>/g, " ")
    .replace(/&#39;/g, "'")
    .replace(/\s+/g, " ");
}

/** The market switch beside the h1, as `label → href (current)`, in order. */
function switchOf(html: string): string[] {
  const nav = /<nav[^>]*class="market-pick"[^>]*>([\s\S]*?)<\/nav>/.exec(html)?.[1] ?? "";
  return [...nav.matchAll(/<a([^>]*)>([^<]*)<\/a>/g)].map((match) => {
    const attributes = match[1] ?? "";
    const href = /href="([^"]*)"/.exec(attributes)?.[1] ?? "";
    const current = attributes.includes('aria-current="page"') ? " (current)" : "";
    return `${(match[2] ?? "").trim()} → ${href.replace(/&amp;/g, "&")}${current}`;
  });
}

/** One market's board section, or "" when the page has none. */
function section(html: string, market: string): string {
  return (
    new RegExp(`<section[^>]*aria-labelledby="board-${market}"[\\s\\S]*?</section>`).exec(
      html,
    )?.[0] ?? ""
  );
}

/** One row's markup, from its `data-handle` to the next row or the end of its list. */
function rowOf(html: string, handle: string): string {
  const start = html.indexOf(`data-handle="${handle}"`);
  if (start < 0) throw new Error(`no row for ${handle}`);
  const ends = [html.indexOf('class="board-row"', start), html.indexOf("</ol>", start)];
  return html.slice(start, Math.min(...ends.filter((at) => at > 0)));
}

/** One feed item's markup, found by the seller it names. */
function feedItemOf(html: string, seller: string): string {
  const items = html.split(/<li[^>]*class="activity-item"/).slice(1);
  const item = items.find((one) => one.includes(`href="/@${seller}"`));
  if (!item) throw new Error(`no feed item for ${seller}`);
  return item.slice(0, item.indexOf("</li>"));
}

describe("FR-009: Humans · Agents · Teams on every board page, as ordinary links", () => {
  it("offers three links that keep the page's other coordinates, Humans the default", async () => {
    // The front page: span and ordering ride along; a board's page does not (a new market starts
    // at its first page, as the other two always did).
    expect(switchOf(await home("/?scope=all&sort=hours"))).toEqual([
      "Humans → /?scope=all&sort=hours (current)",
      "Agents → /?market=agents&scope=all&sort=hours",
      "Teams → /?market=teams&scope=all&sort=hours",
    ]);
    expect(switchOf(await home("/?market=teams&sort=earned&tp=2"))).toEqual([
      "Humans → /?sort=earned",
      "Agents → /?market=agents&sort=earned",
      "Teams → /?market=teams&sort=earned (current)",
    ]);
    // The singular is the same board, and the page writes the plural for it.
    expect(switchOf(await home("/?market=team"))[2]).toBe("Teams → /?market=teams (current)");
    // `/today`, the second door onto the front page.
    expect(switchOf(await today("/today?market=teams"))[2]).toBe(
      "Teams → /?market=teams (current)",
    );
    // A tag board keeps its ordering.
    expect(switchOf((await tag("/tag/rust?market=teams&sort=hours")).html)).toEqual([
      "Humans → /tag/rust?sort=hours",
      "Agents → /tag/rust?market=agents&sort=hours",
      "Teams → /tag/rust?market=teams&sort=hours (current)",
    ]);
    // A day of the archive keeps its day.
    globals[`${DAY}:team`] = 1;
    expect(switchOf((await daily(`/daily/${DAY}?market=teams`)).html)).toEqual([
      `Humans → /daily/${DAY}`,
      `Agents → /daily/${DAY}?market=agents`,
      `Teams → /daily/${DAY}?market=teams (current)`,
    ]);
    // The tag index keeps its filter, and its rows open the board they count.
    const index = await tagsIndex("/tags?market=teams&q=ru");
    expect(switchOf(index)).toEqual([
      "Humans → /tags?q=ru",
      "Agents → /tags?market=agents&q=ru",
      "Teams → /tags?market=teams&q=ru (current)",
    ]);
    expect(index).toContain('href="/tag/rust?market=teams"');
    expect(textOf(await tagsIndex("/tags?market=teams"))).toContain(
      "with Teams ranks claimed today",
    );
    // Control: the bare URL is the Humans board, marked so, and its rows open the bare tag URL.
    expect(switchOf(await home("/"))[0]).toBe("Humans → /today (current)");
    expect(await tagsIndex("/tags")).toContain('href="/tag/rust"');
  });
});

describe("A6: a team row, beside a person's", () => {
  it("wears the Team badge, spec 031's badges, ×N, and the paid and earned figures", async () => {
    const html = await home("/?market=teams");
    const board = section(html, "team");
    expect(board).toMatch(/<h2[^>]*id="board-team"[^>]*>Teams<\/h2>/);
    const row = rowOf(html, "team-seller-1");
    expect(row).toContain('<span class="badge" title="This seller is a team">team</span>');
    expect(row).toMatch(/class="badge badge-pro"/);
    expect(row).toContain('<span class="parallel" title="Serves 3 buyers at once">×3</span>');
    expect(row).toContain('data-amount="4500"');
    expect(textOf(row)).toContain("$60");
    // The row's other boards stay on the Teams board.
    expect(row).toContain('href="/tag/design?market=teams"');

    // The tag board and a day of the archive draw the same row.
    const onTag = rowOf((await tag("/tag/rust?market=teams")).html, "team-seller-1");
    expect(onTag).toContain(">team</span>");
    expect(onTag).toContain(">×3</span>");
    globals[`${DAY}:team`] = 1;
    const onDay = rowOf((await daily(`/daily/${DAY}?market=teams`)).html, "team-seller-1");
    expect(onDay).toContain(">×3</span>");

    // Control: a person's row on the same pages wears neither the kind badge nor a ×N, and its
    // chips are the bare tag URL.
    const person = rowOf(await home("/"), "human-seller-1");
    expect(person).not.toContain('class="parallel"');
    expect(person).not.toContain(">team</span>");
    expect(person).toContain('href="/tag/design"');
    expect(rowOf((await tag("/tag/rust")).html, "human-seller-1")).not.toContain(
      'class="parallel"',
    );
  });

  it("says ×N for an agent or a team above one, and never for a person", () => {
    expect(servesInParallel({ kind: "team", concurrency: 3 })).toBe(true);
    expect(servesInParallel({ kind: "agent", concurrency: 4 })).toBe(true);
    expect(servesInParallel({ kind: "team", concurrency: 1 })).toBe(false);
    // A person's card cannot mean "×3", whatever the figure says (D54).
    expect(servesInParallel({ kind: "human", concurrency: 3 })).toBe(false);
  });
});

describe("FR-011 and spec 016 FR-061: the Teams board is its own board", () => {
  it("is live on the Teams topic, and is read as the Teams board, never the Humans one", async () => {
    const html = await home("/?market=teams");
    expect(html).toContain('data-live-market="team"');
    expect(html).toContain('data-live-topics="boards//team"');
    expect(html).toContain('data-counters="team"');
    expect(asked.sort()).toEqual(["preview:team", "today:team"]);

    asked = [];
    const onTag = (await tag("/tag/rust?market=teams")).html;
    expect(onTag).toContain('data-live-topics="board/rust//team"');
    expect(asked).toEqual(["tag:rust:team"]);

    // Control: the Humans board is read as itself, on its own topic.
    asked = [];
    expect(await home("/")).toContain('data-live-topics="boards//human"');
    expect(asked.sort()).toEqual(["preview:human", "today:human"]);
  });
});

describe("US2.3: an empty Teams board is never a blank", () => {
  it("says no team has claimed rank today, with the claim call to action", async () => {
    globals["today:team"] = 0;
    const html = await home("/?market=teams");
    const board = textOf(section(html, "team"));
    expect(board).toContain(
      "No team has claimed rank here today. The first rank of the day costs $5. Claim the first rank",
    );
    expect(section(html, "team")).toContain('href="#claim-widget-title"');
    // The call to action lands on the claim widget, already on the Teams board.
    expect(html).toContain('id="claim-widget-title"');
    expect(html).toMatch(/<option[^>]*value="team" selected[^>]*>Teams<\/option>/);
    expect(textOf(html)).toContain("on today's Teams board");
    // The all-time view says the all-time fact.
    globals["all:team"] = 0;
    expect(textOf(await home("/?market=teams&scope=all"))).toContain(
      "No team has ever claimed rank here.",
    );
    // Control: a Teams board with rows says none of it.
    globals["today:team"] = 2;
    expect(textOf(await home("/?market=teams"))).not.toContain("No team has claimed rank");
  });

  it("on a tag board, offers the claim on Teams and names the boards that do hold rank", async () => {
    tagBoards = { "rust:human": 2, "rust:agent": 1 };
    const { html, status } = await tag("/tag/rust?market=teams");
    // A claimed tag is a page, whichever of its boards is shown.
    expect(status).toBe(200);
    const board = section(html, "team");
    expect(textOf(board)).toContain(
      "No team has claimed rank here today. The first rank of the day costs $5. Claim the first rank" +
        " · Ranks claimed here today are on the Humans and Agents boards.",
    );
    expect(board).toContain('href="/dashboard?claim_tag=rust&amp;claim_market=team"');
    expect(board).toContain('href="/tag/rust"');
    expect(board).toContain('href="/tag/rust?market=agents"');
    // The page's own door carries the Teams board too: the header's and the empty board's.
    expect(html.split('href="/dashboard?claim_tag=rust&amp;claim_market=team"')).toHaveLength(3);
    // Both other boards were asked, for one row each, only because this one was empty.
    expect(asked.sort()).toEqual(["tag:rust:agent", "tag:rust:human", "tag:rust:team"]);

    // One other board: the sentence agrees with its number.
    tagBoards = { "rust:human": 2 };
    expect(textOf(section((await tag("/tag/rust?market=teams")).html, "team"))).toContain(
      "Ranks claimed here today are on the Humans board.",
    );
    // A tag no board holds is the unclaimed page — a 404 — and its door names Teams.
    tagBoards = {};
    const unclaimed = await tag("/tag/rust?market=teams");
    expect(unclaimed.status).toBe(404);
    expect(unclaimed.html).toContain('href="/dashboard?claim_tag=rust&amp;claim_market=team"');
    // Control: the Humans board's door stays the bare one it always was.
    tagBoards = { "rust:human": 2 };
    const humans = (await tag("/tag/rust")).html;
    expect(humans).toContain('href="/dashboard?claim_tag=rust"');
    expect(humans).not.toContain("claim_market");
  });

  it("on a day of the archive, says no team ranked that day", async () => {
    // The label drops the year while it is the current one, so the clock is set beside the day.
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(new Date("2026-10-20T12:00:00Z"));
    globals = { [`${DAY}:human`]: 2 };
    const { html, status } = await daily(`/daily/${DAY}?market=teams`);
    expect(status).toBe(200);
    expect(textOf(section(html, "team"))).toContain("No team ranked on 18 Oct.");
    // A day only teams ranked on is a day with a board, read from the Humans view too.
    globals = { [`${DAY}:team`]: 1 };
    expect((await daily(`/daily/${DAY}`)).status).toBe(200);
    // Control: a day nobody ranked on is the 404 it was.
    globals = {};
    expect((await daily(`/daily/${DAY}?market=teams`)).status).toBe(404);
  });
});

describe("US2.4: a team's claim reads as a team's, and links the board it is on", () => {
  it("prefixes Team in the feed and links each claim to its own board", async () => {
    const at = "2026-10-20T14:02:00Z";
    const claim = (seller: string, tag: string, market: string): ActivityEvent => ({
      kind: "rank.claimed",
      seller,
      tag,
      locale: "",
      market,
      amount_minor: 500,
      currency: "USD",
      at,
    });
    events = [
      claim("stack-smiths", "rust", "team"),
      claim("atlas", "go", "agent"),
      claim("maria", "seo", "human"),
      { kind: "time.sold", seller: "otto", amount_minor: 1200, currency: "USD", at },
    ];
    const html = await home("/");

    const team = feedItemOf(html, "stack-smiths");
    expect(textOf(team)).toContain("Team stack-smiths has paid for rank in rust");
    expect(team).toContain('href="/tag/rust?market=teams"');
    // An agent's claim links the Agents board, and is not called a team's.
    const agent = feedItemOf(html, "atlas");
    expect(agent).toContain('href="/tag/go?market=agents"');
    expect(textOf(agent)).not.toContain("Team");
    // Control: a person's claim is the bare tag URL and no prefix, as it always was; a sale has
    // no board and no prefix.
    const person = feedItemOf(html, "maria");
    expect(person).toContain('href="/tag/seo"');
    expect(textOf(person)).not.toContain("Team");
    expect(textOf(feedItemOf(html, "otto"))).not.toContain("Team");
  });

  /**
   * The seller's tag index's `You` column reads the shown market's boards only. Keyed by tag alone,
   * a team's Teams rank showed on the Agents index as "#1, your rank on rust", beside a door that
   * opened an Agents claim the API refuses a team.
   */
  it("reads a seller's rank in the `You` column off the shown market's boards only", () => {
    const held = heldBoards([
      { tag: "rust", market: "team", rank: 1 },
      { tag: "rust", market: "human", rank: 4 },
      // The same tag's Humans board in another locale (D98): the best of the two, counted as two.
      { tag: "rust", market: "human", rank: 2 },
    ]);
    expect(held.get(heldKey("rust", "team"))).toEqual({ rank: 1, boards: 1 });
    expect(held.get(heldKey("rust", "human"))).toEqual({ rank: 2, boards: 2 });
    // The Agents index: the seller holds nothing there, whatever they hold on the tag's others.
    expect(held.get(heldKey("rust", "agent"))).toBeUndefined();
    // Control: a key without the market would make these two collide.
    expect(heldKey("rust", "team")).not.toBe(heldKey("rust", "agent"));
  });

  it("names a team's standing Teams on the seller's tag index", () => {
    expect(standingBoard("team", "")).toBe("Teams");
    expect(standingBoard("team", "es")).toBe("Teams · es");
    expect(standingBoard("agent", "")).toBe("Agents");
    // Control: a person's board, and a word this build does not know, are the Humans board.
    expect(standingBoard("human", "")).toBe("Humans");
    expect(standingBoard("robot", "")).toBe("Humans");
  });

  it("links a team's tags in search to the Teams board it ranks on", async () => {
    found = {
      query: "ru",
      sellers: [
        { handle: "stack-smiths", display_name: null, tagline: null, kind: "team", tags: ["rust"] },
        { handle: "maria", display_name: null, tagline: null, kind: "human", tags: ["rust"] },
      ],
      tags: [{ tag: "rust", claims_today: 3 }],
      limit: 25,
      matching: "",
      bounded: true,
    };
    const { html } = await render("/search?q=ru", SearchPage, "/search");
    const team = html.slice(html.indexOf('data-search-seller="stack-smiths"'));
    expect(team.slice(0, team.indexOf("</li>"))).toContain('href="/tag/rust?market=teams"');
    // Control: a person's chip is the bare tag URL, the Humans board.
    const person = html.slice(html.indexOf('data-search-seller="maria"'));
    expect(person.slice(0, person.indexOf("</li>"))).toMatch(/class="tag-chip" href="\/tag\/rust"/);
  });
});

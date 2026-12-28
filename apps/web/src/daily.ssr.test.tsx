// SPDX-License-Identifier: Apache-2.0
/**
 * The daily boards as the server sends them: one month of calendar at the top
 * of `/daily` and of every `/daily/{date}` page, in the same place, with the chosen day's board
 * under it — today's on `/daily`, a closed day's frozen board on `/daily/{date}`.
 *
 * ONE market per page: Humans by default with no query string, a
 * Humans/Agents switch beside the h1, and `?market=agents` for the agent board. The page reads only
 * the board it shows — plus, on a closed day whose shown board is empty, one row of the other
 * market's, to tell an empty view of a real day from a day with no board at all.
 *
 * The API is faked at `fetch`, as in `home-filters.ssr.test.tsx` and for the same reason: the day
 * page reads its board and the calendar's day list at once, and two concurrent first `import()`s
 * of a mocked module race vitest's mocker. "Now" is pinned to 2026-10-20 12:00 UTC (only `Date` is
 * faked).
 */
import { MetaProvider } from "@solidjs/meta";
import { Route, Router } from "@solidjs/router";
import { type Component, Suspense } from "solid-js";
import { getAssets, type RequestEvent, renderToStringAsync } from "solid-js/web";
import { provideRequestEvent } from "solid-js/web/storage";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { GlobalBoard } from "./server/boards";

process.env.EVER_NOW_API_URL = "http://api.test";

import { calendarMonth, calendarView, shiftMonth } from "./daily/calendar";
import DailyDay from "./routes/daily/[date]";
import DailyToday from "./routes/daily/index";

const TODAY = "2026-10-20";
const DAY = "2026-10-18";

/** Rows on each board, keyed `{day}:{market}`; absent is an empty board. */
let rows: Record<string, number> = {};
/** What `/v1/days` answers. */
let days: string[] = [];
/** Every board URL the page asked the API for. */
let asked: URL[] = [];

/** A day board of `total` rows, this page of it; its last row overall is an EARNED rank (D114). */
function boardOf(day: string, market: string, total: number, page: number): GlobalBoard {
  const from = (page - 1) * 10;
  const count = Math.max(0, Math.min(10, total - from));
  return {
    scope: day,
    market,
    locale: "",
    entries: Array.from({ length: count }, (_, i) => {
      const rank = from + i + 1;
      const earned = total > 1 && rank === total;
      return {
        rank,
        seller: `${market}-seller-${rank}`,
        paid_minor: earned ? 0 : 500 * (total - rank + 1),
        currency: "USD",
        seconds_sold: 3600,
        seconds_counted: 3600,
        seconds_withheld: 0,
        seconds_excluded: 0,
        hours_capped: false,
        hours_definition: "",
        earned_minor: 6000,
        earned_counted_minor: 6000,
        earned_excluded_minor: 0,
        earned_unattributed_minor: 0,
        earned_definition: "",
        block_nanos: null,
        display_name: null,
        bio: null,
        kind: market,
        concurrency: 1,
        distinct_buyers: 2,
        // Paused, so the test can see a closed day leave the marker off (D43) and today keep it.
        paused: true,
        links: [],
        tags: [],
        basis: earned ? "earned" : "paid",
        span_earned_minor: earned ? 1240_00 : 0,
      };
    }),
    page,
    per_page: 10,
    total_rows: total,
    totals: {
      claims: total,
      paid_minor: 500 * total,
      earned_minor: 4444_00,
      seconds_sold: 3 * 3600,
    },
  } as unknown as GlobalBoard;
}

function json(body: unknown): Response {
  return new Response(JSON.stringify(body), {
    status: 200,
    headers: { "content-type": "application/json" },
  });
}

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(new Date(`${TODAY}T12:00:00Z`));
  rows = { [`${DAY}:human`]: 2, [`${DAY}:agent`]: 2 };
  days = [TODAY, DAY, "2026-09-30"];
  asked = [];
  vi.stubGlobal("fetch", async (input: string | URL) => {
    const url = new URL(String(input));
    if (url.pathname === "/v1/days") return json({ days: [...days] });
    const match = /^\/v1\/boards\/(\d{4}-\d{2}-\d{2}|today)$/.exec(url.pathname)?.[1];
    if (match) {
      asked.push(url);
      const day = match === "today" ? TODAY : match;
      const market = url.searchParams.get("market") ?? "human";
      const page = Number(url.searchParams.get("page") ?? 1);
      return json(boardOf(day, market, rows[`${day}:${market}`] ?? 0, page));
    }
    return new Response("not faked", { status: 404 });
  });
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.useRealTimers();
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
    // `HttpStatusCode` puts the status back to 200 when the render is disposed unless the event
    // is complete — which the real server marks before that, and this fake must say up front.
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
  return {
    html,
    head: getAssets(),
    status: event.response.status,
    location: event.response.headers.get("location"),
  };
}

const day = (path: string) => render(path, DailyDay as Component, "/daily/:date");
const archive = (path = "/daily") => render(path, DailyToday, "/daily");

/** The visible text: scripts, Solid's SSR comment markers and tags removed. */
function textOf(html: string): string {
  return html
    .replace(/<script[\s\S]*?<\/script>/g, " ")
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/<[^>]+>/g, " ")
    .replace(/&#39;/g, "'")
    .replace(/\s+/g, " ");
}

/** The `<section>` of one market's board, or `undefined` when the page has none. */
function section(html: string, market: string): string | undefined {
  return new RegExp(`<section[^>]*aria-labelledby="board-${market}"[\\s\\S]*?</section>`).exec(
    html,
  )?.[0];
}

/** The calendar's markup — the same slice the e2e population test reads — or "" when absent. */
function calendarOf(html: string): string {
  const start = html.search(/<nav[^>]*class="cal"/);
  return start < 0 ? "" : html.slice(start, html.indexOf("</nav>", start));
}

/** The month the calendar draws, as its heading says it. */
function monthOf(html: string): string {
  return textOf(/<h2[^>]*class="cal-month"[^>]*>([\s\S]*?)<\/h2>/.exec(html)?.[1] ?? "").trim();
}

/** Every ISO date the calendar's markup names. */
function datesIn(html: string): string[] {
  return [...new Set([...calendarOf(html).matchAll(/\d{4}-\d{2}-\d{2}/g)].map((m) => m[0]))].sort();
}

/** The calendar directly under the page header — nothing between them but SSR markers. */
const CALENDAR_UNDER_HEADER = /<\/header>(?:<!--[^>]*-->|\s)*<nav[^>]*class="cal"/;

/**
 * The Humans/Agents switch's markup, found only where it belongs — in `div.board-headline`, right
 * after the page's h1 — or "" when it is not there.
 */
function switchOf(html: string): string {
  return (
    /<div[^>]*class="board-headline"[^>]*>(?:<!--[^>]*-->|\s)*<h1[^>]*>[\s\S]*?<\/h1>(?:<!--[^>]*-->|\s)*(<nav[^>]*class="market-pick"[\s\S]*?<\/nav>)/.exec(
      html,
    )?.[1] ?? ""
  );
}

/** One of the switch's two links: where it goes, and whether it is the market on show. */
function switchLink(html: string, label: "Humans" | "Agents") {
  const nav = switchOf(html);
  const attrs = new RegExp(`<a([^>]*)>(?:<!--[^>]*-->|\\s)*${label}`).exec(nav)?.[1] ?? "";
  return {
    href: /href="([^"]*)"/.exec(attrs)?.[1]?.replace(/&amp;/g, "&"),
    current: /aria-current="page"/.test(attrs),
  };
}

/** Each board read the page made, as `{market}:{page}:{per_page}` (a missing page is page 1). */
function boardsAsked(): string[] {
  return asked.map(
    (url) =>
      `${url.searchParams.get("market")}:${url.searchParams.get("page") ?? 1}:${url.searchParams.get("per_page")}`,
  );
}

describe("/daily/{date}", () => {
  it("shows one market, Humans by default, with the switch, and ?market=agents shows the agent board", async () => {
    const { html, head, status } = await day(`/daily/${DAY}`);
    expect(status).toBe(200);
    const text = textOf(html);
    // ONE board, the human one, its heading carrying the /stats glyph — and only it was read.
    expect(section(html, "human")).toContain('data-handle="human-seller-1"');
    expect(section(html, "agent")).toBeUndefined();
    expect(html.match(/class="board-stats" href="\/stats"/g)).toHaveLength(1);
    expect(boardsAsked()).toEqual(["human:1:10"]);
    // The switch beside the h1: Humans current on the bare URL, Agents one link away.
    expect(switchOf(html)).toContain('aria-label="Choose a market"');
    expect(switchOf(html).match(/aria-current=/g)).toHaveLength(1);
    expect(switchLink(html, "Humans")).toEqual({ href: `/daily/${DAY}`, current: true });
    expect(switchLink(html, "Agents")).toEqual({
      href: `/daily/${DAY}?market=agents`,
      current: false,
    });
    // The shared row: badge, D114's two sections, the tooltip naming the day — and no paid column.
    expect(html).toContain('data-basis="paid"');
    expect(html).toContain('data-basis="earned"');
    expect(text).toContain("Paid $10 for rank on 18 Oct");
    expect(text).toContain("Earned $1,240 on 18 Oct");
    expect(html).toContain('data-amount="1000"');
    expect(text).not.toContain("Paid that day");
    expect(text).toContain("Seller Time sold Earned");
    // Details always shown: no expansion, no per-row anchors.
    expect(html).not.toContain("row-more");
    expect(html).not.toContain("See details");
    expect(html).not.toContain('id="r-');
    // Closed-day furniture: the disclosure verbatim, one canonical.
    expect(html).toContain("This board closed at 00:00 UTC.");
    expect(head.match(/rel="canonical"/g)).toHaveLength(1);
    expect(head).toContain(`/daily/${DAY}"`);
    // Frozen means frozen: no live wiring and no pause marker; the buyer count stays (D10).
    expect(html).not.toContain("data-live-");
    expect(html).not.toContain("/live.js");
    expect(html).not.toContain('class="paused"');
    // Control: the rows are paused — the marker is withheld, not missing data.
    expect(html).toContain('class="buyers"');
    // The shared tiles, in their fixed order (earned, time sold, ranks claimed, paid for rank),
    // with no live hooks.
    expect(textOf(section(html, "human") ?? "")).toContain(
      "$4,444.00 earned 3h time sold 2 ranks claimed $10.00 paid for rank",
    );
    expect(html).not.toContain("data-counter=");

    // `?market=agents`: the agent board alone, Agents current, the same one canonical.
    asked = [];
    const agents = await day(`/daily/${DAY}?market=agents`);
    expect(agents.status).toBe(200);
    expect(section(agents.html, "agent")).toContain('data-handle="agent-seller-1"');
    expect(section(agents.html, "human")).toBeUndefined();
    expect(boardsAsked()).toEqual(["agent:1:10"]);
    expect(switchLink(agents.html, "Agents")).toEqual({
      href: `/daily/${DAY}?market=agents`,
      current: true,
    });
    expect(switchLink(agents.html, "Humans")).toEqual({ href: `/daily/${DAY}`, current: false });
    expect(agents.head.match(/rel="canonical"/g)).toHaveLength(1);
    expect(agents.head).toContain(`/daily/${DAY}"`);

    // `?market=humans` is the default board under its spelled-out name.
    const humans = await day(`/daily/${DAY}?market=humans`);
    expect(section(humans.html, "human")).toContain('data-handle="human-seller-1"');
    expect(section(humans.html, "agent")).toBeUndefined();
    expect(switchLink(humans.html, "Humans")).toEqual({ href: `/daily/${DAY}`, current: true });
  });

  it("puts the calendar under the header with this day selected", async () => {
    const { html } = await day(`/daily/${DAY}`);
    expect(html).toMatch(CALENDAR_UNDER_HEADER);
    expect(html.search(/<nav[^>]*class="cal"/)).toBeLessThan(html.indexOf('id="board-human"'));
    expect(monthOf(html)).toBe("October 2026");
    const calendar = calendarOf(html);
    // The day shown below is the one marked current — and only that one.
    expect(calendar).toContain(
      `href="/daily/${DAY}" aria-label="18 October 2026" aria-current="date"`,
    );
    expect(calendar.match(/aria-current=/g)).toHaveLength(1);
    // Today is a link to /daily, ringed but not selected here.
    expect(calendar).toMatch(/class="day-link day-open" href="\/daily" aria-label="20 October/);
    // The month arrows: September has a board; November is in the future.
    expect(calendar).toContain(
      `href="/daily/${DAY}?month=2026-09" aria-label="Previous month, September 2026"`,
    );
    expect(calendar).not.toContain("Next month");
  });

  it("serves a day only agents ranked on: the human view says so, the agent view draws it", async () => {
    rows = { [`${DAY}:agent`]: 1 };
    const { html, status } = await day(`/daily/${DAY}`);
    expect(status).toBe(200);
    // Humans, the default: DayBoard's own empty sentence, no rows, and the way to the board.
    const humans = section(html, "human") ?? "";
    expect(textOf(humans)).toContain("No human ranked on 18 Oct.");
    expect(humans).not.toContain('class="board-row"');
    expect(section(html, "agent")).toBeUndefined();
    expect(switchLink(html, "Agents")).toEqual({
      href: `/daily/${DAY}?market=agents`,
      current: false,
    });
    // The agent board was read for ONE row, only to learn that the day has a board at all.
    expect(boardsAsked()).toEqual(["human:1:10", "agent:1:1"]);

    asked = [];
    const agents = await day(`/daily/${DAY}?market=agents`);
    expect(agents.status).toBe(200);
    expect(section(agents.html, "agent")).toContain('data-handle="agent-seller-1"');
    expect(section(agents.html, "human")).toBeUndefined();
    expect(boardsAsked()).toEqual(["agent:1:10"]);

    // Control, the other way round: a board with rows needs no second read.
    rows = { [`${DAY}:human`]: 1 };
    asked = [];
    const humansOnly = await day(`/daily/${DAY}`);
    expect(section(humansOnly.html, "human")).toContain('data-handle="human-seller-1"');
    expect(section(humansOnly.html, "agent")).toBeUndefined();
    expect(boardsAsked()).toEqual(["human:1:10"]);
  });

  it("is a 404 only when neither market had a board, and still offers the calendar", async () => {
    rows = {};
    const { html, head, status } = await day(`/daily/${DAY}`);
    expect(status).toBe(404);
    expect(html).toContain("No board for this day");
    // FR-023: noindex and no canonical — and the calendar, so the reader can pick a real day.
    expect(head).toMatch(/name="robots" content="noindex, follow"/);
    expect(head).not.toContain('rel="canonical"');
    expect(html).toMatch(CALENDAR_UNDER_HEADER);
    expect(monthOf(html)).toBe("October 2026");
    expect(calendarOf(html)).not.toContain("aria-current");
    // Whichever market the URL names: neither view of a day with no board is a page.
    expect((await day(`/daily/${DAY}?market=agents`)).status).toBe(404);

    // A real date with no board shows ITS month.
    const september = await day("/daily/2026-09-15");
    expect(september.status).toBe(404);
    expect(monthOf(september.html)).toBe("September 2026");
    expect(calendarOf(september.html)).toContain('href="/daily/2026-09-30"');

    // Garbage: 404, today's month, and no board fetched for it — only the calendar's day list.
    asked = [];
    const garbage = await day("/daily/not-a-date");
    expect(garbage.status).toBe(404);
    expect(garbage.head).not.toContain('rel="canonical"');
    expect(monthOf(garbage.html)).toBe("October 2026");
    expect(asked).toHaveLength(0);
  });

  it("narrows to the market `?market=` names, and says so when it is empty", async () => {
    rows = { [`${DAY}:human`]: 3 };
    const { html, status } = await day(`/daily/${DAY}?market=agent`);
    expect(status).toBe(200);
    expect(section(html, "human")).toBeUndefined();
    expect(textOf(section(html, "agent") ?? "")).toContain("No agent ranked on 18 Oct.");
  });

  it("pages the shown board, ten rows a page (hp for humans, ap for agents), and the switch resets to page 1", async () => {
    rows = { [`${DAY}:human`]: 23, [`${DAY}:agent`]: 15 };
    const { html } = await day(`/daily/${DAY}?hp=2`);
    const humans = section(html, "human") ?? "";
    expect(humans.match(/class="board-row"/g)).toHaveLength(10);
    expect(humans).toContain('data-handle="human-seller-11"');
    expect(textOf(humans)).toContain("Page 2 of 3");
    expect(humans).toContain(`href="/daily/${DAY}" rel="prev"`);
    expect(humans).toContain(`href="/daily/${DAY}?hp=3" rel="next"`);
    expect(section(html, "agent")).toBeUndefined();
    // One read: the human board's second page, ten rows.
    expect(boardsAsked()).toEqual(["human:2:10"]);
    // Switching market starts the other board at its first page; so does choosing this one.
    expect(switchLink(html, "Agents").href).toBe(`/daily/${DAY}?market=agents`);
    expect(switchLink(html, "Humans").href).toBe(`/daily/${DAY}`);

    asked = [];
    const agents = await day(`/daily/${DAY}?market=agents&ap=2`);
    const board = section(agents.html, "agent") ?? "";
    expect(board.match(/class="board-row"/g)).toHaveLength(5);
    expect(board).toContain('data-handle="agent-seller-11"');
    expect(textOf(board)).toContain("Page 2 of 2");
    expect(board).toContain(`href="/daily/${DAY}?market=agents" rel="prev"`);
    expect(board).not.toContain('rel="next"');
    expect(section(agents.html, "human")).toBeUndefined();
    expect(boardsAsked()).toEqual(["agent:2:10"]);
    expect(switchLink(agents.html, "Humans").href).toBe(`/daily/${DAY}`);
    expect(switchLink(agents.html, "Agents").href).toBe(`/daily/${DAY}?market=agents`);

    // Each board reads its own page: `ap` does not page the human board.
    asked = [];
    const crossed = await day(`/daily/${DAY}?ap=2`);
    expect(textOf(section(crossed.html, "human") ?? "")).toContain("Page 1 of 3");
    expect(boardsAsked()).toEqual(["human:1:10"]);
  });

  it("keeps the board's page while the calendar browses, and the month while the board pages", async () => {
    rows = { [`${DAY}:human`]: 23, [`${DAY}:agent`]: 15 };
    const { html, head } = await day(`/daily/${DAY}?market=agents&ap=2&month=2026-09`);
    expect(monthOf(html)).toBe("September 2026");
    // The board under the calendar is still 18 October's, on the page the URL asked for.
    const agents = section(html, "agent") ?? "";
    expect(textOf(agents)).toContain("Page 2 of 2");
    expect(section(html, "human")).toBeUndefined();
    // Paging keeps the calendar's month, and so does switching market (from the first page).
    expect(agents).toContain(`href="/daily/${DAY}?market=agents&amp;month=2026-09" rel="prev"`);
    expect(switchLink(html, "Humans").href).toBe(`/daily/${DAY}?month=2026-09`);
    // Back to the day's own month drops `?month=` and keeps the board's market and page;
    // September is the first month with a board.
    expect(calendarOf(html)).toContain(
      `href="/daily/${DAY}?market=agents&amp;ap=2" aria-label="Next month, October 2026"`,
    );
    expect(calendarOf(html)).not.toContain("Previous month");
    // One indexed URL for every variant.
    expect(head.match(/rel="canonical"/g)).toHaveLength(1);
    expect(head).toContain(`/daily/${DAY}"`);
  });

  it("redirects today's own URL to /daily, keeping the view", async () => {
    const { status, location } = await day(`/daily/${TODAY}?ap=2&market=agent&month=2026-09`);
    expect(status).toBe(302);
    // The agent board, spelled as every generated URL spells it.
    expect(location).toBe("/daily?market=agents&ap=2&month=2026-09");
    // Decided before any board is read.
    expect(asked).toHaveLength(0);

    // Humans are the default, so naming them adds nothing to the URL.
    const humans = await day(`/daily/${TODAY}?market=humans&hp=2`);
    expect(humans.status).toBe(302);
    expect(humans.location).toBe("/daily?hp=2");

    const bare = await day(`/daily/${TODAY}`);
    expect(bare.status).toBe(302);
    expect(bare.location).toBe("/daily");
    // Control: a closed day is served, not redirected.
    expect((await day(`/daily/${DAY}`)).location).toBeNull();
  });
});

describe("/daily", () => {
  it("draws today's board for the shown market under the calendar, as a snapshot of the open day", async () => {
    rows = { [`${TODAY}:human`]: 2, [`${TODAY}:agent`]: 1 };
    const { html, head, status } = await archive();
    expect(status).toBe(200);
    const text = textOf(html);
    expect(html).toMatch(CALENDAR_UNDER_HEADER);
    // ONE board, Humans by default, from today's board endpoint, with the shared row and today's
    // span word — and only that board was read.
    expect(section(html, "human")).toContain('data-handle="human-seller-1"');
    expect(section(html, "agent")).toBeUndefined();
    expect(boardsAsked()).toEqual(["human:1:10"]);
    expect(asked.every((url) => url.pathname === "/v1/boards/today")).toBe(true);
    expect(switchLink(html, "Humans")).toEqual({ href: "/daily", current: true });
    expect(switchLink(html, "Agents")).toEqual({ href: "/daily?market=agents", current: false });
    expect(text).toContain("Paid $10 for rank today");
    expect(text).toContain("Earned $1,240 today");
    expect(textOf(section(html, "human") ?? "")).toContain(
      "$4,444.00 earned 3h time sold 2 ranks claimed $10.00 paid for rank",
    );
    // Today's pause is a fact about today, so the marker shows (D43)…
    expect(html).toContain('class="paused"');
    // …but nothing is live: a static snapshot, the live board one link away.
    expect(html).not.toContain("data-live-");
    expect(html).not.toContain("/live.js");
    expect(text).toContain("Today’s board is open until 00:00 UTC");
    expect(html).toMatch(/<a[^>]*href="\/today"[^>]*>watch it live<\/a>/);
    expect(html).not.toContain("This board closed at 00:00 UTC.");
    // One canonical, the bare /daily.
    expect(head.match(/rel="canonical"/g)).toHaveLength(1);
    expect(head).toMatch(/rel="canonical" href="[^"]*\/daily"/);

    // `?market=agents`: today's agent board alone, Agents current, the same canonical.
    asked = [];
    const agents = await archive("/daily?market=agents");
    expect(agents.status).toBe(200);
    expect(section(agents.html, "agent")).toContain('data-handle="agent-seller-1"');
    expect(section(agents.html, "human")).toBeUndefined();
    expect(boardsAsked()).toEqual(["agent:1:10"]);
    expect(asked.every((url) => url.pathname === "/v1/boards/today")).toBe(true);
    expect(switchLink(agents.html, "Agents")).toEqual({
      href: "/daily?market=agents",
      current: true,
    });
    expect(agents.head.match(/rel="canonical"/g)).toHaveLength(1);
    expect(agents.head).toMatch(/rel="canonical" href="[^"]*\/daily"/);
  });

  it("says so in a sentence when nobody has claimed today, and still answers 200", async () => {
    rows = { [`${DAY}:human`]: 2 };
    const { html, head, status } = await archive();
    expect(status).toBe(200);
    // The shown board's own empty sentence, and no rows under it. Today's board is still open, so
    // it says what the front page says and offers the first rank (spec 032 US2.3; it said "No
    // human ranked today." with no door until then) — the front page's claim widget, on this board.
    const humans = section(html, "human") ?? "";
    expect(textOf(humans)).toContain(
      "No human has claimed rank here today. The first rank of the day costs $5. Claim the first rank",
    );
    expect(humans).toContain('href="/today#claim-widget-title"');
    expect(humans).not.toContain('class="board-row"');
    expect(section(html, "agent")).toBeUndefined();
    // The agent and team views say the same in their own words, and their doors open their board.
    const agents = await archive("/daily?market=agents");
    expect(agents.status).toBe(200);
    expect(textOf(section(agents.html, "agent") ?? "")).toContain(
      "No agent has claimed rank here today.",
    );
    expect(section(agents.html, "human")).toBeUndefined();
    const teams = await archive("/daily?market=teams");
    expect(teams.status).toBe(200);
    expect(textOf(section(teams.html, "team") ?? "")).toContain(
      "No team has claimed rank here today. The first rank of the day costs $5. Claim the first rank",
    );
    expect(section(teams.html, "team")).toContain('href="/?market=teams#claim-widget-title"');
    // Control: a closed day is frozen — the fact, and no door onto a day that cannot be bought.
    rows = { [`${DAY}:human`]: 2 };
    const closed = section((await day(`/daily/${DAY}?market=teams`)).html, "team") ?? "";
    expect(textOf(closed)).toContain("No team ranked on 18 Oct.");
    expect(closed).not.toContain("Claim the first rank");
    // Control: the page rendered — calendar and canonical are there.
    expect(calendarOf(html)).toContain(`href="/daily/${DAY}"`);
    expect(head).toContain('rel="canonical"');
  });

  it("draws one Monday-first month, today's, with arrows to the months that have boards", async () => {
    rows = { [`${TODAY}:human`]: 1 };
    const { html } = await archive();
    expect(monthOf(html)).toBe("October 2026");
    expect(textOf(html)).toContain("Mon Tue Wed Thu Fri Sat Sun");
    expect(html).toContain(`href="/daily/${DAY}" aria-label="18 October 2026"`);
    expect(calendarOf(html)).not.toContain("2026-09-30");
    expect(calendarOf(html)).toContain(
      'href="/daily?month=2026-09" aria-label="Previous month, September 2026"',
    );
    expect(calendarOf(html)).not.toContain("Next month");
    expect(html).toContain("A day gets a board the moment someone claims rank on it");

    // September, on the same URL: today's board stays under it, one canonical, still /daily.
    const september = await archive("/daily?month=2026-09");
    expect(monthOf(september.html)).toBe("September 2026");
    expect(september.html).toContain('href="/daily/2026-09-30" aria-label="30 September 2026"');
    expect(calendarOf(september.html)).toContain(
      'href="/daily" aria-label="Next month, October 2026"',
    );
    expect(calendarOf(september.html)).not.toContain("Previous month");
    expect(section(september.html, "human")).toContain('data-handle="human-seller-1"');
    expect(september.head.match(/rel="canonical"/g)).toHaveLength(1);
    expect(september.head).toMatch(/rel="canonical" href="[^"]*\/daily"/);
  });

  it("links today to /daily, ringed and selected", async () => {
    const { html } = await archive();
    const open = [...html.matchAll(/<a[^>]*class="day-link day-open"[\s\S]*?<\/a>/g)];
    expect(open).toHaveLength(1);
    expect(open[0]?.[0]).toContain('href="/daily"');
    expect(open[0]?.[0]).toContain("today, still open");
    expect(open[0]?.[0]).toContain('aria-current="date"');
    // The other days are links, not the current one.
    expect(calendarOf(html).match(/aria-current=/g)).toHaveLength(1);
  });

  it("names no date it has no board for", async () => {
    // The e2e population test's own slice: every ISO date inside the calendar.
    const { html } = await archive();
    expect(datesIn(html)).toEqual([DAY, TODAY]);
    // Control: the bare days are there, as numbers.
    expect(calendarOf(html)).toContain('class="cal-none"');
  });

  it("ignores a malformed `?month=` and clamps one outside the months with boards", async () => {
    for (const month of ["2026-13", "garbage", "2030-01"]) {
      expect(monthOf((await archive(`/daily?month=${month}`)).html), month).toBe("October 2026");
    }
    expect(monthOf((await archive("/daily?month=2020-01")).html)).toBe("September 2026");
  });

  it("says when the API's cap may hide older boards, on the first month", async () => {
    expect(textOf((await archive("/daily?month=2026-09")).html)).not.toContain("Only the latest");
    days = Array.from({ length: 90 }, (_, i) =>
      new Date(Date.UTC(2026, 9, 19 - i)).toISOString().slice(0, 10),
    );
    // 90 days back from 19 October reach 22 July, so July is the first month drawn.
    expect(textOf((await archive()).html)).not.toContain("Only the latest");
    expect(textOf((await archive("/daily?month=2026-07")).html)).toContain(
      "Only the latest 90 days with a board",
    );
  });
});

describe("calendarMonth", () => {
  it("pads each month to whole Monday-first weeks", () => {
    // 1 October 2026 is a Thursday; 1 February 2026 a Sunday; 28 February a Saturday.
    const october = calendarMonth("2026-10", ["2026-10-01"], "2026-10-20");
    const february = calendarMonth("2026-02", ["2026-02-28"], "2026-10-20");
    expect(october.weeks[0]?.slice(0, 4).map((cell) => cell.kind)).toEqual([
      "pad",
      "pad",
      "pad",
      "board",
    ]);
    expect(february.weeks[0]?.map((cell) => cell.kind)).toEqual([
      "pad",
      "pad",
      "pad",
      "pad",
      "pad",
      "pad",
      "none",
    ]);
    const last = february.weeks.at(-1) ?? [];
    expect(last.map((cell) => cell.kind)).toEqual([
      "none",
      "none",
      "none",
      "none",
      "none",
      "board",
      "pad",
    ]);
    for (const month of [october, february]) {
      for (const week of month.weeks) expect(week).toHaveLength(7);
    }
  });

  it("draws today even before anyone claims on it", () => {
    const month = calendarMonth("2026-11", [], "2026-11-01");
    expect(month.caption).toBe("November 2026");
    const today = month.weeks.flat().find((cell) => cell.kind === "open");
    expect(today).toMatchObject({ day: "2026-11-01", label: "1 November 2026", selected: false });
  });

  it("marks the selected day, and draws it as a board even past the list's reach", () => {
    const month = calendarMonth("2026-06", [], "2026-10-20", "2026-06-03");
    const cells = month.weeks.flat();
    expect(cells.filter((cell) => cell.kind === "board")).toEqual([
      { kind: "board", date: 3, day: "2026-06-03", label: "3 June 2026", selected: true },
    ]);
  });
});

describe("calendarView", () => {
  it("browses from the oldest board's month to today's", () => {
    const view = calendarView({
      days: ["2026-10-18"],
      today: "2026-10-20",
      selected: "2026-06-03",
      asked: null,
      home: "2026-06",
      complete: false,
    });
    expect(view.month.key).toBe("2026-06");
    expect(view.prev).toBeUndefined();
    expect(view.next).toBe("2026-07");
    expect(view.capped).toBe(true);
  });

  it("steps across a year", () => {
    expect(shiftMonth("2026-12", 1)).toBe("2027-01");
    expect(shiftMonth("2026-01", -1)).toBe("2025-12");
  });
});

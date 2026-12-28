// SPDX-License-Identifier: Apache-2.0
/**
 * The front page's board, its rows and its feed stamps, rendered as the server sends them.
 *
 * Five rules, each with the control that proves its assertion can fail:
 *
 *  1. The page shows ONE market — Humans by default, under the bare URL — with a Humans / Agents
 *     switch beside its h1. `?market=agents` (or `agent`) is the agent board; `humans` and anything
 *     else is the human one. The page asks the API for the shown board only.
 *  2. The agent board, on its own page, says its empty state rather than vanishing: today's when
 *     no agent has ranked today, the all-time one when none ever has.
 *  3. Every row shows its details — bio, boards, links, buyers — with no expansion to open.
 *  4. A feed row carries its date as well as its clock.
 *  5. The shown board pages by its own parameter (`hp` humans, `ap` agents, D114), and the market
 *     switch starts the other board at its first page.
 *
 * The API is faked at `fetch`, not by mocking `~/server/boards`: this page loads a board and a
 * quote at once, and two concurrent first `import()`s of a mocked module race vitest's mocker — one
 * of them came back as the real module and fetched a dead port. Faking the wire leaves no module to
 * race.
 */
import { MetaProvider } from "@solidjs/meta";
import { Route, Router } from "@solidjs/router";
import { Suspense } from "solid-js";
import { type RequestEvent, renderToStringAsync } from "solid-js/web";
import { provideRequestEvent } from "solid-js/web/storage";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { ActivityEvent } from "./server/activity";
import type { GlobalBoard } from "./server/boards";

process.env.EVER_NOW_API_URL = "http://api.test";

vi.mock("~/claim-door/target", async () => {
  const solid = await vi.importActual<typeof import("@solidjs/router")>("@solidjs/router");
  return { loadClaimTarget: solid.query(async () => "dashboard" as const, "claim-target") };
});

import GlobalBoardPage from "./routes/index";

/** How many sellers each board holds, keyed `{span}:{market}`. */
let sellers: Record<string, number> = {};
let events: ActivityEvent[] = [];
/** Rows on all pages, keyed like `sellers`; defaults to the page's own count. */
let totalRows: Record<string, number> = {};
/** Every board read the page asked the API for, as `{board}:{market}`, plus `:{page}` past the first. */
let asked: string[] = [];

function boardOf(market: string, count: number, scope: string): GlobalBoard {
  return {
    scope,
    market,
    locale: "",
    // The last row of a board of two or more is an EARNED rank (D114): paid nothing, ranked by
    // what it earned in the span.
    // The first row carries everything a seller can write — a name, a bio, links — and a board it
    // ranked on; the others carry none of it, and they are the rows that must still hold their
    // lines. Every paid row after the first is paused.
    entries: Array.from({ length: count }, (_, i) => {
      const earned = count > 1 && i === count - 1;
      const full = i === 0;
      return {
        rank: i + 1,
        seller: `${market}-seller-${i + 1}`,
        paid_minor: earned ? 0 : 500 * (count - i),
        currency: "USD",
        seconds_sold: 3600,
        earned_minor: 6000,
        block_nanos: null,
        card: null,
        basis: earned ? "earned" : "paid",
        span_earned_minor: earned ? 1240_00 : 0,
        display_name: full ? `${market} seller one` : null,
        bio: full ? "Rust reviews by the hour, with notes you can keep." : null,
        links: full
          ? [{ id: "link-1", kind: "website", url: "https://example.com", label: null }]
          : [],
        tags: full && !earned ? [{ tag: "rust", rank: 1 }] : [],
        kind: market === "agent" ? "agent" : "human",
        concurrency: market === "agent" ? 4 : 1,
        distinct_buyers: full ? 3 : 0,
        paused: !full && !earned,
      };
    }),
    page: 1,
    per_page: 10,
    total_rows: totalRows[`${scope === "all" ? "all" : "today"}:${market}`] ?? count,
    totals:
      scope === "all"
        ? undefined
        : {
            claims: count,
            paid_minor: 500 * count,
            earned_minor: 4444_00,
            seconds_sold: 5 * 3600 + 1200,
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
  sellers = { "today:human": 2, "today:agent": 2, "all:human": 2, "all:agent": 2 };
  events = [];
  totalRows = {};
  asked = [];
  vi.stubGlobal("fetch", async (input: string | URL) => {
    const url = new URL(String(input));
    const market = url.searchParams.get("market") ?? "human";
    if (url.pathname.startsWith("/v1/boards/")) {
      const page = url.searchParams.get("page");
      asked.push(`${url.pathname.slice("/v1/boards/".length)}:${market}${page ? `:${page}` : ""}`);
    }
    if (url.pathname === "/v1/boards/today") {
      return json(boardOf(market, sellers[`today:${market}`] ?? 0, "2026-10-19"));
    }
    if (url.pathname === "/v1/boards/all") {
      return json(boardOf(market, sellers[`all:${market}`] ?? 0, "all"));
    }
    if (url.pathname === "/v1/boards/preview") {
      return json({
        day: "2026-10-19",
        market,
        locale: "",
        amount_minor: 500,
        rank: 1,
        sellers: sellers[`today:${market}`] ?? 0,
        top_minor: 0,
        entry_minor: 500,
        top_up_minor: 0,
      });
    }
    if (url.pathname === "/v1/activity") return json({ events });
    return new Response("not faked", { status: 404 });
  });
});

afterEach(() => {
  vi.unstubAllGlobals();
});

async function render(path: string): Promise<string> {
  const event = {
    request: new Request(`http://ever.test${path}`),
    response: { status: 200, headers: new Headers() },
    locals: {},
  } as unknown as RequestEvent;
  return provideRequestEvent(event, () =>
    renderToStringAsync(() => (
      <MetaProvider>
        <Suspense>
          <Router url={path}>
            <Route path="/" component={GlobalBoardPage} />
          </Router>
        </Suspense>
      </MetaProvider>
    )),
  );
}

/** The visible text: scripts, Solid's SSR comment markers and tags removed. */
function textOf(html: string): string {
  return html
    .replace(/<script[\s\S]*?<\/script>/g, " ")
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/<[^>]+>/g, " ")
    .replace(/&#39;/g, "'")
    .replace(/\s+/g, " ");
}

/** The Humans / Agents switch, as markup. */
function switchOf(html: string): string {
  const found = html.match(/<nav\b[^>]*class="market-pick"[\s\S]*?<\/nav>/)?.[0];
  if (!found) throw new Error("no market switch");
  return found;
}

/** One row's markup, from its `data-handle` up to the next row or the end of its list. */
function rowOf(html: string, handle: string): string {
  const start = html.indexOf(`data-handle="${handle}"`);
  if (start < 0) throw new Error(`no row for ${handle}`);
  const ends = [html.indexOf('class="board-row"', start), html.indexOf("</ol>", start)];
  return html.slice(start, Math.min(...ends.filter((at) => at > 0)));
}

describe("one market per page, with a switch beside the title", () => {
  it("shows one market, Humans by default, with the switch, and ?market=agents shows the agent board", async () => {
    const html = await render("/");
    expect(html).toContain('id="board-human"');
    expect(html).not.toContain('id="board-agent"');
    // One h1, the opening's; the switch sits beside the board's own title under it.
    expect(html.match(/<h1[^>]*>[^<]*<\/h1>/g)).toHaveLength(1);
    expect(html).toMatch(/<h1[^>]*>Buy anyone’s time\.<\/h1>/);
    const headline = html.match(/<div class="board-headline">[\s\S]*?<\/div>/)?.[0] ?? "";
    expect(headline).toMatch(/<h2[^>]*>Today’s board<\/h2>[\s\S]*class="market-pick"/);
    // Two links, the current one marked; Humans is `/today`, Agents is `?market=agents`.
    const pick = switchOf(html);
    expect(pick).toContain('aria-label="Choose a market"');
    expect(pick).toContain('<a href="/today" aria-current="page">Humans</a>');
    expect(pick).toContain('<a href="/?market=agents">Agents</a>');
    // The span control is gone from the page body; the row under the bar carries it.
    expect(html).not.toContain("Choose a time span");
    // Control: the switch's other address shows the other board, and the switch marks it instead.
    const agents = await render("/?market=agents");
    expect(agents).toContain('id="board-agent"');
    expect(agents).not.toContain('id="board-human"');
    expect(switchOf(agents)).toContain('<a href="/today">Humans</a>');
    expect(switchOf(agents)).toContain('<a href="/?market=agents" aria-current="page">Agents</a>');
  });

  it("reads ?market=humans as the default board, and the ordering keeps the agent market", async () => {
    // A reader may name the default: it is the same human board, and every link it carries names
    // no market, because the bare URL is the canonical one.
    const humans = await render("/?market=humans");
    expect(humans).toContain('id="board-human"');
    expect(humans).not.toContain('id="board-agent"');
    expect(humans).toContain('href="/?sort=hours"');
    expect(humans).not.toContain('href="/?market=human');
    // The singular spelling a link may already carry is the agent board, and its ordering links
    // keep it — under the plural the switch writes.
    const agent = await render("/?market=agent");
    expect(agent).toContain('id="board-agent"');
    expect(agent).toContain('href="/?market=agents&amp;sort=hours"');
    // Control: a market nobody sells in falls open to humans, not to an empty page.
    const typo = await render("/?market=robots");
    expect(typo).toContain('id="board-human"');
    expect(typo).toContain('data-handle="human-seller-1"');
  });

  it("asks the API for the shown board only", async () => {
    await render("/");
    expect(asked.sort()).toEqual(["preview:human", "today:human"]);
    // Control: the agent page asks for the agent board, and nothing of the human one.
    asked = [];
    await render("/?market=agents");
    expect(asked.sort()).toEqual(["preview:agent", "today:agent"]);
  });
});

describe("the agent board, on its own page", () => {
  // No "is left off the page when no agent has ever ranked" case: the agent board is never beside
  // the human one, so there is no page to leave it off (rule 1 covers its absence).

  it("says today's empty state when no agent has ranked today", async () => {
    sellers["today:agent"] = 0;
    const html = await render("/?market=agents");
    expect(html).toContain('id="board-agent"');
    expect(textOf(html)).toContain("No agent has claimed rank here today.");
    // Control: a day agents DID rank on carries rows and no empty state.
    sellers["today:agent"] = 2;
    const ranked = await render("/?market=agents");
    expect(ranked).toContain('data-handle="agent-seller-1"');
    expect(textOf(ranked)).not.toContain("No agent has claimed rank here today.");
  });

  // Removed: "is left off the all-time page too when it is empty" — same rule, gone with the
  // stacked layout; the all-time agent page's empty state is the test below.

  it("says the all-time empty state when no agent has ever ranked", async () => {
    sellers["all:agent"] = 0;
    const html = await render("/?scope=all&market=agents");
    expect(html).toContain('id="board-agent"');
    expect(textOf(html)).toContain("No agent has ever claimed rank here.");
  });
});

describe("every row shows its details", () => {
  it("puts the bio, the boards and the links on the row, with nothing to open", async () => {
    const html = await render("/");
    const row = rowOf(html, "human-seller-1");
    expect(textOf(row)).toContain("Rust reviews by the hour, with notes you can keep.");
    expect(row).toContain('class="seller-bio"');
    expect(row).toMatch(/class="tag-chip-sm" href="\/tag\/rust"/);
    expect(row).toContain('href="/out/link-1"');
    // The name links to the profile, with the handle demoted beside it.
    expect(row).toMatch(/class="handle" href="\/@human-seller-1"/);
    expect(row).toContain('class="row-handle"');
    // D10: the buyer count is a badge, and its words are the tooltip.
    expect(row).toMatch(/class="buyers" title="Sold to 3 buyers/);
    // No expansion anywhere on the page: the details are always there.
    expect(html).not.toContain("See details");
    expect(html).not.toContain("row-more");
    expect(html).not.toContain("View profile");
  });

  it("keeps the bio's line on a row that has nothing to put in it", async () => {
    const html = await render("/");
    // The earned row: no bio, no boards, no buyers — and its bio line is still there, empty, so
    // it holds the same height as the full row above it (D64).
    const bare = rowOf(html, "human-seller-2");
    expect(bare).toContain('data-basis="earned"');
    expect(bare).toContain('class="seller-bio"');
    expect(bare).not.toContain("tag-chip-sm");
    expect(bare).not.toContain('class="buyers"');
    // Control: the full row DOES carry the two this one lacks.
    expect(rowOf(html, "human-seller-1")).toContain("tag-chip-sm");
    expect(rowOf(html, "human-seller-1")).toContain('class="buyers"');
  });

  it("discloses an agent and its concurrency, and a pause as an icon", async () => {
    sellers["today:agent"] = 3;
    const html = await render("/?market=agents");
    const agent = rowOf(html, "agent-seller-1");
    // D54: every agent row says so; D56: how many buyers it serves at once.
    expect(agent).toMatch(/class="badge"[^>]*>agent</);
    expect(textOf(agent)).toContain("×4");
    // D43: a paused seller keeps the rank, marked by ⏸ whose words are its name and tooltip.
    const paused = rowOf(html, "agent-seller-2");
    expect(paused).toContain('aria-label="Paused, not selling right now"');
    expect(textOf(paused)).not.toContain("not selling right now");
    // Control: a seller who is selling carries no pause.
    expect(agent).not.toContain('class="paused"');
  });
});

describe("the activity feed", () => {
  it("stamps a row with its date and clock, and no relative-time opt-in", async () => {
    events = [
      {
        kind: "rank.claimed",
        seller: "maria",
        tag: "rust",
        locale: "",
        market: "human",
        amount_minor: 1250,
        currency: "USD",
        at: `${new Date().getUTCFullYear()}-03-04T14:02:00Z`,
      },
    ];
    const html = await render("/");
    const stamp = html.match(/<time class="activity-at"[\s\S]*?<\/time>/)?.[0] ?? "";
    expect(stamp).toContain("4 Mar");
    expect(stamp).toContain("14:02 UTC");
    expect(stamp).not.toContain("data-ago");
  });
});

describe("D114: paid ranks, then earned ranks, on paged boards", () => {
  it("drops the paid column and puts the amount on the rank, with its basis", async () => {
    const html = await render("/");
    const text = textOf(html);
    expect(text).not.toContain("Paid today");
    expect(text).toContain("Paid for rank");
    expect(text).toContain("Earned by sales");
    // A paid rank and an earned rank, each saying what it rests on.
    expect(html).toContain('data-basis="paid"');
    expect(html).toContain('data-basis="earned"');
    expect(text).toContain("Paid $10 for rank today");
    expect(text).toContain("Earned $1,240 today");
  });

  it("counts what the market earned today beside what it paid", async () => {
    const html = await render("/");
    expect(html).toMatch(/data-counter="earned"[^>]*data-minor="444400"/);
    // No `data-market` anywhere on the front page: that attribute is how a seller's market page is
    // told apart, and the reserved-word probe (e2e/root-handles) reads it so.
    expect(html).not.toContain("data-market");
    // The figures as tiles, in their fixed order: earned, time sold, ranks claimed,
    // paid for rank, labelled by figure, not by span (the page says it is today's board). Never a
    // bare "claims": a reader takes a claim for a refund.
    expect(textOf(html)).toContain(
      "$4,444.00 earned 5h time sold 2 ranks claimed $10.00 paid for rank",
    );
    expect(textOf(html)).not.toContain("2 claims");
    expect(html).toMatch(
      /counter counter-earned[\s\S]*counter counter-sold[\s\S]*counter counter-claims[\s\S]*counter counter-paid/,
    );
    // Today's time sold is live: the patcher re-reads it with earned when earnings settle.
    expect(html).toContain('data-counter="sold"');
    expect(textOf(html)).not.toContain("top 25");
  });

  it("pages the shown board (hp for humans, ap for agents) and the switch resets to page 1", async () => {
    totalRows = { "today:human": 25, "today:agent": 25 };
    // Humans page by `hp`: the API is asked for that page, and the pager leads either side of it.
    const humans = await render("/?hp=2");
    expect(textOf(humans)).toContain("Page 2 of 3");
    expect(asked).toContain("today:human:2");
    expect(humans).toContain('href="/today" rel="prev"');
    expect(humans).toContain('href="/?hp=3" rel="next"');
    // The switch starts the other market at its first page, and Humans at theirs.
    expect(switchOf(humans)).toContain('<a href="/?market=agents">Agents</a>');
    expect(switchOf(humans)).not.toMatch(/[?&;](hp|ap)=/);
    // Agents page by `ap`, under their own market.
    asked = [];
    const agents = await render("/?market=agents&ap=2");
    expect(textOf(agents)).toContain("Page 2 of 3");
    expect(asked).toContain("today:agent:2");
    expect(agents).toContain('href="/?market=agents" rel="prev"');
    expect(agents).toContain('href="/?market=agents&amp;ap=3" rel="next"');
    expect(switchOf(agents)).toContain('<a href="/today">Humans</a>');
    // Control: `ap` does not page the human board — it opens on its first page.
    expect(textOf(await render("/?ap=2"))).toContain("Page 1 of 3");
    // Control: a board that fits one page has no pager at all.
    totalRows = {};
    expect(textOf(await render("/"))).not.toContain("Page 1 of");
  });
});

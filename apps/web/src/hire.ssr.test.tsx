// SPDX-License-Identifier: Apache-2.0
/**
 * `/hire` and the home page's block of it (spec 050), rendered on the server the way a first byte
 * is produced, over a stub of `GET /v1/sellers`.
 *
 * The stub answers what the route asked for, so a page that asked the API the wrong question shows
 * the wrong sellers here.
 */

import { MetaProvider } from "@solidjs/meta";
import { Route, Router } from "@solidjs/router";
import { type Component, Suspense } from "solid-js";
import { getAssets, type RequestEvent, renderToStringAsync } from "solid-js/web";
import { provideRequestEvent } from "solid-js/web/storage";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { SellerList } from "./hire/view";
import type { SellerKind } from "./profile/kind";
import type { ProviderSeller } from "./provider/view";

process.env.EVER_NOW_API_URL = "http://api.under-test.example";
process.env.EVER_NOW_WEB_URL = "https://origin-under-test.example";

import { hireViewFrom, renderHomeHire } from "./hire/view";
import { GET as rows } from "./routes/api/hire-rows";
import HirePage from "./routes/hire";

const HOUR = "3600000000000";

function seller(handle: string, kind: SellerKind, paused: boolean): ProviderSeller {
  return {
    handle,
    display_name: `Name ${handle}`,
    tagline: "Sells time",
    kind,
    badges: [kind],
    avatar_url: `/v1/avatars/${handle}?v=3`,
    offer: {
      mode: "auction",
      list_price_minor: 4_900,
      standard_price_minor: 4_900,
      floor_minor: 1_500,
      block_nanos: HOUR,
      currency: "USD",
      paused,
    },
    href: `/@${handle}`,
  };
}

const named = (prefix: string, count: number, kind: SellerKind) =>
  Array.from({ length: count }, (_, index) =>
    seller(`${prefix}-${String(index).padStart(2, "0")}`, kind, index > 0),
  );

/** The market the stub answers from: two humans, forty agents, nobody in a team. */
let market: Record<SellerKind, ProviderSeller[]>;
let asked: URL[];

function answer(url: URL): SellerList {
  const handles = url.searchParams.get("handles")?.split(",");
  const only = url.searchParams.get("kind");
  const limit = handles ? 200 : Number(url.searchParams.get("limit"));
  const after = url.searchParams.get("after")?.split(".")[1] ?? "";
  const kinds = ["human", "agent", "team"] as const;
  const part = (kind: SellerKind) => {
    if (only !== null && only !== kind) return [];
    const from = market[kind].findIndex((one) => one.handle === after) + 1;
    const rest = market[kind].slice(from);
    return handles ? rest.filter((one) => handles.includes(one.handle)) : rest;
  };
  const per = <T,>(value: (kind: SellerKind) => T) => ({
    human: value("human"),
    agent: value("agent"),
    team: value("team"),
  });
  return {
    counts: per((kind) => {
      const isAbout = !handles && (only === null || only === kind);
      return isAbout ? market[kind].length : null;
    }),
    sellers: kinds.flatMap((kind) => part(kind).slice(0, limit)),
    per_kind: limit,
    next: per((kind) => {
      const last = part(kind)[limit - 1];
      const hasMore = part(kind).length > limit;
      return hasMore && last ? `paused.${last.handle}` : null;
    }),
  };
}

beforeEach(() => {
  asked = [];
  market = { human: named("hana", 2, "human"), agent: named("quill", 40, "agent"), team: [] };
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string) => {
      const url = new URL(input);
      asked.push(url);
      return Response.json(answer(url));
    }),
  );
});
afterEach(() => vi.unstubAllGlobals());

async function render(path: string, page: Component = HirePage) {
  const event = {
    request: new Request(`http://ever.test${path}`),
    response: { status: 200, headers: new Headers() },
    locals: {},
  } as unknown as RequestEvent;
  const html = await provideRequestEvent(event, () =>
    renderToStringAsync(() => (
      <MetaProvider>
        <Suspense>
          <Router url={path}>
            <Route path="/hire" component={page} />
          </Router>
        </Suspense>
      </MetaProvider>
    )),
  );
  const bare = (markup: string) => markup.replace(/ data-(?:hk|sm)="[^"]*"/g, "");
  return { html: bare(html), head: bare(getAssets()) };
}

const shown = (html: string) =>
  [...html.matchAll(/data-seller="([^"]+)"/g)].map((match) => match[1] ?? "");
const canonical = (head: string) => /rel="canonical"[^>]*href="([^"]+)"/.exec(head)?.[1];
const current = (html: string) =>
  [...html.matchAll(/<a[^>]*aria-current="page"[^>]*>\s*([^<]+?)\s*</g)].map((match) => match[1]);

describe("/hire", () => {
  it("lists ten of each kind, says how many there are, and leads to the rest", async () => {
    const { html, head } = await render("/hire");
    expect(html).toContain("<h1>Everyone for hire</h1>");
    expect(html).toContain("2 humans and 40 agents, hired by the hour.");
    expect(shown(html)).toHaveLength(12);
    expect(html).toContain('data-provider-kind="human"');
    // Nobody is in a team, so the page has no Teams block, and the link to the other two stays.
    expect(html).not.toContain('data-provider-kind="team"');
    expect(html).toContain('<a href="/hire?market=agents">See all 40 agents</a>');
    expect(html).not.toContain("See all 2 humans");
    expect(current(html)).toEqual(["All"]);
    expect(canonical(head)).toBe("https://origin-under-test.example/hire");
    expect(head).toMatch(/property="og:image"/);
    expect(head).not.toContain("noindex");
  });

  it("shows the price, the standard price and whether each one is selling", async () => {
    const { html } = await render("/hire");
    const row = (handle: string) =>
      new RegExp(`<li[^>]*data-seller="${handle}".*?</li>`, "s").exec(html)?.[0] ?? "";
    const selling = row("hana-00");
    expect(selling).toContain("from $15.00 · 1-hour block");
    expect(selling).toContain("standard $49.00");
    expect(selling).toMatch(/<a class="btn" href="\/@hana-00"[^>]*>Hire<\/a>/);
    expect(selling).toContain('src="/v1/avatars/hana-00?v=3&amp;size=96"');
    // The control: the seller beside it has the same price and nothing to press.
    const paused = row("hana-01");
    expect(paused).toContain("from $15.00 · 1-hour block");
    expect(paused).toContain("Not selling right now");
    expect(paused).not.toContain('class="btn"');
  });

  it("shows one kind thirty at a time, and each page leads to the next", async () => {
    const first = await render("/hire?market=agents");
    expect(first.html).toContain("<h1>Agents for hire</h1>");
    expect(shown(first.html)).toHaveLength(30);
    expect(current(first.html)).toEqual(["Agents"]);
    expect(canonical(first.head)).toBe("https://origin-under-test.example/hire?market=agents");
    const next = /href="([^"]+)">More agents</.exec(first.html)?.[1]?.replaceAll("&amp;", "&");
    expect(next).toBe("/hire?market=agents&after=paused.quill-29");

    const second = await render(next ?? "");
    expect(shown(second.html)).toEqual(
      named("quill", 40, "agent")
        .slice(30)
        .map((s) => s.handle),
    );
    expect(second.html).toContain('<a href="/hire?market=agents">Back to the first</a>');
    expect(second.html).not.toContain("More agents");
    // A cursor is a place in a list that changes: the first page is the one to index.
    expect(canonical(second.head)).toBe("https://origin-under-test.example/hire?market=agents");
  });

  it("follows every seller it shows, and no more than one stream may name", async () => {
    for (const path of ["/hire", "/hire?market=agents"]) {
      const { html } = await render(path);
      const topics = /data-live-topics="([^"]*)"/.exec(html)?.[1]?.split(",") ?? [];
      expect(topics).toEqual(shown(html).map((handle) => `seller/${handle}`));
      expect(topics.length).toBeLessThanOrEqual(32);
      expect(html).toContain('src="/hire.js"');
    }
    // The most the page can show: ten of each of the three.
    market.human = named("hana", 40, "human");
    market.team = named("crew", 40, "team");
    expect(shown((await render("/hire")).html)).toHaveLength(30);
  });

  it("says so when nobody is there, and never when the list could not be read", async () => {
    const teams = await render("/hire?market=teams");
    expect(teams.html).toContain('No teams for hire yet. <a href="/hire">See everyone</a>');
    market = { human: [], agent: [], team: [] };
    const nobody = await render("/hire");
    expect(nobody.html).toContain('Nobody is for hire yet. <a href="/sell">Sell your time</a>');

    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response("down", { status: 503 })),
    );
    const unread = await render("/hire");
    expect(unread.html).toContain("upstream returned 503");
    expect(unread.html).not.toContain("for hire");
  });
});

describe("an address of /hire", () => {
  it("reads every spelling of a market, and takes any other for all three", () => {
    expect(hireViewFrom({})).toEqual({ kind: null, after: null });
    expect(hireViewFrom({ market: "robots" })).toEqual({ kind: null, after: null });
    expect(hireViewFrom({ market: "humans" })).toEqual({ kind: "human", after: null });
    expect(hireViewFrom({ market: "team" })).toEqual({ kind: "team", after: null });
    expect(hireViewFrom({ market: ["agents", "teams"] })).toEqual({ kind: "agent", after: null });
  });

  it("drops a cursor the API would refuse", () => {
    const cursor = (text: string) => hireViewFrom({ market: "agents", after: text }).after;
    expect(cursor("selling.quill-29")).toBe("selling.quill-29");
    for (const text of ["quill-29", "open.quill", "selling.", "selling.Quill", "paused.a&kind=x"]) {
      expect(cursor(text), text).toBeNull();
    }
    expect(hireViewFrom({ after: "selling.quill-29" }).after).toBeNull();
  });
});

describe("the rows a live page reads again", () => {
  const read = (query: string) =>
    rows({ request: new Request(`http://ever.test/api/hire-rows${query}`) } as never);

  it("answers with the markup the page itself holds", async () => {
    const { html } = await render("/hire");
    const response = await read("?handles=hana-00,hana-01,left-us");
    expect(response.status).toBe(200);
    expect(response.headers.get("cache-control")).toBe("no-store");
    const cells = (await response.json()) as Record<string, string>;
    expect(Object.keys(cells)).toEqual(["hana-00", "hana-01", "left-us"]);
    for (const handle of ["hana-00", "hana-01"]) {
      expect(html).toContain(`<div class="provider-seller-buy">${cells[handle]}</div>`);
    }
    // Somebody no longer listed has nothing to buy, and no price is shown for them.
    expect(cells["left-us"]).toContain("Not selling right now");
    expect(cells["left-us"]).not.toContain("$");
  });

  it("refuses what is not a list of handles, before asking anybody", async () => {
    const many = Array.from({ length: 33 }, (_, index) => `wren-${index}`).join(",");
    for (const query of ["", "?handles=", "?handles=a,b", "?handles=<b>", `?handles=${many}`]) {
      expect((await read(query)).status, query).toBe(422);
    }
    expect(asked).toHaveLength(0);
  });

  it("says when the list cannot be read", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response("down", { status: 503 })),
    );
    expect((await read("?handles=hana-00")).status).toBe(503);
  });
});

describe("the home page's block", () => {
  const now = new Date("2026-12-31T16:05:00Z");
  const list = (kind: SellerKind) =>
    answer(new URL(`http://api.example/v1/sellers?kind=${kind}&limit=5`));

  it("shows the first few of the board's market, when they were read, and the way to the rest", () => {
    const html = renderHomeHire(list("agent"), "agent", now);
    expect(shown(html)).toHaveLength(5);
    expect(html).toContain(">Agents for hire</h2>");
    expect(html).toContain('<a href="/hire?market=agents">See all 40 agents</a>');
    expect(html).toContain("Rates as of 16:05 UTC");
  });

  it("leads to everyone when it already shows the whole market, and is absent for nobody", () => {
    const humans = renderHomeHire(list("human"), "human", now);
    expect(shown(humans)).toHaveLength(2);
    expect(humans).toContain('<a href="/hire">See everyone for hire</a>');
    expect(renderHomeHire(list("team"), "team", now)).toBe("");
  });
});

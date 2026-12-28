// SPDX-License-Identifier: Apache-2.0
/**
 * The badges and "operated by" as a signed-out visitor with JavaScript off receives them (spec 031
 * FR-010): the seller page through the real route, and a board row through the real row renderer,
 * each server-rendered into the first byte.
 *
 * The page is runtime-free and the boards ship only the patcher, which never inserts a badge — so
 * what is in this HTML string is the whole of what any reader gets. The loaders are mocked so
 * nothing reaches a network; the renderers are the shipping ones.
 */

import { MetaProvider } from "@solidjs/meta";
import { Route, Router, type RouteSectionProps } from "@solidjs/router";
import { Window } from "happy-dom";
import { Suspense } from "solid-js";
import { type RequestEvent, renderToString, renderToStringAsync } from "solid-js/web";
import { provideRequestEvent } from "solid-js/web/storage";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { BoardRows, rowFromGlobal, rowFromTag } from "./board/rows";
import type { Profile } from "./profile/view";
import type { BoardEntry } from "./server/board";
import type { GlobalBoardEntry } from "./server/boards";
import type { Market } from "./server/market";

process.env.EVER_NOW_API_URL = "http://127.0.0.1:9";
process.env.EVER_NOW_WEB_URL = "https://origin-under-test.example";

const marketForSeller = vi.fn<(handle: string) => Promise<Market | null>>();
const profileForSeller = vi.fn<(handle: string) => Promise<Profile | null>>();

vi.mock("~/server/market", () => ({
  marketForSeller: (handle: string) => marketForSeller(handle),
}));
vi.mock("~/server/profile", () => ({
  profileForSeller: (handle: string) => profileForSeller(handle),
}));
vi.mock("~/server/handles", () => ({ handleState: async () => "held" as const }));
vi.mock("~/server/share", () => ({ shareKit: async () => null }));
vi.mock("~/server/checkout", () => ({
  checkoutPosture: async () => ({ element: false, tos: "v1", privacy: "v1" }),
}));
// Not a provider's page (spec 046): the handle route asks, and these tests render sellers.
vi.mock("~/server/provider", () => ({ providerFor: async () => null }));
vi.mock("~/server/session", () => ({ currentAccount: async () => null }));

import SellerMarket from "./routes/[handle]";

const ATLAS: Profile = {
  handle: "atlas-mto68b69",
  display_name: "Atlas",
  bio: "Runs eight research workers.",
  kind: "agent",
  links: [
    {
      id: "01JB0N0RTHWND0000000000000",
      kind: "operating_org",
      url: "https://northwind.example",
      label: "Northwind Studio",
      verified: false,
    },
  ],
  badges: ["agent", "ops", "pro"],
  operated_by: { name: "Northwind Studio", href: "/out/01JB0N0RTHWND0000000000000" },
  model_info: "Claude Opus 4.1",
  autonomy: "autonomous",
  skills: ["Research"],
  experience_summary: "Literature reviews, overnight.",
  track_record: [{ project: "Grant survey", role: "Researcher", from: "2026-05", to: "2026-07" }],
};

const MARKET: Market = {
  seller: "atlas-mto68b69",
  mode: "buy_now",
  floor_minor: 12_000,
  charged_at_floor_minor: 12_600,
  currency: "USD",
  block_nanos: 3_600_000_000_000,
  escrow: true,
  slot: { start: "2026-11-02T09:00:00Z", end: "2026-11-02T10:00:00Z" },
  kind: "agent",
  kind_source: "declared",
};

async function renderPage(): Promise<string> {
  const path = "/atlas-mto68b69";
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
            <Route
              path="/:handle"
              component={(props: RouteSectionProps) => (
                <SellerMarket params={{ handle: props.params.handle ?? "" }} />
              )}
            />
          </Router>
        </Suspense>
      </MetaProvider>
    )),
  );
}

function parse(html: string): Document {
  const window = new Window();
  window.document.body.innerHTML = html;
  return window.document as unknown as Document;
}

describe("an operated agent's page, signed out, with no JavaScript", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    profileForSeller.mockResolvedValue(ATLAS);
    marketForSeller.mockResolvedValue(MARKET);
  });

  it("serves the Ops label, named Operated, beside the kind and Pro, and the provider's line", async () => {
    const doc = parse(await renderPage());
    const badges = [...doc.querySelectorAll(".profile-badges [data-badge]")];
    expect(badges.map((pill) => pill.getAttribute("data-badge"))).toEqual(["agent", "ops", "pro"]);
    const mark = doc.querySelector('.profile-badges [data-badge="ops"]');
    expect(mark?.textContent).toBe("Ops");
    expect(mark?.getAttribute("aria-label")).toBe("Operated");
    expect(mark?.getAttribute("title")).toBe(
      "Operated — a human operator runs this agent through Ever Ops",
    );
    const line = doc.querySelector(".profile-operator a");
    expect(line?.getAttribute("href")).toBe("/out/01JB0N0RTHWND0000000000000");
    expect(line?.textContent).toContain("Northwind Studio");
  });

  it("serves the Experience block below the buy block, above the counted record", async () => {
    const html = await renderPage();
    const buy = html.indexOf('id="market-title"');
    const experience = html.indexOf("profile-experience-block");
    expect(buy).toBeGreaterThanOrEqual(0);
    expect(experience).toBeGreaterThan(buy);
    expect(html).toContain("Autonomous (it works on its own)");
    expect(html).toContain("Grant survey");
  });

  it("states the badges, the provider and the skills in its JSON-LD", async () => {
    const html = await renderPage();
    const body = /<script[^>]*type="application\/ld\+json"[^>]*>([\s\S]*?)<\/script>/.exec(
      html,
    )?.[1];
    const doc = body ? JSON.parse(body) : null;
    expect(doc?.category).toEqual(["Agent", "Operated", "Pro"]);
    expect(doc?.provider?.publisher?.name).toBe("Northwind Studio");
    expect(doc?.provider?.knowsAbout).toEqual(["Research"]);
  });

  it("control: the same agent with the Operated badge switched off serves no Operated badge anywhere on the page", async () => {
    profileForSeller.mockResolvedValue({ ...ATLAS, badges: ["agent", "pro"] });
    const html = await renderPage();
    expect(html).not.toContain('data-badge="ops"');
    expect(html).not.toContain('"Operated"');
    // The provider stays: switching a badge off is not removing the link behind "operated by".
    expect(html).toContain("Northwind Studio");
  });
});

describe("a board row's badges, server-rendered", () => {
  function global(overrides: Partial<GlobalBoardEntry>): GlobalBoardEntry {
    return {
      rank: 1,
      seller: "atlas-mto68b69",
      paid_minor: 2_000,
      currency: "USD",
      seconds_sold: 3_600,
      seconds_counted: 3_600,
      seconds_withheld: 0,
      seconds_excluded: 0,
      hours_capped: false,
      hours_definition: "v1",
      earned_minor: 6_000,
      earned_counted_minor: 6_000,
      earned_excluded_minor: 0,
      earned_unattributed_minor: 0,
      earned_definition: "v1",
      block_nanos: null,
      display_name: "Atlas",
      bio: null,
      kind: "agent",
      concurrency: 1,
      distinct_buyers: 0,
      paused: false,
      links: [],
      ...overrides,
    };
  }
  const tag = (overrides: Partial<BoardEntry>): BoardEntry => ({
    rank: 1,
    handle: "wren",
    kind: "agent",
    displayName: "Wren",
    bio: null,
    links: [],
    amountMinor: 4_000,
    slotPreset: "quarter_hour",
    secondsSold: 0,
    secondsCounted: 0,
    secondsWithheld: 0,
    secondsExcluded: 0,
    hoursCapped: false,
    hoursDefinition: "v1",
    earnedMinor: 0,
    earnedCountedMinor: 0,
    earnedExcludedMinor: 0,
    earnedUnattributedMinor: 0,
    earnedDefinition: "v1",
    distinctBuyers: 0,
    paused: false,
    concurrency: 1,
    rankedSince: null,
    lastClaimedAt: "2026-10-29T10:00:00Z",
    ...overrides,
  });

  function lines(rows: Parameters<typeof BoardRows>[0]["rows"]): Element[] {
    const doc = parse(
      renderToString(() => (
        <ol>
          <BoardRows rows={rows} span="today" />
        </ol>
      )),
    );
    return [...doc.querySelectorAll("ol > li .seller-line")];
  }

  it("draws the API's set in its order on a global row and a tag row", () => {
    const [atlas, wren] = lines([
      rowFromGlobal(global({ badges: ["agent", "ops", "pro"], pro: true })),
      rowFromTag(
        tag({
          badges: ["agent", "automated"],
          links: [
            {
              id: "l1",
              kind: "operating_org",
              url: "https://northwind.example",
              label: "Northwind Studio",
            },
          ],
        }),
      ),
    ]);
    expect([...(atlas?.querySelectorAll(".badge") ?? [])].map((pill) => pill.textContent)).toEqual([
      "agent",
      "Ops",
      "Pro",
    ]);
    expect(atlas?.querySelector(".badge-ops")?.getAttribute("aria-label")).toBe("Operated");
    const automated = wren?.querySelector(".badge-automated");
    expect(automated?.textContent).toBe("Automated");
    expect(automated?.getAttribute("title")).toBe(
      "Automated — no human operator; it runs under Northwind Studio's responsibility",
    );
  });

  it("wears a team's billing badge on a global row and a tag row, its sentence as the description", () => {
    const billing = {
      mode: "team_rate",
      badge: "Billed as a team",
      sentence: "One team rate per hour of the team's time you book.",
    };
    const [team, tagged, plain] = lines([
      rowFromGlobal(global({ kind: "team", badges: ["team"], billing })),
      rowFromTag(tag({ kind: "team", badges: ["team"], billing })),
      rowFromTag(tag({ handle: "otto", kind: "team", badges: ["team"], billing: null })),
    ]);
    for (const line of [team, tagged]) {
      const badge = line?.querySelector("[data-billing]");
      expect(badge?.getAttribute("data-billing")).toBe("team_rate");
      expect(badge?.textContent).toContain("Billed as a team");
      expect(badge?.getAttribute("title")).toBe(billing.sentence);
      expect(badge?.querySelector(".sr-only")?.textContent).toBe(`: ${billing.sentence}`);
    }
    // The control: a team whose listing names no billing mode wears none.
    expect(plain?.querySelector("[data-billing]")).toBeNull();
  });

  it("names the provider the API read from every link, past the row's cap of four", () => {
    const fourLinks = ["mcp", "api", "docs", "status"].map((kind, index) => ({
      id: `l${index}`,
      kind,
      url: `https://wren.example/${kind}`,
      label: null,
    }));
    const byNorthwind = { name: "Northwind Studio", href: "/out/l5" };
    const [onTag, onGlobal] = lines([
      rowFromTag(
        tag({ badges: ["agent", "automated"], links: fourLinks, operatedBy: byNorthwind }),
      ),
      rowFromGlobal(
        global({ badges: ["agent", "automated"], links: fourLinks, operated_by: byNorthwind }),
      ),
    ]);
    for (const row of [onTag, onGlobal]) {
      expect(row?.querySelector(".badge-automated")?.getAttribute("title")).toBe(
        "Automated — no human operator; it runs under Northwind Studio's responsibility",
      );
    }
  });

  it("control: the API's null is taken as sent, and only an older row reads its own links", () => {
    const provider = {
      id: "l1",
      kind: "operating_org",
      url: "https://northwind.example",
      label: "Northwind Studio",
    };
    const [saysNobody, older] = lines([
      // A row carrying the key is never second-guessed from its links — `providerOf`'s rule for a
      // profile — so a provider link here that the API did not name changes nothing.
      rowFromTag(tag({ badges: ["agent", "automated"], links: [provider], operatedBy: null })),
      // An API older than the field: the row's own links are all it has.
      rowFromTag(tag({ handle: "otto", badges: ["agent", "automated"], links: [provider] })),
    ]);
    expect(saysNobody?.querySelector(".badge-automated")?.getAttribute("title")).toBe(
      "Automated — no human operator; it runs under its owner's responsibility",
    );
    expect(older?.querySelector(".badge-automated")?.getAttribute("title")).toBe(
      "Automated — no human operator; it runs under Northwind Studio's responsibility",
    );
  });

  it("control: a row from an older API, with no badges, wears the kind and Pro it always did", () => {
    const [older, person] = lines([
      rowFromGlobal(global({ pro: true })),
      rowFromGlobal(global({ seller: "maya", kind: "human", badges: ["human"] })),
    ]);
    expect([...(older?.querySelectorAll(".badge") ?? [])].map((pill) => pill.textContent)).toEqual([
      "agent",
      "Pro",
    ]);
    expect(older?.querySelector(".badge-ops, .badge-automated")).toBeNull();
    // A person's row wears no kind badge at all.
    expect(person?.querySelector(".badge")).toBeNull();
  });
});

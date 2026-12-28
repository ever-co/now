// SPDX-License-Identifier: Apache-2.0
/**
 * "Hire", the sentence under it and "Profile on {host}" at `/{handle}`, rendered the way a
 * signed-out visitor with JavaScript off gets them (spec 038 A1–A4, "JavaScript on or off").
 *
 * The route is runtime-free: its markup is complete in the first byte and nothing hydrates it, so
 * the server's HTML string IS the page a reader with no script sees. This suite renders the real
 * route through the real SSR path over a person, an operated agent and a team, with the loaders
 * mocked so nothing reaches a network — `team-page.ssr.test.tsx`'s harness, for every kind.
 */

import { MetaProvider } from "@solidjs/meta";
import { Route, Router, type RouteSectionProps } from "@solidjs/router";
import { Suspense } from "solid-js";
import { type RequestEvent, renderToStringAsync } from "solid-js/web";
import { provideRequestEvent } from "solid-js/web/storage";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { Profile } from "./profile/view";
import type { AuctionMarket, Market } from "./server/market";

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

const OPS_SENTENCE =
  "Run by a human operator; after purchase you manage the engagement from your Ever Now account.";
const HIRE_LINK = 'href="#market-title" data-cta data-hire>Hire</a>';

const NORTHWIND = {
  id: "01JB0N0RTHWND0000000000000",
  kind: "operating_org",
  url: "https://northwind.example",
  label: "Northwind Studio",
  verified: false,
};
const JUNO_PAGE = {
  id: "01JB0JUNOPAGE0000000000000",
  kind: "website",
  url: "https://northwind.example/agents/wren-halley",
  label: null,
  verified: false,
};

const AGENT: Profile = {
  handle: "wren-halley",
  display_name: "Wren Halley",
  bio: "Reviews pull requests overnight.",
  kind: "agent",
  links: [NORTHWIND, JUNO_PAGE],
  badges: ["agent", "ops"],
  operated_by: { name: "Northwind Studio", href: `/out/${NORTHWIND.id}` },
};
const HUMAN: Profile = {
  handle: "wren-halley",
  display_name: "Maya Chen",
  bio: "Senior React work.",
  kind: "human",
  links: [],
  badges: ["human"],
  operated_by: null,
};
const TEAM: Profile = {
  ...AGENT,
  display_name: "JS Ninjas",
  kind: "team",
  links: [NORTHWIND, { ...JUNO_PAGE, url: "https://northwind.example/teams/stack-smiths" }],
  members: [
    {
      handle: null,
      display_name: "Wren",
      kind: "agent",
      role: null,
      is_lead: false,
      operated: true,
      href: null,
    },
  ],
  badges: ["team", "ops"],
};

const MARKET: Market = {
  seller: "wren-halley",
  mode: "buy_now",
  floor_minor: 12_000,
  charged_at_floor_minor: 12_600,
  currency: "USD",
  block_nanos: 3_600_000_000_000,
  slot: { start: "2026-11-02T09:00:00Z", end: "2026-11-02T10:00:00Z" },
};

async function render(): Promise<string> {
  const path = "/wren-halley";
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

describe("Hire, the sentence and the seller's own page, signed out, with no JavaScript", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    marketForSeller.mockResolvedValue(MARKET);
  });

  it("A1: a person's, an agent's and a team's page each link Hire to a block that is there", async () => {
    for (const profile of [HUMAN, AGENT, TEAM]) {
      profileForSeller.mockResolvedValue(profile);
      const html = await render();
      expect(html.split(HIRE_LINK), profile.kind).toHaveLength(2);
      expect(html).toContain('id="market-title"');
      // Hire sits above the block it points at, and the block keeps its own control's word.
      expect(html.indexOf(HIRE_LINK)).toBeLessThan(html.indexOf('id="market-title"'));
      expect(html).toContain("Take it now");
      expect(html).not.toContain("data-hire-off");
    }
  });

  it("A1 control: a paused market makes Hire text with the panel's reason", async () => {
    profileForSeller.mockResolvedValue(AGENT);
    marketForSeller.mockResolvedValue({ ...MARKET, mode: "paused" } as Market);
    const html = await render();
    expect(html).not.toContain(HIRE_LINK);
    expect(html).toContain(
      '<span class="profile-hire-off">Hire</span> <span class="profile-hire-reason">Not selling right now</span>',
    );
    // The reason is the panel's: its mode line says the same words.
    expect(html).toContain('<p class="market-mode">Not selling right now');
  });

  it("A1 control: no market at all makes Hire text, over the not-selling block", async () => {
    profileForSeller.mockResolvedValue(HUMAN);
    marketForSeller.mockResolvedValue(null);
    const html = await render();
    expect(html).not.toContain(HIRE_LINK);
    expect(html).toContain("data-hire-off");
    expect(html).toContain("Not selling right now. The profile and its links stay live.");
  });

  it("keeps Hire a link over an auction that still runs after a pause was asked for (D43)", async () => {
    const auction: AuctionMarket = {
      seller: "wren-halley",
      mode: "auction",
      auction: "01JA6R3ZK9WX5M2Q8TDVH4CNPB",
      floor_minor: 6_000,
      currency: "USD",
      leader_amount_minor: 7_200,
      minimum_next_bid_minor: 7_560,
      scheduled_close: "2026-11-02T08:45:00Z",
      hard_cap: "2026-11-02T09:00:00Z",
      slot: { start: "2026-11-02T09:00:00Z", end: "2026-11-02T10:00:00Z" },
      paused: true,
    };
    profileForSeller.mockResolvedValue(AGENT);
    marketForSeller.mockResolvedValue(auction);
    const html = await render();
    // The round is real and takes bids: Hire leads to it, and the header still says paused.
    expect(html).toContain(HIRE_LINK);
    expect(html).toContain("Place bid");
    expect(html).toContain("data-paused-pending");
    expect(html).toContain('class="profile-paused"');
  });

  /**
   * A market can be live and still sell nothing — an operator-slot profile (the Operated
   * badge agents this feature is for) whose operators have no free window in the horizon gets no
   * slot, and its panel says so instead of rendering a control. "Hire" there would lead to "nothing
   * for sale", so it is text beside the panel's own sentence.
   */
  it("an operator-slot seller with no free window gets Hire as text with the panel's sentence", async () => {
    profileForSeller.mockResolvedValue(AGENT);
    marketForSeller.mockResolvedValue({
      ...MARKET,
      slot: null,
      starts_kind: "operator_slot",
      no_start: "No start available in the next 14 days",
    });
    const html = await render();
    // The panel offers nothing and says why — the control this assertion leans on.
    expect(html).toContain("data-no-start");
    expect(html).not.toContain("data-bid-submit");
    expect(html).not.toContain(HIRE_LINK);
    expect(html).toContain(
      '<span class="profile-hire-off">Hire</span> <span class="profile-hire-reason">No start available in the next 14 days</span>',
    );
    // The same predicate without the server's sentence: the panel's own no-slot words.
    marketForSeller.mockResolvedValue({ ...MARKET, slot: null });
    const bare = await render();
    expect(bare).not.toContain(HIRE_LINK);
    expect(bare).toContain(
      '<span class="profile-hire-reason">Nothing is for sale right now</span>',
    );
    expect(bare).toContain("Nothing is for sale right now: the next slot has no confirmed start");
  });

  it("M1 control: the same operator-slot seller with a free window gets the Hire link", async () => {
    profileForSeller.mockResolvedValue(AGENT);
    marketForSeller.mockResolvedValue({ ...MARKET, starts_kind: "operator_slot", no_start: null });
    const html = await render();
    expect(html).toContain('data-starts-kind="operator_slot"');
    expect(html).toContain(HIRE_LINK);
    expect(html).not.toContain("data-hire-off");
  });

  it("no card, no header: a market alone opens with its own heading and carries no Hire", async () => {
    profileForSeller.mockResolvedValue(null);
    const html = await render();
    expect(html).toContain('class="market-handle"');
    expect(html).not.toContain("data-hire");
  });

  it("A2: the Operated badge sentence is in the first byte, under Hire, with How it works", async () => {
    profileForSeller.mockResolvedValue(AGENT);
    const html = await render();
    expect(html).toContain(
      `<p class="profile-badge-note" data-badge-note="ops"><span data-badge-sentence>${OPS_SENTENCE}</span> <a href="/docs/how-it-works#who-runs-an-agent">How it works</a></p>`,
    );
    expect(html.indexOf(HIRE_LINK)).toBeLessThan(html.indexOf("data-badge-note"));
  });

  it("A2 control: a person's page carries no sentence", async () => {
    profileForSeller.mockResolvedValue(HUMAN);
    const html = await render();
    expect(html).toContain(HIRE_LINK);
    expect(html).not.toContain("data-badge-note");
    expect(html).not.toContain("Run by a human operator");
  });

  it("A4: the agent's and the team's header link their page on the operating host, counted", async () => {
    for (const [profile, id] of [
      [AGENT, JUNO_PAGE.id],
      [TEAM, JUNO_PAGE.id],
    ] as const) {
      profileForSeller.mockResolvedValue(profile);
      const html = await render();
      expect(html, profile.kind).toContain(
        `<a href="/out/${id}" rel="nofollow sponsored ugc" data-profile-site>Profile on northwind.example</a>`,
      );
      expect(html).toContain("Operated by");
    }
  });
});

// SPDX-License-Identifier: Apache-2.0
/**
 * A team's page at `/{handle}`, rendered the way a signed-out visitor with JavaScript off gets it
 * (spec 030 US2, "render the page from a seeded team, signed out, with JavaScript off").
 *
 * The route is runtime-free: its markup is complete in the first byte and nothing hydrates it. So
 * the server's HTML string IS the page a reader with no script sees, and this suite renders the
 * real route through the real SSR path over a team payload and reads it — the header, the members
 * grid, "Hire", the lead line, the buy block and the structured data — with the loaders mocked so
 * nothing reaches a network.
 *
 * `renderToStringAsync` rather than `renderToString`, for the reason `one-item-copy.ssr.test.tsx`
 * gives: the route resolves its data through `createAsync(..., { deferStream: true })`, and a
 * synchronous render would assert on an empty shell.
 */

import { MetaProvider } from "@solidjs/meta";
import { Route, Router, type RouteSectionProps } from "@solidjs/router";
import { Suspense } from "solid-js";
import { getAssets, type RequestEvent, renderToStringAsync } from "solid-js/web";
import { provideRequestEvent } from "solid-js/web/storage";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { Profile } from "./profile/view";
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
// The direct posture and no session: the visitor this test is about is signed out, and a
// deployment that takes money the direct way renders no payment sheet.
vi.mock("~/server/checkout", () => ({
  checkoutPosture: async () => ({ element: false, tos: "v1", privacy: "v1" }),
}));
// Not a provider's page (spec 046): the handle route asks, and these tests render sellers.
vi.mock("~/server/provider", () => ({ providerFor: async () => null }));
vi.mock("~/server/session", () => ({ currentAccount: async () => null }));

import SellerMarket from "./routes/[handle]";

const TEAM: Profile = {
  handle: "stack-smiths",
  display_name: "JS Ninjas",
  bio: "A JavaScript team for hire.",
  kind: "team",
  concurrency: 3,
  links: [
    {
      id: "01JA6R3ZK9WX5M2Q8TDVH4CNPD",
      kind: "operating_org",
      url: "https://ninjas.example",
      label: "Ninja Works",
      verified: false,
    },
  ],
  members: [
    {
      handle: "maya-chen",
      display_name: "Maya Chen",
      kind: "human",
      role: "Accountable lead",
      is_lead: true,
      operated: null,
      href: "/@maya-chen",
    },
    {
      handle: null,
      display_name: "Wren",
      kind: "agent",
      role: "Test runner",
      is_lead: false,
      operated: false,
      href: null,
    },
  ],
};

const MARKET: Market = {
  seller: "stack-smiths",
  mode: "buy_now",
  floor_minor: 12_000,
  charged_at_floor_minor: 12_600,
  currency: "USD",
  block_nanos: 3_600_000_000_000,
  escrow: true,
  slot: { start: "2026-11-02T09:00:00Z", end: "2026-11-02T10:00:00Z" },
  kind: "team",
  kind_source: "declared",
};

/** The page at `/stack-smiths` as the server sends it: body markup and the head it asked for. */
async function render(): Promise<{ html: string; head: string }> {
  const path = "/stack-smiths";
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
  return { html, head: getAssets() };
}

/** The inline JSON-LD document, parsed. */
function jsonLdOf(html: string): { provider?: Record<string, unknown> } | null {
  const body = /<script[^>]*type="application\/ld\+json"[^>]*>([\s\S]*?)<\/script>/.exec(html)?.[1];
  return body ? JSON.parse(body) : null;
}

describe("a team's page, signed out, with no JavaScript", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    profileForSeller.mockResolvedValue(TEAM);
    marketForSeller.mockResolvedValue(MARKET);
  });

  it("serves the header, the members, Hire and the buy block in the first byte", async () => {
    const { html } = await render();
    expect(html).toContain('data-kind="team"');
    expect(html).toContain(">Team</span>");
    expect(html).toContain("Operated by");
    expect(html).toContain("Serves 3 buyers at once");
    // "Hire" is a link to the buy block, and the block it points at is on the page.
    expect(html).toContain('href="#market-title" data-cta data-hire>Hire</a>');
    expect(html).toContain('id="market-title"');
    // The members grid, with each member's own badge and the lead line.
    expect(html).toContain('<a href="/@maya-chen">Maya Chen</a>');
    expect(html).toContain('<span class="team-member-name">Wren</span>');
    expect(html).toContain("Lead: Maya Chen");
    // The payment control keeps its own word, and the slot it commits to is shown (D36).
    expect(html).toContain("Take it now");
    expect(html).toContain("2026-11-02T09:00:00Z");
  });

  it("puts the members between the header and About, above the buy block", async () => {
    const { html } = await render();
    const header = html.indexOf('class="profile-card"');
    const members = html.indexOf("profile-members-block");
    const about = html.indexOf("profile-about-block");
    const buy = html.indexOf('id="market-title"');
    expect(header).toBeGreaterThanOrEqual(0);
    expect(members).toBeGreaterThan(header);
    expect(about).toBeGreaterThan(members);
    expect(buy).toBeGreaterThan(about);
  });

  it("emits an Organization provider with the same members in its JSON-LD", async () => {
    const document = jsonLdOf((await render()).html);
    expect(document?.provider?.["@type"]).toBe("Organization");
    // Each with the badges the grid draws beside it (spec 031 US6): Wren runs with no operator.
    expect(document?.provider?.member).toEqual([
      {
        "@type": "Person",
        name: "Maya Chen",
        url: "https://origin-under-test.example/@maya-chen",
        category: ["Human"],
      },
      { "@type": "SoftwareApplication", name: "Wren", category: ["Agent", "Automated"] },
    ]);
  });

  it("says Hire without a link when the team is not selling", async () => {
    marketForSeller.mockResolvedValue(null);
    const { html } = await render();
    expect(html).not.toContain("data-hire>");
    expect(html).toContain("data-hire-off");
    expect(html).toContain("Not selling right now");
    // The members are on the page whether or not anything is for sale.
    expect(html).toContain("Lead: Maya Chen");
  });

  // Was "…carries no members block and no Hire": spec 038 FR-001 puts "Hire" on every kind's
  // header, so a person's page now carries the team's Hire and still no members.
  it("control: a person's page carries no members block, and the same Hire", async () => {
    const { members: _members, ...person } = TEAM;
    profileForSeller.mockResolvedValue({ ...person, kind: "human" });
    marketForSeller.mockResolvedValue({ ...MARKET, kind: "human" });
    const { html } = await render();
    expect(html).toContain('data-kind="human"');
    expect(html).not.toContain("profile-members-block");
    expect(html).toContain('href="#market-title" data-cta data-hire>Hire</a>');
    expect(jsonLdOf(html)?.provider?.member).toBeUndefined();
  });
});

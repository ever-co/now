// SPDX-License-Identifier: Apache-2.0
/**
 * FR-015 on the web side (spec 031 SC-002): the owner-only facts — the Ever Ops link, the badges
 * the owner switched off, the agent hand-off — reach no public page, even when a payload carries
 * them.
 *
 * The API never sends them on a public read; `crates/api/tests/agent_access.rs` holds that. This is
 * the second wall: a fixture payload that DOES carry them, as a future API bug or an owner payload
 * sent to the wrong reader would, answered by a stubbed `fetch` to the real loader
 * (`~/server/profile`) and rendered through the real seller route — the page and its JSON-LD,
 * server-side, as a signed-out visitor gets them — and through the Markdown twin, the plain-Node
 * twin and the JSON-LD builder. None of their names or values may appear.
 *
 * The page is the surface that needed the loader's wall (`publicCard`): it streams what its loader
 * returned into its own HTML as serialized data, so a key no renderer prints still reached the
 * page source, until the loader dropped it.
 *
 * The control is the half that makes the scan mean something: the SAME scan, over the same
 * renderers, finds a private value the moment it is placed in a field the page does render.
 */

import { MetaProvider } from "@solidjs/meta";
import { Route, Router, type RouteSectionProps } from "@solidjs/router";
import { Suspense } from "solid-js";
import { type RequestEvent, renderToStringAsync } from "solid-js/web";
import { provideRequestEvent } from "solid-js/web/storage";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { profileMarkdown } from "../profile-markdown.mjs";
import { profileJsonLd } from "./profile/jsonld";
import { renderProfileMarkdown } from "./profile/markdown";
import type { Profile } from "./profile/view";
import type { Market } from "./server/market";
import { publicCard } from "./server/profile";

process.env.EVER_NOW_API_URL = "http://127.0.0.1:9";
process.env.EVER_NOW_WEB_URL = "https://origin-under-test.example";

const marketForSeller = vi.fn<(handle: string) => Promise<Market | null>>();

vi.mock("~/server/market", () => ({
  marketForSeller: (handle: string) => marketForSeller(handle),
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

/** The private values, each spelled so it cannot occur in a page by accident. */
const SECRET = {
  instance: "https://m-private-instance.example",
  ref: "0192f0a1-PRIVATE-REF-7d2a",
  providerRef: "0192f0a1-PRIVATE-PROVIDER-9b1e",
  endpoint: "https://secret-endpoint.example/mcp?key=sk-PRIVATE-123",
  docs: "https://private-docs.example/handover",
  notes: "PRIVATE-NOTE: call the on-call phone before the first session",
  heldUrl: "https://held-link-the-screen-refused.example/",
  heldName: "HELD-MEMBER-NAME-the-screen-refused",
} as const;

/** Every name the private facts go by on the wire, in both spellings the app uses. */
const NAMES = [
  "ever_ops_link",
  "everOpsLink",
  "instance_url",
  "provider_ref",
  "badges_hidden",
  "badgesHidden",
  "access_endpoint",
  "accessEndpoint",
  "access_docs_url",
  "accessDocsUrl",
  "access_notes",
  "accessNotes",
] as const;

/** Everything the scan looks for: the names, and every private value. */
const NEEDLES = [...NAMES, ...Object.values(SECRET), "sk-PRIVATE-123", "PRIVATE-NOTE"];

/**
 * An operated agent whose payload carries the owner-only facts beside the public ones. Typed as a
 * public `Profile` only by assertion, because that type has no room for them — which is the point.
 */
const LEAKY = {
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
  autonomy: "supervised",
  skills: ["Research"],
  experience_summary: "Literature reviews, overnight.",
  // 🔒 Owner-only, never on a public read.
  ever_ops_link: {
    instance_url: SECRET.instance,
    kind: "agent",
    ref: SECRET.ref,
    provider_ref: SECRET.providerRef,
  },
  badges_hidden: ["automated"],
  access_endpoint: SECRET.endpoint,
  access_docs_url: SECRET.docs,
  access_notes: SECRET.notes,
} as unknown as Profile;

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

/** The upstream the real loader reads: `profile`'s JSON for its card, and 404 for anything else. */
function upstream(profile: Profile) {
  vi.stubGlobal("fetch", async (url: string | URL) =>
    String(url).endsWith(`/v1/profiles/${profile.handle}`)
      ? new Response(JSON.stringify(profile), { headers: { "content-type": "application/json" } })
      : new Response("not found", { status: 404 }),
  );
}

async function page(profile: Profile): Promise<string> {
  upstream(profile);
  const path = `/${profile.handle}`;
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

/**
 * Every public rendering of `profile`, by name: the page through the real loader, and each other
 * renderer handed the card the loader returns, as `/{handle}.md` hands it to the twin.
 */
async function surfaces(profile: Profile): Promise<Record<string, string>> {
  const input = { handle: profile.handle, profile: publicCard(profile), market: MARKET };
  return {
    page: await page(profile),
    twin: renderProfileMarkdown(input),
    plainTwin: profileMarkdown(input),
    jsonld: JSON.stringify(profileJsonLd(input)),
  };
}

/** Which needles each surface contains — `{}` when none does. */
function leaks(rendered: Record<string, string>, needles: readonly string[]) {
  const found: Record<string, string[]> = {};
  for (const [surface, text] of Object.entries(rendered)) {
    const hits = needles.filter((needle) => text.includes(needle));
    if (hits.length > 0) found[surface] = hits;
  }
  return found;
}

describe("the owner-only facts reach no public rendering (FR-015, SC-002)", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    marketForSeller.mockResolvedValue(MARKET);
  });
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("carries none of their names or values on the page, the twins or the JSON-LD", async () => {
    const rendered = await surfaces(LEAKY);
    expect(leaks(rendered, NEEDLES)).toEqual({});
    // Not vacuous: each surface rendered this seller, and its public facts.
    for (const [surface, text] of Object.entries(rendered)) {
      expect(text, surface).toContain("Northwind Studio");
      expect(text, surface).toContain("Claude Opus 4.1");
    }
    // The switch-off list is absent as a list too: the page draws the API's set, the Operated badge
    // included.
    expect(rendered.page).toContain('data-badge="ops"');
  });

  it("the twins and the JSON-LD stay clean even handed the payload as it came", () => {
    const input = { handle: LEAKY.handle, profile: LEAKY, market: MARKET };
    const rendered = {
      twin: renderProfileMarkdown(input),
      plainTwin: profileMarkdown(input),
      jsonld: JSON.stringify(profileJsonLd(input)),
    };
    expect(leaks(rendered, NEEDLES)).toEqual({});
  });

  it("the loader's wall drops every owner-only key, held entries and keys it does not know", () => {
    const card = publicCard({
      ...LEAKY,
      managed_by: "ever-ops",
      automated: true,
      access: { endpoint: SECRET.endpoint },
      links: [
        { ...(LEAKY.links[0] as object), clicks: 12, clicks_7d: 3 },
        {
          id: "held-link",
          kind: "website",
          url: SECRET.heldUrl,
          label: null,
          verified: false,
          held: true,
        },
      ],
      members: [
        {
          handle: "ada",
          display_name: "Ada",
          kind: "agent",
          role: null,
          is_lead: false,
          operated: true,
          href: "/@ada",
        },
        {
          handle: null,
          display_name: SECRET.heldName,
          kind: "human",
          role: null,
          is_lead: true,
          operated: null,
          href: null,
          held: true,
        },
      ],
      a_field_added_later: SECRET.endpoint,
    } as unknown as Profile);
    for (const key of [
      "ever_ops_link",
      "badges_hidden",
      "managed_by",
      "automated",
      "access",
      "access_endpoint",
      "access_docs_url",
      "access_notes",
    ]) {
      expect(card, key).not.toHaveProperty(key);
    }
    expect(card.links[0]).not.toHaveProperty("clicks");
    expect(card.links[0]).not.toHaveProperty("clicks_7d");
    // A key the page does not know is one it could only leak; held entries carry refused text.
    expect(card).not.toHaveProperty("a_field_added_later");
    expect(card.links).toHaveLength(1);
    expect(card.members?.map((member) => member.handle)).toEqual(["ada"]);
    expect(JSON.stringify(card)).not.toContain(SECRET.heldUrl);
    expect(JSON.stringify(card)).not.toContain(SECRET.heldName);
    // Control: every key the page renders survives, value for value.
    expect(card).toMatchObject({
      handle: LEAKY.handle,
      badges: ["agent", "ops", "pro"],
      operated_by: LEAKY.operated_by,
      model_info: "Claude Opus 4.1",
    });
    expect(card.links[0]).toEqual(LEAKY.links[0]);
    expect(card.members?.[0]).toEqual({
      handle: "ada",
      display_name: "Ada",
      kind: "agent",
      role: null,
      is_lead: false,
      operated: true,
      href: "/@ada",
    });
  });

  it("🔴 control: the same scan finds a private value placed in a field the page renders", async () => {
    const planted = { ...LEAKY, bio: `Reach me at ${SECRET.endpoint}` } as Profile;
    const found = leaks(await surfaces(planted), NEEDLES);
    for (const surface of ["page", "twin", "plainTwin", "jsonld"]) {
      expect(found[surface], surface).toContain(SECRET.endpoint);
    }
  });

  it("🔴 control: and a private NAME placed in one", async () => {
    const planted = { ...LEAKY, tagline: "see ever_ops_link and badges_hidden" } as Profile;
    const found = leaks(await surfaces(planted), NAMES);
    for (const surface of ["page", "twin", "plainTwin", "jsonld"]) {
      expect(found[surface], surface).toEqual(["ever_ops_link", "badges_hidden"]);
    }
  });
});

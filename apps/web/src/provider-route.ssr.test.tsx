// SPDX-License-Identifier: Apache-2.0
/**
 * `now.ever.co/{handle}` as a provider's page, a claimed handle and an available one (spec 046),
 * rendered on the server the way a first byte is produced — and the same address as Markdown.
 *
 * Three answers for a handle with no market and no card, and each has its own status:
 *
 * - a provider's page: 200, the sellers, a canonical;
 * - a handle somebody holds with nothing under it: 200, quiet, `noindex`;
 * - a handle nobody holds: 404, and it is for sale.
 *
 * What this suite holds is that they never bleed into each other: a provider's page is not
 * rendered together with the "is available" wall because another read failed, a failed provider
 * read is not a quiet 200 placeholder, and the Markdown twin says what the HTML says. And that a
 * seller's own page never asks the provider question at all.
 */

import { MetaProvider } from "@solidjs/meta";
import { Route, Router, type RouteSectionProps } from "@solidjs/router";
import { Suspense } from "solid-js";
import { getAssets, type RequestEvent, renderToStream } from "solid-js/web";
import { provideRequestEvent } from "solid-js/web/storage";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { Profile } from "./profile/view";
import type { ProviderListing } from "./provider/view";
import type { HandleState } from "./server/handles";
import type { Market } from "./server/market";

process.env.EVER_NOW_API_URL = "http://127.0.0.1:9";
process.env.EVER_NOW_WEB_URL = "https://origin-under-test.example";

const marketForSeller = vi.fn<(handle: string) => Promise<Market | null>>();
const profileForSeller = vi.fn<(handle: string) => Promise<Profile | null>>();
const providerFor = vi.fn<(handle: string) => Promise<ProviderListing | null>>();
const handleState = vi.fn<(handle: string) => Promise<HandleState>>();

vi.mock("~/server/market", () => ({
  marketForSeller: (handle: string) => marketForSeller(handle),
}));
vi.mock("~/server/profile", () => ({
  profileForSeller: (handle: string) => profileForSeller(handle),
}));
vi.mock("~/server/provider", () => ({
  providerFor: (handle: string) => providerFor(handle),
}));
vi.mock("~/server/handles", () => ({
  handleState: (handle: string) => handleState(handle),
}));
vi.mock("~/server/share", () => ({ shareKit: async () => null }));
vi.mock("~/server/checkout", () => ({
  checkoutPosture: async () => ({ element: false, tos: "v1", privacy: "v1" }),
}));
vi.mock("~/server/session", () => ({ currentAccount: async () => null }));

import SellerMarket from "./routes/[handle]";
import { GET as markdown } from "./routes/api/markdown/[handle]";

const HOUR = "3600000000000";
const PROVIDER: ProviderListing = {
  handle: "northwind-studio",
  name: "Northwind Studio",
  href: "/@northwind-studio",
  counts: { human: 1, agent: 1, team: 0 },
  sellers: [
    {
      handle: "mara-l",
      display_name: "Mara L.",
      tagline: "Full Stack Engineer",
      kind: "human",
      badges: ["human"],
      avatar_url: null,
      offer: {
        mode: "fixed_price",
        list_price_minor: 4_900,
        floor_minor: 4_900,
        block_nanos: HOUR,
        currency: "USD",
        paused: false,
      },
      href: "/@mara-l",
    },
    {
      handle: "quill-archer",
      display_name: "Quill Archer",
      tagline: "Virtual Senior Full Stack Engineer",
      kind: "agent",
      badges: ["agent", "ops"],
      avatar_url: null,
      offer: {
        mode: "fixed_price",
        list_price_minor: 2_900,
        floor_minor: 2_900,
        block_nanos: HOUR,
        currency: "USD",
        paused: true,
      },
      href: "/@quill-archer",
    },
  ],
  per_kind: 200,
  next: { human: null, agent: null, team: null },
};

const SELLER: Profile = {
  handle: "northwind-studio",
  display_name: "A Seller",
  bio: "Sells time.",
  kind: "human",
  links: [],
  badges: ["human"],
  provider: null,
};

/**
 * The page, its head, and the status the server would send with it.
 *
 * Rendered as the server renders it: a stream whose shell waits for the route's deferred reads,
 * and an event that is marked complete when that shell is. The order matters for the status.
 * `HttpStatusCode` puts the status back to 200 when its branch leaves the page — unless the event
 * is complete — and this route's branches come and go while its reads arrive (the available wall
 * is on the page for the moment between "no market, no card" and "but somebody holds it"). An
 * event marked complete up front would keep the first 404 any branch ever set; one never marked
 * would lose the last. Marked at the shell, it holds what a visitor is sent.
 */
async function render(
  handle = "northwind-studio",
): Promise<{ html: string; head: string; status: number }> {
  const path = `/${handle}`;
  const event = {
    request: new Request(`http://ever.test${path}`),
    response: { status: 200, headers: new Headers() },
    locals: {},
    complete: false,
  } as unknown as RequestEvent & { complete: boolean };
  // The stream is awaitable for its whole markup; its types only name `pipe` and `pipeTo`.
  const html = await provideRequestEvent(
    event,
    (): PromiseLike<string> =>
      renderToStream(
        () => (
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
        ),
        {
          onCompleteShell() {
            event.complete = true;
          },
        },
      ) as unknown as PromiseLike<string>,
  );
  // The hydration keys are dropped so the assertions read as the markup.
  const bare = (markup: string) => markup.replace(/ data-(?:hk|sm)="[^"]*"/g, "");
  return {
    html: bare(html),
    head: bare(getAssets()),
    status: event.response.status ?? 200,
  };
}

beforeEach(() => {
  vi.clearAllMocks();
  marketForSeller.mockResolvedValue(null);
  profileForSeller.mockResolvedValue(null);
  providerFor.mockResolvedValue(null);
  handleState.mockResolvedValue("held");
});

describe("a handle with no market and no card", () => {
  it("is a provider's page when the handle is a provider's: 200, the sellers, a canonical and a card", async () => {
    providerFor.mockResolvedValue(PROVIDER);
    const { html, head, status } = await render();
    expect(status).toBe(200);
    expect(html).toContain('data-provider="northwind-studio"');
    expect(html).toContain('data-seller="mara-l"');
    expect(html).toContain('data-seller="quill-archer"');
    expect(html).toContain('src="/hire.js"');
    expect(head).toMatch(
      /rel="canonical"[^>]*href="https:\/\/origin-under-test\.example\/@northwind-studio"/,
    );
    expect(head).toMatch(/property="og:image"[^>]*content="[^"]*\/og\/market\.png"/);
    expect(head).toContain("Northwind Studio (@northwind-studio) on Ever Now");
    // Neither of the other two answers is on the page with it.
    expect(html).not.toContain("Handle claimed");
    expect(html).not.toContain("is available");
    expect(head).not.toContain("noindex");
  });

  it.each([
    { market: 5, profile: 5, held: 0, provider: 20 },
    { market: 20, profile: 0, held: 0, provider: 20 },
    { market: 0, profile: 20, held: 0, provider: 20 },
    { market: 5, profile: 10, held: 30, provider: 5 },
    { market: 5, profile: 10, held: 30, provider: 60 },
  ])("is indexed whichever read answers first: %o", async (after) => {
    // A tag the head was given is never taken back. When the handle's state arrived before the
    // provider, the claimed page was on the document for that moment and its `noindex` stayed.
    const later = <T,>(ms: number, value: T) => {
      return () => new Promise<T>((resolve) => setTimeout(() => resolve(value), ms));
    };
    marketForSeller.mockImplementation(later(after.market, null));
    profileForSeller.mockImplementation(later(after.profile, null));
    handleState.mockImplementation(later(after.held, "held" as const));
    providerFor.mockImplementation(later(after.provider, PROVIDER));
    const { html, head, status } = await render();
    expect(status).toBe(200);
    expect(html).toContain('data-provider="northwind-studio"');
    expect(head).toContain("Northwind Studio (@northwind-studio) on Ever Now");
    expect(head).not.toContain("noindex");
  });

  it("is still only the provider's page when the handle-state read failed", async () => {
    // `handleState` answers "available" when its read fails. That must not render the available
    // wall, and its 404, together with the provider's page.
    providerFor.mockResolvedValue(PROVIDER);
    handleState.mockResolvedValue("available");
    const { html, status } = await render();
    expect(status).toBe(200);
    expect(html).toContain('data-provider="northwind-studio"');
    expect(html).not.toContain("is available");
    expect(html).not.toContain("Handle available");
  });

  it("is the quiet claimed page when somebody holds it and it is no provider's: 200, noindex", async () => {
    const { html, head, status } = await render();
    expect(status).toBe(200);
    expect(html).toContain("Handle claimed");
    expect(html).toContain('data-handle-held="northwind-studio"');
    expect(head).toContain('content="noindex, follow"');
    expect(html).not.toContain("data-provider=");
  });

  it("is the available wall when nobody holds it: 404", async () => {
    handleState.mockResolvedValue("available");
    const { html, status } = await render();
    expect(status).toBe(404);
    expect(html).toContain("is available");
    expect(html).not.toContain("data-provider=");
    expect(html).not.toContain("Handle claimed");
  });

  it("is not a placeholder when the provider read FAILS: the failure is the page's", async () => {
    // A failed read must not be `null`, which would render "Handle claimed … its owner has not opened
    // their market yet" — as a 200 — at the address of a provider listing its sellers.
    providerFor.mockRejectedValue(new Error("providers: upstream returned 503"));
    let html = "";
    try {
      html = (await render()).html;
    } catch (error) {
      expect(String(error)).toContain("providers: upstream returned 503");
    }
    expect(html).not.toContain("Handle claimed");
    expect(html).not.toContain("is available");
  });
});

describe("a seller's own page", () => {
  it("never asks whether the handle is a provider's", async () => {
    profileForSeller.mockResolvedValue(SELLER);
    const { html, status } = await render();
    expect(status).toBe(200);
    expect(html).toContain("A Seller");
    expect(providerFor).not.toHaveBeenCalled();
    // The control: with neither a market nor a card the question is asked, once.
    profileForSeller.mockResolvedValue(null);
    await render();
    expect(providerFor).toHaveBeenCalledTimes(1);
  });
});

describe("the same address as Markdown", () => {
  const twin = async (handle = "northwind-studio") => {
    const response = await markdown({ params: { handle } } as unknown as Parameters<
      typeof markdown
    >[0]);
    return { status: response.status, text: await response.text() };
  };

  it("is the provider's twin: the name, the counts, each seller with its rate, its state and its address", async () => {
    providerFor.mockResolvedValue(PROVIDER);
    const { status, text } = await twin();
    expect(status).toBe(200);
    expect(text).toContain("# Northwind Studio");
    expect(text).toContain("It lists 1 human and 1 agent, hired by the hour.");
    expect(text).toContain("## Humans (1)");
    expect(text).toContain(
      "- Mara L. (@mara-l): Full Stack Engineer. $49.00/h. Selling. https://origin-under-test.example/@mara-l",
    );
    expect(text).toContain("## Agents (1)");
    expect(text).toContain(
      "- Quill Archer (@quill-archer): Virtual Senior Full Stack Engineer. $29.00/h. Not selling right now. https://origin-under-test.example/@quill-archer",
    );
    // What it must not say about a provider listing thirty-eight sellers.
    expect(text).not.toContain("This handle is taken");
    expect(text).not.toContain("## Teams");
  });

  it("is the claimed sentence only for a handle that is no provider's, and a 404 for one nobody holds", async () => {
    const held = await twin();
    expect(held.status).toBe(200);
    expect(held.text).toContain("This handle is taken");
    handleState.mockResolvedValue("available");
    const free = await twin();
    expect(free.status).toBe(404);
  });

  it("is a 503, in Markdown, when the provider read fails", async () => {
    providerFor.mockRejectedValue(new Error("providers: upstream returned 503"));
    const { status, text } = await twin();
    expect(status).toBe(503);
    expect(text).toContain("cannot be read right now");
    expect(text).not.toContain("This handle is taken");
  });

  it("is the seller's own twin for a seller, with no provider question asked", async () => {
    profileForSeller.mockResolvedValue(SELLER);
    const { status, text } = await twin();
    expect(status).toBe(200);
    expect(text).toContain("A Seller");
    expect(providerFor).not.toHaveBeenCalled();
  });
});

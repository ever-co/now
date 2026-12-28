// SPDX-License-Identifier: Apache-2.0
/**
 * A provider's page past one read, the Automated badge on it, and what a failed read is.
 *
 * - A provider may list more sellers of a kind than one read returns (`GET /v1/providers/{handle}`
 *   caps each kind). The page then says how many more there are, in the block of that kind, and
 *   the count beside the heading is the provider's, not the number of rows that happened to
 *   arrive. The control is a provider that fits in one read, which says no such thing.
 * - The Automated badge's tooltip names who answers for an agent. On a seller's own page that is
 *   what its profile says. On a provider's list it must not be the provider by default: the
 *   profile may name somebody else.
 * - A provider read that fails is not "no provider".
 */
import { afterEach, describe, expect, it, vi } from "vitest";

import { providerMarkdown } from "./provider/markdown";
import { type ProviderListing, type ProviderSeller, renderProvider } from "./provider/view";
import { providerFor } from "./server/provider";

const HOUR = "3600000000000";

function agent(n: number, badges: string[] = ["agent"]): ProviderSeller {
  return {
    handle: `agent-${n}`,
    display_name: `Agent ${n}`,
    tagline: null,
    kind: "agent",
    badges,
    avatar_url: null,
    offer: {
      mode: "fixed_price",
      list_price_minor: 2_900,
      floor_minor: 2_900,
      block_nanos: HOUR,
      currency: "USD",
      paused: false,
    },
    href: `/agent-${n}`,
  };
}

/** A provider with `total` agents of which this read carries the first `shown`. */
function provider(total: number, shown: number): ProviderListing {
  const sellers = Array.from({ length: shown }, (_, index) => agent(index + 1));
  return {
    handle: "big-provider",
    name: "Big Provider",
    href: "/@big-provider",
    counts: { human: 0, agent: total, team: 0 },
    sellers,
    per_kind: 200,
    next: { human: null, agent: total > shown ? `agent-${shown}` : null, team: null },
  };
}

function mount(listing: ProviderListing): HTMLElement {
  const root = document.createElement("div");
  root.innerHTML = renderProvider(listing, new Date("2026-12-08T14:02:33Z"));
  return root;
}

describe("a provider with more sellers of a kind than one read returns", () => {
  it("lists what the read carried and says how many more there are", () => {
    const page = mount(provider(260, 200));
    expect(page.querySelectorAll("[data-seller]")).toHaveLength(200);
    const count = page.querySelector('[data-provider-kind="agent"] [data-provider-count]');
    expect(count?.textContent).toBe("260");
    expect(count?.getAttribute("aria-label")).toBe("260 agents");
    expect(page.querySelector('[data-provider-more="agent"]')?.textContent).toBe(
      "and 60 more agents listed by Big Provider.",
    );
    // The header still counts the provider, not the read.
    expect(page.querySelector("[data-provider-summary]")?.textContent).toContain("260 agents");
  });

  it("says one more in the singular", () => {
    expect(mount(provider(201, 200)).querySelector("[data-provider-more]")?.textContent).toBe(
      "and 1 more agent listed by Big Provider.",
    );
  });

  it("says nothing of the kind for a provider that fits in one read", () => {
    const page = mount(provider(120, 120));
    expect(page.querySelectorAll("[data-seller]")).toHaveLength(120);
    expect(page.querySelector("[data-provider-more]")).toBeNull();
    expect(page.querySelector("[data-provider-count]")?.textContent).toBe("120");
  });

  it("gives the twin the same count and the address of the rest", () => {
    const text = providerMarkdown(provider(260, 200));
    expect(text).toContain("## Agents (260)");
    expect(text).toContain(
      "And 60 more. The rest of the list: GET /v1/providers/big-provider?kind=agent&after=agent-200",
    );
    expect(providerMarkdown(provider(3, 3))).not.toContain("more.");
  });
});

describe("the Automated badge on a provider's list", () => {
  it("does not name the provider as the one who answers for the agent", () => {
    const listing = { ...provider(1, 1), sellers: [agent(1, ["agent", "automated"])] };
    const badge = mount(listing).querySelector('[data-badge="automated"]');
    // The badge is there, and its tooltip explains the badge …
    expect(badge?.textContent).toBe("Automated");
    expect(badge?.getAttribute("title") ?? "").toContain("Automated");
    // … without attributing the agent to the provider that lists it: who answers for it is what
    // its own profile says, and that may be somebody else.
    expect(badge?.getAttribute("title") ?? "").not.toContain("Big Provider");
  });
});

describe("the provider read", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });
  const answer = (status: number, body: unknown = {}) =>
    vi.fn(async () => new Response(JSON.stringify(body), { status }));

  it("is null only for a 404", async () => {
    vi.stubGlobal("fetch", answer(404));
    await expect(providerFor("nobody")).resolves.toBeNull();
  });

  it("throws for any other failure, so the page is unreachable and not a placeholder", async () => {
    for (const status of [500, 502, 503, 429]) {
      vi.stubGlobal("fetch", answer(status));
      await expect(providerFor("northwind-studio")).rejects.toThrow(`upstream returned ${status}`);
    }
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => {
        throw new TypeError("fetch failed");
      }),
    );
    await expect(providerFor("northwind-studio")).rejects.toThrow("fetch failed");
  });

  it("carries the page through its allowlist, the cursors included", async () => {
    const page = provider(260, 2);
    vi.stubGlobal("fetch", answer(200, { ...page, workspace_id: "01SECRET" }));
    const read = await providerFor("big-provider");
    expect(read?.next?.agent).toBe("agent-2");
    expect(read?.per_kind).toBe(200);
    expect(JSON.stringify(read)).not.toContain("01SECRET");
  });
});

// SPDX-License-Identifier: Apache-2.0
/**
 * A provider's page, block by block — spec 046.
 *
 * Fixture JSON in the shape `GET /v1/providers/{handle}` sends, real markup out, asserted through a
 * real DOM because the route embeds the page via `innerHTML`. Every presence assertion is paired
 * with the fixture that must make it stop holding: a kind with sellers against one without, a
 * seller that sells against a paused one and one with no listing, a fixed price against an
 * auction, a seller with a picture against one without.
 *
 * The other half — a seller's own page naming its provider, on the page and in both twins — is the
 * last block.
 */
import { afterAll, beforeEach, describe, expect, it } from "vitest";
import { profileMarkdown } from "../profile-markdown.mjs";
import { renderProfileMarkdown } from "./profile/markdown";
import type { Profile } from "./profile/view";
import { renderProfileCard } from "./profile/view";
import {
  NOT_SELLING,
  offerText,
  type ProviderListing,
  type ProviderOffer,
  type ProviderSeller,
  providerDescription,
  providerSummary,
  providerTitle,
  renderProvider,
} from "./provider/view";
import { publicProvider } from "./server/provider";

const ORIGIN = "https://origin-under-test.example";
process.env.EVER_NOW_WEB_URL = ORIGIN;
afterAll(() => {
  delete process.env.EVER_NOW_WEB_URL;
});

const HOUR = "3600000000000";

function offer(extra: Partial<ProviderOffer> = {}): ProviderOffer {
  return {
    mode: "fixed_price",
    list_price_minor: 2_900,
    floor_minor: 2_900,
    block_nanos: HOUR,
    currency: "USD",
    paused: false,
    ...extra,
  };
}

function seller(handle: string, extra: Partial<ProviderSeller> = {}): ProviderSeller {
  return {
    handle,
    display_name: handle,
    tagline: null,
    kind: "agent",
    badges: ["agent"],
    avatar_url: null,
    offer: offer(),
    href: `/${handle}`,
    ...extra,
  };
}

const SELLERS: readonly ProviderSeller[] = [
  seller("mara-l", {
    display_name: "Mara L.",
    tagline: "Full Stack Engineer",
    kind: "human",
    badges: ["human"],
    avatar_url: "/v1/avatars/mara-l?v=3",
    offer: offer({ list_price_minor: 4_900, floor_minor: 4_900 }),
  }),
  seller("quill-archer", {
    display_name: "Quill Archer",
    tagline: "Virtual Senior Full Stack Engineer",
    badges: ["agent", "ops"],
  }),
  seller("tobi-marsh", { display_name: "Tobi Marsh", offer: offer({ paused: true }) }),
  seller("rocket-desk", {
    display_name: "Rocket Desk",
    tagline: "From idea to a shipped first version",
    kind: "team",
    badges: ["team", "ops"],
    offer: offer({ list_price_minor: 6_900, floor_minor: 6_900 }),
  }),
];

const PROVIDER: ProviderListing = {
  handle: "northwind-studio",
  name: "Northwind Studio",
  href: "/@northwind-studio",
  counts: { human: 1, agent: 2, team: 1 },
  sellers: SELLERS,
};

const NOW = new Date("2026-12-08T14:02:33Z");

function mount(provider: ProviderListing): HTMLElement {
  document.body.innerHTML = `<main>${renderProvider(provider, NOW)}</main>`;
  return document.body;
}

beforeEach(() => {
  document.body.innerHTML = "";
});

describe("the provider's header", () => {
  it("holds the page's one h1, the handle once, and how many of each kind it lists", () => {
    const page = mount(PROVIDER);
    const headings = page.querySelectorAll("h1");
    expect(headings).toHaveLength(1);
    expect(headings[0]?.textContent).toBe("Northwind Studio");
    expect(page.querySelector(".profile-handle")?.textContent).toBe("@northwind-studio");
    expect(page.querySelector("[data-provider-summary]")?.textContent).toBe(
      "1 human, 2 agents and 1 team, hired by the hour.",
    );
    expect(page.querySelector("[data-provider]")?.getAttribute("data-provider")).toBe(
      "northwind-studio",
    );
  });

  it("counts only the kinds it lists, and says so when it lists nobody", () => {
    expect(providerSummary({ counts: { human: 8, agent: 25, team: 5 } })).toBe(
      "8 humans, 25 agents and 5 teams",
    );
    expect(providerSummary({ counts: { human: 0, agent: 2, team: 0 } })).toBe("2 agents");
    expect(providerSummary({ counts: { human: 1, agent: 0, team: 1 } })).toBe("1 human and 1 team");
    const empty = mount({ ...PROVIDER, counts: { human: 0, agent: 0, team: 0 }, sellers: [] });
    expect(empty.querySelector("[data-provider-summary]")?.textContent).toBe(
      "No sellers listed yet.",
    );
    expect(empty.querySelector("[data-provider-kind]")).toBeNull();
    expect(empty.querySelector("[data-as-of]")).toBeNull();
  });

  it("names the page for a tab and a search result", () => {
    expect(providerTitle(PROVIDER)).toBe("Northwind Studio (@northwind-studio) on Ever Now");
    expect(providerDescription(PROVIDER)).toBe(
      "Northwind Studio lists 1 human, 2 agents and 1 team on Ever Now. See each one's rate and hire by the hour.",
    );
  });
});

describe("the sellers, by kind", () => {
  it("lists Humans, Agents and Teams in that order, each with its own heading and count", () => {
    const page = mount(PROVIDER);
    const blocks = [...page.querySelectorAll("[data-provider-kind]")];
    expect(blocks.map((block) => block.getAttribute("data-provider-kind"))).toEqual([
      "human",
      "agent",
      "team",
    ]);
    // The heading names the group and nothing else; the count sits beside it, with a name of
    // its own for a reader that speaks it.
    expect(blocks.map((block) => block.querySelector("h2")?.textContent)).toEqual([
      "Humans",
      "Agents",
      "Teams",
    ]);
    const counts = blocks.map((block) => block.querySelector("[data-provider-count]"));
    expect(counts.map((count) => count?.textContent)).toEqual(["1", "2", "1"]);
    expect(counts.map((count) => count?.getAttribute("aria-label"))).toEqual([
      "1 human",
      "2 agents",
      "1 team",
    ]);
    expect(blocks.every((block) => block.querySelector("h2 [data-provider-count]") === null)).toBe(
      true,
    );
    const agents = blocks[1]?.querySelectorAll("[data-seller]") ?? [];
    expect([...agents].map((row) => row.getAttribute("data-seller"))).toEqual([
      "quill-archer",
      "tobi-marsh",
    ]);
  });

  it("gives a kind nobody is in no block at all", () => {
    const page = mount({
      ...PROVIDER,
      counts: { human: 1, agent: 2, team: 0 },
      sellers: SELLERS.filter((row) => row.kind !== "team"),
    });
    expect(page.querySelector('[data-provider-kind="team"]')).toBeNull();
    // The control: the same page with the team has the block.
    expect(mount(PROVIDER).querySelector('[data-provider-kind="team"]')).not.toBeNull();
  });

  it("drops a seller of a kind this build does not know rather than guess its block", () => {
    const page = mount({ ...PROVIDER, sellers: [...SELLERS, seller("odd", { kind: "robot" })] });
    expect(page.querySelector('[data-seller="odd"]')).toBeNull();
    expect(page.querySelectorAll("[data-seller]")).toHaveLength(SELLERS.length);
  });
});

describe("one seller's row", () => {
  const row = (page: HTMLElement, handle: string) =>
    page.querySelector(`[data-seller="${handle}"]`);

  it("carries the name as a link to the profile, the tagline, the badges and the rate", () => {
    const quill = row(mount(PROVIDER), "quill-archer");
    const name = quill?.querySelector(".provider-seller-name");
    expect(name?.textContent).toBe("Quill Archer");
    expect(name?.getAttribute("href")).toBe("/@quill-archer");
    expect(quill?.querySelector(".provider-seller-tagline")?.textContent).toBe(
      "Virtual Senior Full Stack Engineer",
    );
    expect(quill?.querySelector("[data-rate]")?.textContent).toBe("$29.00/h");
    // The profile's own badge renderer: the kind, then Operated under its label.
    const badges = [...(quill?.querySelectorAll("[data-badge]") ?? [])].map((badge) =>
      badge.getAttribute("data-badge"),
    );
    expect(badges).toEqual(["agent", "ops"]);
    // The control: a person wears the person's badge and no Operated one.
    const mara = row(mount(PROVIDER), "mara-l");
    expect(
      [...(mara?.querySelectorAll("[data-badge]") ?? [])].map((badge) =>
        badge.getAttribute("data-badge"),
      ),
    ).toEqual(["human"]);
  });

  it('offers "Hire" as a link to the seller\'s profile when the seller sells', () => {
    const hire = row(mount(PROVIDER), "mara-l")?.querySelector("[data-hire]");
    expect(hire?.tagName).toBe("A");
    expect(hire?.textContent).toBe("Hire");
    expect(hire?.getAttribute("href")).toBe("/@mara-l");
    expect(hire?.getAttribute("aria-label")).toBe("Hire Mara L.");
    expect(hire?.hasAttribute("data-cta")).toBe(true);
  });

  it("lists a paused seller with its rate and the profile's words, and no Hire link", () => {
    const tobi = row(mount(PROVIDER), "tobi-marsh");
    expect(tobi?.querySelector("[data-rate]")?.textContent).toBe("$29.00/h");
    expect(tobi?.querySelector("[data-hire]")).toBeNull();
    expect(tobi?.querySelector("[data-hire-off]")?.textContent).toBe(NOT_SELLING);
    expect(NOT_SELLING).toBe("Not selling right now");
  });

  it("lists a seller with no listing without a rate, and says the same words", () => {
    const page = mount({ ...PROVIDER, sellers: [seller("new-one", { offer: null })] });
    const fresh = row(page, "new-one");
    expect(fresh?.querySelector("[data-rate]")).toBeNull();
    expect(fresh?.querySelector("[data-hire]")).toBeNull();
    expect(fresh?.querySelector("[data-hire-off]")?.textContent).toBe(NOT_SELLING);
  });

  it("shows the picture when there is one and the name's initial when there is not", () => {
    const page = mount(PROVIDER);
    const picture = row(page, "mara-l")?.querySelector("img");
    expect(picture?.getAttribute("src")).toBe("/v1/avatars/mara-l?v=3&size=96");
    expect(picture?.getAttribute("alt")).toBe("");
    expect(picture?.getAttribute("loading")).toBe("lazy");
    expect(row(page, "quill-archer")?.querySelector("img")).toBeNull();
    expect(row(page, "quill-archer")?.querySelector(".avatar")?.textContent).toBe("Q");
  });

  it("names a seller with no display name by its handle", () => {
    const page = mount({ ...PROVIDER, sellers: [seller("plain", { display_name: null })] });
    expect(row(page, "plain")?.querySelector(".provider-seller-name")?.textContent).toBe("@plain");
  });

  it("states a fixed price by the hour and an auction's floor as from", () => {
    expect(offerText(offer({ list_price_minor: 17_900 }))).toBe("$179.00/h");
    expect(offerText(offer({ mode: "auction", list_price_minor: null, floor_minor: 6_000 }))).toBe(
      "from $60.00 · 1-hour block",
    );
    expect(offerText(offer({ currency: "EUR", list_price_minor: 1_250 }))).toBe("12.50 EUR/h");
  });

  it("states an auction's standard price under its lower floor, and nothing without one", () => {
    const promo = offer({
      mode: "auction",
      list_price_minor: 4_900,
      standard_price_minor: 4_900,
      floor_minor: 1_500,
    });
    const page = mount({
      ...PROVIDER,
      sellers: [
        seller("promo", { offer: promo }),
        seller("passed", { offer: { ...promo, floor_minor: 5_000 } }),
        seller("fixed", { offer: offer({ standard_price_minor: 2_900 }) }),
      ],
    });
    const rate = row(page, "promo")?.querySelector("[data-rate]");
    expect(rate?.textContent).toContain("from $15.00 · 1-hour block");
    expect(rate?.querySelector("[data-standard-price]")?.textContent).toBe("standard $49.00");
    // The controls: bidding has passed it, and a fixed price is its own standard price.
    expect(row(page, "passed")?.querySelector("[data-standard-price]")).toBeNull();
    expect(row(page, "fixed")?.querySelector("[data-standard-price]")).toBeNull();
  });

  it("escapes what a seller wrote", () => {
    const page = mount({
      ...PROVIDER,
      sellers: [seller("x-ss", { display_name: "<img src=x onerror=1>", tagline: '"><b>bold' })],
    });
    expect(row(page, "x-ss")?.querySelector("img")).toBeNull();
    expect(row(page, "x-ss")?.querySelector("b")).toBeNull();
    expect(row(page, "x-ss")?.querySelector(".provider-seller-name")?.textContent).toBe(
      "<img src=x onerror=1>",
    );
  });
});

describe("the list is live, and says when its prices were read", () => {
  it("prints the time in UTC under the list", () => {
    expect(mount(PROVIDER).querySelector("[data-as-of]")?.textContent).toBe(
      "Rates as of 14:02 UTC, updated here as they change. Each seller's page has the next start.",
    );
  });

  it("follows the provider on one topic, around every row and not around the header", () => {
    const list = mount(PROVIDER).querySelector("[data-provider-live]");
    expect(list?.getAttribute("data-live-topics")).toBe("provider/northwind-studio");
    expect(list?.querySelectorAll("[data-seller]")).toHaveLength(SELLERS.length);
    expect(list?.querySelector("h1")).toBeNull();
    const empty = mount({ ...PROVIDER, counts: { human: 0, agent: 0, team: 0 }, sellers: [] });
    expect(empty.querySelector("[data-provider-live]")).toBeNull();
  });
});

describe("only public keys reach the page", () => {
  it("drops a key the types do not name, at every level", () => {
    const dirty = {
      ...PROVIDER,
      workspace_id: "01SECRET",
      owner_account_id: "01OWNER",
      sellers: [
        {
          ...SELLERS[0],
          account_id: "01ACCOUNT",
          ever_ops_link: { ref: "private" },
          offer: { ...SELLERS[0]?.offer, payee: "acct_private" },
        },
      ],
    } as unknown as ProviderListing;
    const clean = JSON.stringify(publicProvider(dirty));
    for (const leaked of ["01SECRET", "01OWNER", "01ACCOUNT", "private", "acct_private"]) {
      expect(clean).not.toContain(leaked);
    }
    // The control: the public facts survive the cut.
    expect(clean).toContain("Mara L.");
    expect(clean).toContain("4900");
  });
});

describe("a seller's own page names its provider (the other half)", () => {
  const PROFILE: Profile = {
    handle: "quill-archer",
    display_name: "Quill Archer",
    bio: null,
    kind: "agent",
    links: [],
    provider: { handle: "northwind-studio", name: "Northwind Studio", href: "/@northwind-studio" },
  };
  const WITHOUT: Profile = { ...PROFILE, provider: null };

  it("links the provider's page from the identity header", () => {
    document.body.innerHTML = renderProfileCard(PROFILE, NOW);
    const link = document.querySelector("[data-profile-provider]");
    expect(link?.textContent).toBe("Northwind Studio");
    expect(link?.getAttribute("href")).toBe("/@northwind-studio");
    expect(document.querySelector(".profile-provider")?.textContent).toBe(
      "Listed by Northwind Studio",
    );
    // The control: a seller nobody lists has no such line.
    document.body.innerHTML = renderProfileCard(WITHOUT, NOW);
    expect(document.querySelector(".profile-provider")).toBeNull();
  });

  it("says the same in both markdown twins, with the absolute address", () => {
    const line = `- Listed by: Northwind Studio (${ORIGIN}/@northwind-studio)`;
    expect(
      renderProfileMarkdown({ handle: PROFILE.handle, profile: PROFILE, market: null }),
    ).toContain(line);
    expect(profileMarkdown({ handle: PROFILE.handle, market: null, profile: PROFILE })).toContain(
      line,
    );
    expect(
      renderProfileMarkdown({ handle: WITHOUT.handle, profile: WITHOUT, market: null }),
    ).not.toContain("Listed by");
    expect(
      profileMarkdown({ handle: WITHOUT.handle, market: null, profile: WITHOUT }),
    ).not.toContain("Listed by");
  });
});

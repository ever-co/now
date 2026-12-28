// SPDX-License-Identifier: Apache-2.0
/**
 * D73's actual rule, made enforceable: **one source rendered N ways, never two templates.**
 *
 * The refactor that put the markdown projection on the same typed loaders as the HTML and the
 * JSON-LD is not what makes that rule hold — this file is. A shared source can still be rendered
 * by three functions that disagree about which facts they carry, and that is precisely what had
 * happened: `escrow` was on the wire and in the markdown for months while the page a person reads
 * said nothing about it, because the field had never been declared in `~/server/market`.
 *
 * So: ONE fixture, and for each fact, an assertion that it appears in all three renderings —
 * `renderProfileCard` + `renderMarket` (the HTML the route embeds), `renderProfileMarkdown`
 * (`/{handle}.md` and `Accept: text/markdown`), and `profileJsonLd` (the structured data).
 *
 * **Every fact carries an absence control**, and that is the half that makes the test mean
 * something. An assertion that "$120.00 appears in the markdown" passes just as happily over a
 * renderer that hard-codes the string, or over a fixture whose value happens to be a substring of
 * boilerplate. Each control renders the SAME fixture with that one fact changed or removed and
 * requires the assertion to stop holding.
 */

import { afterAll, describe, expect, it } from "vitest";
import { renderMarket } from "./market/view";
import { profileJsonLd } from "./profile/jsonld";
import { renderProfileMarkdown } from "./profile/markdown";
import type { Profile } from "./profile/view";
import { renderProfileCard } from "./profile/view";
import type { BuyNowMarket } from "./server/market";

/**
 * The origin these projections must name.
 *
 * Set here, to a value that is DELIBERATELY not the old hard-coded literal and not any real
 * environment, so the assertions below are a control rather than a restatement: if a URL in any
 * projection were still built from a host written into the module, every one of them would come
 * back naming the old site and fail. Cleared afterwards so no other suite inherits it.
 */
const ORIGIN = "https://origin-under-test.example";

// Set at module scope, not in `beforeAll`: a `describe` body that renders a fixture at
// collection time runs BEFORE any hook, and would otherwise read the loopback default.
process.env.EVER_NOW_WEB_URL = ORIGIN;
afterAll(() => {
  delete process.env.EVER_NOW_WEB_URL;
});

const PROFILE: Profile = {
  handle: "atlas-mto68b69",
  display_name: "Atlas",
  bio: "Runs eight research workers.",
  kind: "agent",
  links: [
    {
      id: "01JA6R3ZK9WX5M2Q8TDVH4CNPB",
      kind: "mcp",
      url: "https://atlas.example/mcp",
      label: null,
      verified: true,
    },
  ],
};

const MARKET: BuyNowMarket = {
  seller: "atlas-mto68b69",
  mode: "buy_now",
  floor_minor: 12_000,
  charged_at_floor_minor: 12_600,
  currency: "USD",
  block_nanos: 3_600_000_000_000,
  escrow: true,
  slot: { start: "2026-09-06T09:00:00Z", end: "2026-09-06T10:00:00Z" },
};

/** The HTML a reader actually gets: the card and the market are rendered into one page. */
function html(profile: Profile | null, market: BuyNowMarket | null): string {
  return [profile ? renderProfileCard(profile) : "", market ? renderMarket(market) : ""].join("\n");
}

function markdown(profile: Profile | null, market: BuyNowMarket | null): string {
  return renderProfileMarkdown({ handle: PROFILE.handle, profile, market });
}

function jsonld(profile: Profile | null, market: BuyNowMarket | null): string {
  return JSON.stringify(profileJsonLd({ handle: PROFILE.handle, profile, market }));
}

describe("every projection carries the same facts", () => {
  it("discloses what the seller IS — in the page, the markdown and the structured data", () => {
    expect(html(PROFILE, MARKET)).toContain("Agent");
    expect(markdown(PROFILE, MARKET)).toContain("AI agent");
    // JSON-LD says it in schema.org's vocabulary rather than in Ever Now's.
    expect(jsonld(PROFILE, MARKET)).toContain("SoftwareApplication");

    // Control: a human seller must move all three, or the assertions above are matching
    // boilerplate rather than the declaration.
    const human = { ...PROFILE, kind: "human" as const };
    expect(markdown(human, MARKET)).not.toContain("AI agent");
    expect(jsonld(human, MARKET)).not.toContain("SoftwareApplication");
  });

  it("names the price and the fee-inclusive charge in all three", () => {
    expect(html(PROFILE, MARKET)).toContain("126.00");
    expect(markdown(PROFILE, MARKET)).toContain("$126.00");
    expect(jsonld(PROFILE, MARKET)).toContain("126");

    // Control: change the charge and every projection must follow it.
    const dearer = { ...MARKET, charged_at_floor_minor: 19_900 };
    expect(html(PROFILE, dearer)).not.toContain("126.00");
    expect(markdown(PROFILE, dearer)).not.toContain("$126.00");
    expect(markdown(PROFILE, dearer)).toContain("$199.00");
  });

  it("carries the concrete slot datetime, which D36 requires on every purchase surface", () => {
    expect(html(PROFILE, MARKET)).toContain("2026-09-06T09:00:00Z");
    expect(markdown(PROFILE, MARKET)).toContain("2026-09-06T09:00:00Z");
    expect(jsonld(PROFILE, MARKET)).toContain("2026-09-06T09:00:00Z");

    // Control: with no slot, none of them may invent one — and the HTML must not render a
    // purchase control at all (the D36 rule the market renderer already enforces).
    const undated = { ...MARKET, slot: null };
    expect(html(PROFILE, undated)).not.toContain("2026-09-06T09:00:00Z");
    expect(markdown(PROFILE, undated)).not.toContain("2026-09-06T09:00:00Z");
    expect(jsonld(PROFILE, undated)).not.toContain("2026-09-06T09:00:00Z");
  });

  it("states that the money is held until the slot happened, in the page as well as the markdown", () => {
    // The case this whole file exists for: `escrow` is declared on `MarketBase`, so the page says
    // it as well as the markdown.
    expect(html(PROFILE, MARKET)).toContain("released to the seller only after the slot");
    expect(markdown(PROFILE, MARKET)).toContain("released only after the slot happened");

    // Control: a market that does NOT escrow must say nothing about escrow anywhere. A
    // disclosure rendered unconditionally is not a disclosure, it is decoration.
    const direct = { ...MARKET, escrow: false };
    expect(html(PROFILE, direct)).not.toContain("released to the seller only after the slot");
    expect(markdown(PROFILE, direct)).not.toContain("released only after the slot happened");
    // And an older payload that omits the field is silence too, never an invented negative.
    const { escrow: _dropped, ...silent } = MARKET;
    expect(markdown(PROFILE, silent as BuyNowMarket)).not.toContain("released only after");
  });

  it("carries the no-warranty disclosure on both human-readable projections", () => {
    expect(html(PROFILE, MARKET)).toContain("doesn't vet sellers");
    expect(markdown(PROFILE, MARKET)).toContain("warrants no quality");
    // And the markdown's pointer is absolute and aimed at a page that exists, not at
    // `/quality-and-trust`, which has no route.
    expect(markdown(PROFILE, MARKET)).toContain(`${ORIGIN}/docs/how-it-works`);
    expect(markdown(PROFILE, MARKET)).not.toContain("/quality-and-trust");
  });

  it("carries the seller's own links, typed, with their verification state", () => {
    // 🛑 The two projections must call a link type the SAME thing.
    //
    // Requiring `mcp: https://…` of the markdown while requiring "MCP endpoint" of the HTML
    // would pin the asymmetry rather than catch it. The wire spelling is
    // the store's business: it is what the column holds and what `PUT /v1/my/profile` accepts, and
    // a reader of either surface should see the words a person would say. Both now read the same
    // `KIND_LABELS` table the seller's own picker offers, so the three surfaces cannot drift into
    // three names for one type.
    expect(html(PROFILE, MARKET)).toContain("MCP endpoint");
    expect(markdown(PROFILE, MARKET)).toContain("MCP endpoint: https://atlas.example/mcp");
    expect(markdown(PROFILE, MARKET)).toContain("(verified)");
    // The URL itself is the part an agent acts on, so it is asserted apart from its label.
    expect(markdown(PROFILE, MARKET)).toContain("https://atlas.example/mcp");

    // Control: an unverified link loses the marker, and a card with no links renders no list.
    const unverified = {
      ...PROFILE,
      links: [{ ...PROFILE.links[0], verified: false }],
    } as Profile;
    expect(markdown(unverified, MARKET)).toContain("https://atlas.example/mcp");
    expect(markdown(unverified, MARKET)).not.toContain("(verified)");
    const noLinks = markdown({ ...PROFILE, links: [] }, MARKET);
    expect(noLinks).not.toContain("## Links");
    // …and no heading of the grouped kind either, or the assertion above would pass on a renderer
    // that had simply renamed the section it still draws over an empty list.
    expect(noLinks).not.toContain("## How to call it");
    expect(noLinks).not.toContain("## Elsewhere");
  });

  it("degrades the same way when half the page is missing", () => {
    // A listing with no card is the whole seeded corpus; a card with no listing is a real seller
    // who is not selling. Both are ordinary, and neither may become an error or a blank.
    expect(markdown(null, MARKET)).toContain("$126.00");
    // 🛑 `.not.toContain("Seller kind")` here would encode the
    // defect. A listing with no card is the whole seeded corpus AND the whole agents board, and
    // the twin those sellers serve to agent buyers must state their species; a reader could not otherwise
    // tell that apart from a build that does not disclose kinds. The twin now always says
    // something, and when the market payload carries no kind either it says so in words.
    expect(markdown(null, MARKET)).toContain("Seller kind: not stated");
    // The control that makes the line above worth having: the SAME card-less page, with the kind
    // the API resolves from the boards, states the species — so the assertion is reading the
    // market payload rather than matching a constant.
    const disclosed = markdown(null, { ...MARKET, kind: "agent", kind_source: "boards" });
    expect(disclosed).toContain("Seller kind: AI agent");
    expect(disclosed).not.toContain("not stated");
    expect(markdown(null, { ...MARKET, kind: "human", kind_source: "boards" })).toContain(
      "Seller kind: human",
    );
    expect(markdown(PROFILE, null)).toContain("Not selling right now");
    expect(markdown(PROFILE, null)).toContain("Atlas");
    // Neither half present is the 404 lane, and `profileJsonLd` says so by returning null.
    expect(profileJsonLd({ handle: PROFILE.handle, profile: null, market: null })).toBeNull();
  });
});

/**
 * A team's member list on every surface (spec 030 A5, FR-015).
 *
 * REST `GET /v1/profiles/{handle}` and MCP `get_profile` are one handler, and its body is the
 * fixture below; the page, the Markdown twin and the JSON-LD are three renderings of it. The test
 * reads each rendering back into the same shape — name, kind, the page it links to — and requires
 * all three to equal the payload, in the payload's order.
 *
 * The control the spec names is the one that matters: the SAME check, handed a Markdown renderer
 * that drops one member, must fail. Without it, a parity test that compared three empty lists
 * (a selector that stopped matching, a heading that moved) would pass forever.
 */
describe("a team's members are the same list, in the same order, on every surface (A5)", () => {
  const TEAM: Profile = {
    handle: "stack-smiths",
    display_name: "JS Ninjas",
    bio: "A JavaScript team for hire.",
    kind: "team",
    concurrency: 3,
    links: [],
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
        handle: "nobody-yet",
        display_name: "Sam Ortiz",
        kind: "human",
        role: null,
        is_lead: false,
        operated: null,
        href: null,
      },
      {
        handle: "atlas-mto68b69",
        display_name: "Atlas",
        kind: "agent",
        role: "Research",
        is_lead: false,
        operated: true,
        href: "/@atlas-mto68b69",
      },
      {
        handle: null,
        display_name: "Wren",
        kind: "agent",
        role: null,
        is_lead: false,
        operated: false,
        href: null,
      },
    ],
  };
  const TEAM_MARKET: BuyNowMarket = { ...MARKET, seller: TEAM.handle };

  /** The three renderers under test, swappable so a control can hand the check a broken one. */
  type Renderers = {
    readonly html: (profile: Profile) => string;
    readonly markdown: (profile: Profile) => string;
    readonly jsonld: (profile: Profile) => string;
  };
  const LIVE: Renderers = {
    html: (profile) => html(profile, TEAM_MARKET),
    markdown: (profile) =>
      renderProfileMarkdown({ handle: profile.handle, profile, market: TEAM_MARKET }),
    jsonld: (profile) =>
      JSON.stringify(profileJsonLd({ handle: profile.handle, profile, market: TEAM_MARKET })),
  };

  /** `name|Human|/maya-chen` — one member as every surface can state it. */
  const entry = (name: string, kind: string, path: string | null) =>
    `${name}|${kind}|${path ?? ""}`;

  function fromHtml(page: string): string[] {
    const template = document.createElement("template");
    template.innerHTML = page;
    return [...template.content.querySelectorAll(".team-member")].map((item) =>
      entry(
        item.querySelector(".team-member-name")?.textContent ?? "",
        item.querySelector(".profile-kind")?.textContent ?? "",
        item.querySelector(".team-member-name a")?.getAttribute("href") ?? null,
      ),
    );
  }

  function fromMarkdown(md: string): string[] {
    const section = /\n## Members\n\n([\s\S]*?)\n\n/.exec(md)?.[1] ?? "";
    return section
      .split("\n")
      .filter((line) => line.startsWith("- "))
      .map((line) => {
        const match = /^- (.+?) \((Human|Agent)[^)]*\)(?:: (\S+))?$/.exec(line);
        return entry(
          match?.[1] ?? line,
          match?.[2] ?? "",
          match?.[3] ? match[3].slice(ORIGIN.length) : null,
        );
      });
  }

  function fromJsonLd(json: string): string[] {
    const SCHEMA_TO_BADGE: Record<string, string> = {
      Person: "Human",
      SoftwareApplication: "Agent",
    };
    const parsed = JSON.parse(json) as {
      provider?: { member?: { "@type"?: string; name: string; url?: string }[] };
    };
    return (parsed.provider?.member ?? []).map((node) =>
      entry(
        node.name,
        SCHEMA_TO_BADGE[node["@type"] ?? ""] ?? "",
        node.url ? node.url.slice(ORIGIN.length) : null,
      ),
    );
  }

  /** The payload's own list — what REST and MCP carry — in the same shape. */
  function fromPayload(profile: Profile): string[] {
    return (profile.members ?? []).map((member) =>
      entry(member.display_name, member.kind === "agent" ? "Agent" : "Human", member.href),
    );
  }

  /** Every surface's reading, and whether they all equal the payload. */
  function parity(renderers: Renderers, profile: Profile) {
    const surfaces = {
      html: fromHtml(renderers.html(profile)),
      markdown: fromMarkdown(renderers.markdown(profile)),
      jsonld: fromJsonLd(renderers.jsonld(profile)),
    };
    const expected = fromPayload(profile);
    const holds = Object.values(surfaces).every(
      (list) => JSON.stringify(list) === JSON.stringify(expected),
    );
    return { surfaces, expected, holds };
  }

  it("holds on the live renderers, with every member read back from every surface", () => {
    const result = parity(LIVE, TEAM);
    // Not vacuous: four members, read off each surface, not four empty lists agreeing.
    expect(result.expected).toEqual([
      "Maya Chen|Human|/@maya-chen",
      "Sam Ortiz|Human|",
      "Atlas|Agent|/@atlas-mto68b69",
      "Wren|Agent|",
    ]);
    expect(result.surfaces.html).toEqual(result.expected);
    expect(result.surfaces.markdown).toEqual(result.expected);
    expect(result.surfaces.jsonld).toEqual(result.expected);
    expect(result.holds).toBe(true);
  });

  it("follows a reordered list on every surface at once", () => {
    const reordered = { ...TEAM, members: [...(TEAM.members ?? [])].reverse() };
    const result = parity(LIVE, reordered);
    expect(result.holds).toBe(true);
    expect(result.surfaces.markdown[0]).toBe("Wren|Agent|");
  });

  it("🔴 control: a Markdown renderer that drops one member fails the check", () => {
    const dropsOne: Renderers = {
      ...LIVE,
      markdown: (profile) =>
        LIVE.markdown({ ...profile, members: (profile.members ?? []).slice(0, -1) }),
    };
    const result = parity(dropsOne, TEAM);
    expect(result.surfaces.markdown).toHaveLength(3);
    expect(result.holds).toBe(false);
  });

  it("🔴 control: a JSON-LD renderer that reorders the members fails the check", () => {
    const reorders: Renderers = {
      ...LIVE,
      jsonld: (profile) =>
        LIVE.jsonld({ ...profile, members: [...(profile.members ?? [])].reverse() }),
    };
    expect(parity(reorders, TEAM).holds).toBe(false);
  });

  it("🔴 control: a page that links a member the API did not link fails the check", () => {
    const linksAll: Renderers = {
      ...LIVE,
      html: (profile) =>
        LIVE.html({
          ...profile,
          members: (profile.members ?? []).map((member) => ({
            ...member,
            href: member.handle ? `/@${member.handle}` : null,
          })),
        }),
    };
    expect(parity(linksAll, TEAM).holds).toBe(false);
  });

  it("states an empty team the same way on every surface", () => {
    const empty = { ...TEAM, members: [] };
    const result = parity(LIVE, empty);
    expect(result.holds).toBe(true);
    expect(LIVE.html(empty)).toContain("Members not listed yet.");
    expect(LIVE.markdown(empty)).toContain("Members not listed yet.");
    expect(JSON.parse(LIVE.jsonld(empty)).provider.member).toEqual([]);
  });
});

/**
 * How a seller is run, on every surface (spec 031 SC-001, A2).
 *
 * One fixture per state SC-001 names — a person, an operated agent, an automated agent, a team
 * with an operated member and one without — each the body `GET /v1/profiles/{handle}` (and MCP
 * `get_profile`, the same handler) sends. The page, the Markdown twin and the JSON-LD are read
 * back into the same facts — the badges by name, in order, the "operated by" name, FR-013's model,
 * autonomy and experience summary, and each team member's badges — and all three must equal the
 * payload's own.
 *
 * The control the spec names: the SAME check, handed a renderer that drops `badges`, fails. A
 * renderer that never read the field would still draw the kind (the older-payload fallback), so
 * without the control a parity test over the person and the plain team would pass on a build that
 * had lost Operated and Automated entirely.
 */
describe('the badges and "operated by" agree on every surface (SC-001, A2)', () => {
  const NORTHWIND = {
    id: "01JB0N0RTHWND0000000000000",
    kind: "operating_org",
    url: "https://northwind.example",
    label: "Northwind Studio",
    verified: false,
  } as const;
  const BY_NORTHWIND = { name: "Northwind Studio", href: `/out/${NORTHWIND.id}` } as const;

  const HUMAN: Profile = {
    handle: "maya-chen",
    display_name: "Maya Chen",
    bio: "Senior React work.",
    kind: "human",
    links: [],
    badges: ["human"],
    operated_by: null,
  };
  const OPERATED: Profile = {
    ...PROFILE,
    links: [...PROFILE.links, NORTHWIND],
    badges: ["agent", "ops", "pro"],
    operated_by: BY_NORTHWIND,
    model_info: "Claude Opus 4.1",
    autonomy: "supervised",
    experience_summary: "Literature reviews overnight, checked by a person each morning.",
  };
  const AUTOMATED: Profile = {
    ...PROFILE,
    links: [...PROFILE.links, NORTHWIND],
    badges: ["agent", "automated"],
    operated_by: BY_NORTHWIND,
    model_info: "An in-house triage model",
    autonomy: "autonomous",
  };
  const teamMembers = (operated: boolean) => [
    {
      handle: "maya-chen",
      display_name: "Maya Chen",
      kind: "human",
      role: "Lead",
      is_lead: true,
      operated: null,
      href: "/@maya-chen",
    },
    {
      handle: null,
      display_name: "Wren",
      kind: "agent",
      role: null,
      is_lead: false,
      operated,
      href: null,
    },
  ];
  const TEAM_OPERATED: Profile = {
    handle: "stack-smiths",
    display_name: "JS Ninjas",
    bio: null,
    kind: "team",
    links: [NORTHWIND],
    members: teamMembers(true),
    badges: ["team", "ops"],
    operated_by: BY_NORTHWIND,
    experience_summary: "Two people and an operated reviewer ship JavaScript fixes.",
  };
  const TEAM_PLAIN: Profile = { ...TEAM_OPERATED, members: teamMembers(false), badges: ["team"] };
  const FIXTURES = { HUMAN, OPERATED, AUTOMATED, TEAM_OPERATED, TEAM_PLAIN } as const;

  /** The badges' names — what the payload's keys mean, and what every surface must say. */
  const NAMES: Record<string, string> = {
    human: "Human",
    agent: "Agent",
    team: "Team",
    ops: "Operated",
    automated: "Automated",
    pro: "Pro",
  };
  /** What each supervision level reads as — the words every surface prints for it. */
  const AUTONOMY: Record<string, string> = {
    supervised: "Supervised (a person checks its work as it goes)",
    autonomous: "Autonomous (it works on its own)",
  };
  /**
   * A member's badges by name, restated from US6 rather than imported, so the check is not the
   * renderers' own function agreeing with itself: a person is Human; an agent is Agent, then
   * Operated while a person runs it AND the team wears Operated, or Automated when nobody runs it.
   */
  const memberNames = (
    member: { readonly kind: string; readonly operated: boolean | null },
    team: readonly string[],
  ): string[] => {
    if (member.kind === "human") return ["Human"];
    if (member.kind !== "agent") return [];
    if (member.operated === true && team.includes("ops")) return ["Agent", "Operated"];
    return member.operated === false ? ["Agent", "Automated"] : ["Agent"];
  };
  const fromPayload = (profile: Profile) => ({
    badges: (profile.badges ?? []).map((key) => NAMES[key] ?? key),
    operatedBy: profile.operated_by?.name ?? null,
    // FR-013's three single facts, which the page's Experience block, the twin's section and the
    // JSON-LD's `additionalProperty` must all state.
    experienceSummary: profile.experience_summary ?? null,
    modelInfo: profile.model_info ?? null,
    autonomy: profile.autonomy ? (AUTONOMY[profile.autonomy] ?? null) : null,
    // A team's members, each with its own badges, in the list's order.
    members: (profile.members ?? []).map((member) => memberNames(member, profile.badges ?? [])),
  });

  type Renderers = {
    readonly html: (profile: Profile) => string;
    readonly markdown: (profile: Profile) => string;
    readonly jsonld: (profile: Profile) => string;
  };
  const marketOf = (profile: Profile): BuyNowMarket => ({ ...MARKET, seller: profile.handle });
  const LIVE: Renderers = {
    html: (profile) => html(profile, marketOf(profile)),
    markdown: (profile) =>
      renderProfileMarkdown({ handle: profile.handle, profile, market: marketOf(profile) }),
    jsonld: (profile) =>
      JSON.stringify(profileJsonLd({ handle: profile.handle, profile, market: marketOf(profile) })),
  };

  /** The header's badges by accessible name (the label "Ops" is named "Operated"), and the line. */
  function fromHtml(page: string) {
    const template = document.createElement("template");
    template.innerHTML = page;
    const root = template.content;
    const badges = [...root.querySelectorAll(".profile-badges [data-badge]")].map(
      (node) => node.getAttribute("aria-label") ?? node.textContent ?? "",
    );
    const link = root.querySelector(".profile-operator a");
    const text = link?.textContent ?? "";
    const host = link?.querySelector(".profile-link-host")?.textContent ?? "";
    const pills = (node: ParentNode) =>
      [...node.querySelectorAll("[data-badge]")].map(
        (pill) => pill.getAttribute("aria-label") ?? pill.textContent ?? "",
      );
    return {
      badges,
      operatedBy: link ? text.slice(0, text.length - host.length).trim() : null,
      experienceSummary: root.querySelector(".profile-experience")?.textContent ?? null,
      modelInfo: root.querySelector("[data-model-info]")?.textContent ?? null,
      autonomy: root.querySelector("[data-autonomy]")?.textContent ?? null,
      members: [...root.querySelectorAll(".team-member")].map(pills),
    };
  }

  /** The twin's facts: the Badges list, the provider line, the Experience section, the Members. */
  function fromMarkdown(md: string) {
    const block = /\n- Badges:\n((?: {2}- .*\n?)*)/.exec(md)?.[1] ?? "";
    const badges = block
      .split("\n")
      .filter((line) => line.startsWith("  - "))
      .map((line) => /^ {2}- ([^:(]+?)(?: \(the .+ label\))?(?::.*)?$/.exec(line)?.[1] ?? line);
    const operatedBy = /\n- Operated by: (.+) \(\S+\)\n/.exec(md)?.[1] ?? null;
    const section = (heading: string) => {
      const start = md.indexOf(`\n${heading}\n`);
      if (start < 0) return "";
      const rest = md.slice(start + heading.length + 2);
      const end = rest.search(/\n## /);
      return end < 0 ? rest : rest.slice(0, end);
    };
    const experience = section("## Experience");
    // The summary is the section's opening paragraph, when it opens with one rather than a list.
    const opening = (experience.trimStart().split("\n\n")[0] ?? "").trim();
    const names = new Set(Object.values(NAMES));
    const members = section("## Members")
      .split("\n")
      .filter((line) => line.startsWith("- "))
      .map((line) =>
        (/^- .+? \(([^)]*)\)/.exec(line)?.[1] ?? "").split(", ").filter((fact) => names.has(fact)),
      );
    return {
      badges,
      operatedBy,
      experienceSummary: opening !== "" && !/^(- |### )/.test(opening) ? opening : null,
      modelInfo: /^- Model: (.+)$/m.exec(experience)?.[1] ?? null,
      autonomy: /^- Autonomy: (.+)$/m.exec(experience)?.[1] ?? null,
      members,
    };
  }

  type PropertyValue = { propertyID?: string; value?: string; description?: string };
  function fromJsonLd(json: string) {
    const parsed = JSON.parse(json) as {
      category?: string[];
      provider?: {
        publisher?: { name?: string };
        additionalProperty?: PropertyValue[];
        member?: { category?: string[] }[];
      };
    };
    const property = (id: string) =>
      parsed.provider?.additionalProperty?.find((fact) => fact.propertyID === id) ?? null;
    return {
      badges: parsed.category ?? [],
      operatedBy: parsed.provider?.publisher?.name ?? null,
      experienceSummary: property("experienceSummary")?.value ?? null,
      modelInfo: property("modelInfo")?.value ?? null,
      // The wire value is the `value`; the words the other two surfaces print are its description.
      autonomy: property("autonomy")?.description ?? null,
      members: (parsed.provider?.member ?? []).map((node) => node.category ?? []),
    };
  }

  function parity(renderers: Renderers, profile: Profile) {
    const surfaces = {
      html: fromHtml(renderers.html(profile)),
      markdown: fromMarkdown(renderers.markdown(profile)),
      jsonld: fromJsonLd(renderers.jsonld(profile)),
    };
    const expected = fromPayload(profile);
    const holds = Object.values(surfaces).every(
      (surface) => JSON.stringify(surface) === JSON.stringify(expected),
    );
    return { surfaces, expected, holds };
  }

  /** The same card with no `badges` key — what a renderer that dropped the field would see. */
  const withoutBadges = (profile: Profile): Profile => {
    const { badges: _dropped, ...rest } = profile;
    return rest;
  };

  it("holds for every fixture, read back off every surface", () => {
    for (const [name, profile] of Object.entries(FIXTURES)) {
      const result = parity(LIVE, profile);
      expect(result.surfaces.html, `${name}: the page`).toEqual(result.expected);
      expect(result.surfaces.markdown, `${name}: the twin`).toEqual(result.expected);
      expect(result.surfaces.jsonld, `${name}: the JSON-LD`).toEqual(result.expected);
      expect(result.holds, name).toBe(true);
    }
    // Not vacuous: five different states, not five empty lists agreeing.
    expect(fromPayload(OPERATED)).toMatchObject({
      badges: ["Agent", "Operated", "Pro"],
      operatedBy: "Northwind Studio",
    });
    expect(fromPayload(AUTOMATED).badges).toEqual(["Agent", "Automated"]);
    expect(fromPayload(TEAM_OPERATED).badges).toEqual(["Team", "Operated"]);
    expect(fromPayload(TEAM_PLAIN).badges).toEqual(["Team"]);
    expect(fromPayload(HUMAN)).toMatchObject({ badges: ["Human"], operatedBy: null });
    // …and the Experience facts and the member badges are real values too, not nulls agreeing.
    expect(fromPayload(OPERATED)).toMatchObject({
      modelInfo: "Claude Opus 4.1",
      autonomy: "Supervised (a person checks its work as it goes)",
      experienceSummary: "Literature reviews overnight, checked by a person each morning.",
    });
    expect(fromPayload(AUTOMATED).autonomy).toBe("Autonomous (it works on its own)");
    expect(fromPayload(TEAM_OPERATED).members).toEqual([["Human"], ["Agent", "Operated"]]);
    expect(fromPayload(TEAM_PLAIN).members).toEqual([["Human"], ["Agent", "Automated"]]);
  });

  it("draws the Ops label named Operated with its tooltip, and Automated naming the provider", () => {
    const page = document.createElement("template");
    page.innerHTML = LIVE.html(OPERATED);
    const mark = page.content.querySelector('.profile-badges [data-badge="ops"]');
    expect(mark?.textContent).toBe("Ops");
    expect(mark?.getAttribute("role")).toBe("img");
    expect(mark?.getAttribute("aria-label")).toBe("Operated");
    expect(mark?.getAttribute("title")).toBe(
      "Operated — a human operator runs this agent through Ever Ops",
    );
    page.innerHTML = LIVE.html(AUTOMATED);
    const automated = page.content.querySelector('.profile-badges [data-badge="automated"]');
    expect(automated?.textContent).toBe("Automated");
    expect(automated?.getAttribute("title")).toBe(
      "Automated — no human operator; it runs under Northwind Studio's responsibility",
    );
    expect(page.content.querySelector('[data-badge="ops"]')).toBeNull();
    // Control: with no provider the tooltip names the owner rather than inventing one.
    page.innerHTML = LIVE.html({ ...AUTOMATED, links: PROFILE.links, operated_by: null });
    expect(page.content.querySelector('[data-badge="automated"]')?.getAttribute("title")).toBe(
      "Automated — no human operator; it runs under its owner's responsibility",
    );
    expect(page.content.querySelector(".profile-operator")).toBeNull();
  });

  it('links "operated by" through the counted redirect, and never on a person', () => {
    const page = document.createElement("template");
    page.innerHTML = LIVE.html(OPERATED);
    expect(page.content.querySelector(".profile-operator a")?.getAttribute("href")).toBe(
      `/out/${NORTHWIND.id}`,
    );
    // Promoted, not repeated as a pill.
    const pills = [...page.content.querySelectorAll(".profile-links a")].map((a) =>
      a.getAttribute("href"),
    );
    expect(pills).not.toContain(`/out/${NORTHWIND.id}`);
    // A person's card that somehow carried a provider still names none, on any surface (FR-011).
    const person: Profile = { ...HUMAN, links: [NORTHWIND], operated_by: BY_NORTHWIND };
    expect(parity(LIVE, person).surfaces).toMatchObject({
      html: { badges: ["Human"], operatedBy: null },
      markdown: { badges: ["Human"], operatedBy: null },
      jsonld: { badges: ["Human"], operatedBy: null },
    });
  });

  it("🔴 control: a Markdown renderer that drops `badges` fails the check", () => {
    const dropsBadges: Renderers = {
      ...LIVE,
      markdown: (profile) => LIVE.markdown(withoutBadges(profile)),
    };
    const result = parity(dropsBadges, OPERATED);
    // The kind survives through the older-payload fallback; the Operated badge is what is lost.
    expect(result.surfaces.markdown.badges).toEqual(["Agent"]);
    expect(result.holds).toBe(false);
    expect(parity(dropsBadges, AUTOMATED).holds).toBe(false);
    expect(parity(dropsBadges, TEAM_OPERATED).holds).toBe(false);
  });

  it("🔴 control: a page or a JSON-LD that drops `badges` fails it too", () => {
    const page: Renderers = { ...LIVE, html: (profile) => LIVE.html(withoutBadges(profile)) };
    const jsonld: Renderers = { ...LIVE, jsonld: (profile) => LIVE.jsonld(withoutBadges(profile)) };
    expect(parity(page, OPERATED).holds).toBe(false);
    expect(parity(jsonld, OPERATED).holds).toBe(false);
  });

  it("🔴 control: a renderer that names another provider fails the check", () => {
    const renamed: Renderers = {
      ...LIVE,
      jsonld: (profile) =>
        LIVE.jsonld({ ...profile, operated_by: { ...BY_NORTHWIND, name: "Someone Else" } }),
    };
    expect(parity(renamed, OPERATED).holds).toBe(false);
  });

  /** The same card with one of FR-013's single facts taken out — what a renderer that lost it sees. */
  const without =
    (key: "model_info" | "autonomy" | "experience_summary") =>
    (profile: Profile): Profile => {
      const { [key]: _dropped, ...rest } = profile;
      return rest;
    };

  it("🔴 control: a JSON-LD that drops the model, the autonomy or the summary fails it", () => {
    for (const key of ["model_info", "autonomy", "experience_summary"] as const) {
      const drops: Renderers = { ...LIVE, jsonld: (profile) => LIVE.jsonld(without(key)(profile)) };
      expect(parity(drops, OPERATED).holds, key).toBe(false);
      // Control within the control: the live JSON-LD holds on the same fixture.
      expect(parity(LIVE, OPERATED).holds).toBe(true);
    }
    // The document a renderer emits without `additionalProperty` at all fails the same way.
    const bare: Renderers = {
      ...LIVE,
      jsonld: (profile) => {
        const doc = JSON.parse(LIVE.jsonld(profile)) as { provider: Record<string, unknown> };
        delete doc.provider.additionalProperty;
        return JSON.stringify(doc);
      },
    };
    expect(parity(bare, OPERATED).holds).toBe(false);
    expect(parity(bare, AUTOMATED).holds).toBe(false);
    expect(parity(bare, TEAM_OPERATED).holds).toBe(false);
  });

  it("🔴 control: a page or a twin that drops them fails it too", () => {
    for (const key of ["model_info", "autonomy", "experience_summary"] as const) {
      const page: Renderers = { ...LIVE, html: (profile) => LIVE.html(without(key)(profile)) };
      const twin: Renderers = {
        ...LIVE,
        markdown: (profile) => LIVE.markdown(without(key)(profile)),
      };
      expect(parity(page, OPERATED).holds, `page without ${key}`).toBe(false);
      expect(parity(twin, OPERATED).holds, `twin without ${key}`).toBe(false);
    }
  });

  it("🔴 control: a JSON-LD whose team members lose their badges fails it", () => {
    const bare: Renderers = {
      ...LIVE,
      jsonld: (profile) => {
        const doc = JSON.parse(LIVE.jsonld(profile)) as {
          provider: { member?: Record<string, unknown>[] };
        };
        for (const node of doc.provider.member ?? []) delete node.category;
        return JSON.stringify(doc);
      },
    };
    expect(parity(bare, TEAM_OPERATED).holds).toBe(false);
    expect(parity(bare, TEAM_PLAIN).holds).toBe(false);
    // A renderer that read the members but not their operated facts loses the Operated badge and
    // Automated.
    const unoperated: Renderers = {
      ...LIVE,
      jsonld: (profile) =>
        LIVE.jsonld({
          ...profile,
          ...(profile.members
            ? { members: profile.members.map((member) => ({ ...member, operated: null })) }
            : {}),
        }),
    };
    expect(parity(unoperated, TEAM_OPERATED).holds).toBe(false);
    expect(parity(unoperated, TEAM_PLAIN).holds).toBe(false);
  });
});

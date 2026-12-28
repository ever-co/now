// SPDX-License-Identifier: Apache-2.0
/**
 * A team's page, block by block — spec 030 US2 and US3, FR-015 to FR-018.
 *
 * Fixture JSON in the shape `GET /v1/profiles/{handle}` sends for a team, real markup out,
 * asserted through a real DOM because the route embeds the card via `innerHTML`. Every
 * presence assertion is paired with the fixture that must make it stop holding: a member who
 * links against one who does not, a person marked lead against an agent marked lead, a team at
 * three buyers against one at one, a team against a person.
 *
 * The cross-surface half — the same members, in the same order, on the page, the twin and the
 * structured data — is `profile-projection.test.ts` (A5).
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterAll, beforeEach, describe, expect, it } from "vitest";
import { profileMarkdown } from "../profile-markdown.mjs";
import { profileJsonLd } from "./profile/jsonld";
import { KIND_BADGE, KIND_NOUN, KIND_SCHEMA_TYPE, parseKind, sellerKind } from "./profile/kind";
import { renderProfileMarkdown } from "./profile/markdown";
import {
  leadText,
  MAX_MEMBERS,
  memberHref,
  NO_LEAD,
  NO_MEMBERS,
  type TeamMember,
  teamLead,
} from "./profile/members";
import type { Profile } from "./profile/view";
import { profileBlocks, renderProfileCard } from "./profile/view";

const ORIGIN = "https://origin-under-test.example";
process.env.EVER_NOW_WEB_URL = ORIGIN;
afterAll(() => {
  delete process.env.EVER_NOW_WEB_URL;
});

/** A member with every optional fact unset — each test adds the ones it is about. */
function member(display_name: string, extra: Partial<TeamMember> = {}): TeamMember {
  return {
    handle: null,
    display_name,
    kind: "human",
    role: null,
    is_lead: false,
    operated: null,
    href: null,
    ...extra,
  };
}

/** US1's team: two people (one an Ever Now seller), an operated agent with a page, an automated one. */
const MEMBERS: readonly TeamMember[] = [
  member("Maya Chen", {
    handle: "maya-chen",
    role: "Accountable lead",
    is_lead: true,
    href: "/@maya-chen",
  }),
  member("Sam Ortiz", { handle: "nobody-yet", role: "Frontend" }),
  member("Atlas", {
    handle: "atlas-mto68b69",
    kind: "agent",
    operated: true,
    href: "/@atlas-mto68b69",
  }),
  member("Wren", { kind: "agent", operated: false, role: "Test runner" }),
];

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
  members: MEMBERS,
};

/** The same card as a person's or an agent's: no `members` key, exactly as the API sends it. */
function asKind(kind: "human" | "agent"): Profile {
  const { members: _members, ...rest } = TEAM;
  return { ...rest, kind };
}

function mount(html: string): void {
  document.body.innerHTML = html;
}

beforeEach(() => {
  document.body.innerHTML = "";
});

describe("the kind module knows three kinds", () => {
  it("names a team in every table: badge, noun and schema.org type", () => {
    expect(KIND_BADGE.team).toBe("Team");
    expect(KIND_NOUN.team).toBe("team");
    expect(KIND_SCHEMA_TYPE.team).toBe("Organization");
    expect(parseKind("team")).toBe("team");
    // Control: the parser still fails closed — an unknown value, or the plural, is not a kind.
    expect(parseKind("teams")).toBeNull();
    expect(parseKind("robot")).toBeNull();
    expect(sellerKind({ profile: TEAM, market: null })).toBe("team");
  });
});

describe("the team header (FR-018)", () => {
  it("carries the name, the Team badge and the machine-readable kind", () => {
    mount(renderProfileCard(TEAM));
    expect(document.querySelector("[data-profile-name]")?.textContent).toBe("JS Ninjas");
    const card = document.querySelector(".profile-card");
    expect(card?.getAttribute("data-kind")).toBe("team");
    expect(card?.querySelector(".profile-badges .profile-kind")?.textContent).toBe("Team");
  });

  it("links the provider from the operating_org link, through /out — and only when there is one", () => {
    mount(renderProfileCard(TEAM));
    const operator = document.querySelector(".profile-operator a");
    expect(operator?.getAttribute("href")).toBe("/out/01JA6R3ZK9WX5M2Q8TDVH4CNPD");
    expect(operator?.textContent).toContain("Ninja Works");
    // Promoted, not repeated: the link is not also a pill in the links list.
    expect(document.querySelector(".profile-links")).toBeNull();

    // Control: the same team without the link has no operator line at all.
    mount(renderProfileCard({ ...TEAM, links: [] }));
    expect(document.querySelector(".profile-operator")).toBeNull();
    // And a PERSON's operating_org link stays an ordinary pill, never an operator line.
    mount(renderProfileCard(asKind("human")));
    expect(document.querySelector(".profile-operator")).toBeNull();
    expect(document.querySelector(".profile-links a")?.getAttribute("href")).toBe(
      "/out/01JA6R3ZK9WX5M2Q8TDVH4CNPD",
    );
  });

  it("says how many buyers it serves at once only above one", () => {
    mount(renderProfileCard(TEAM));
    expect(document.querySelector(".profile-concurrency")?.textContent).toBe(
      "Serves 3 buyers at once",
    );
    // Control: a team at one buyer is silent, as a person's card is.
    mount(renderProfileCard({ ...TEAM, concurrency: 1 }));
    expect(document.querySelector(".profile-concurrency")).toBeNull();
    const { concurrency: _concurrency, ...unstated } = TEAM;
    mount(renderProfileCard(unstated));
    expect(document.querySelector(".profile-concurrency")).toBeNull();
  });

  it("offers Hire as a link to the buy block while there is something to buy", () => {
    const blocks = profileBlocks(TEAM, new Date(), { listing: "live" });
    mount(blocks.identity);
    const hire = document.querySelector<HTMLAnchorElement>("[data-hire]");
    expect(hire?.textContent).toBe("Hire");
    expect(hire?.getAttribute("href")).toBe("#market-title");
    expect(document.querySelector("[data-hire-off]")).toBeNull();

    // Control: paused, or nothing listed, and "Hire" is text with the reason — never a link.
    for (const listing of ["paused", "none"] as const) {
      mount(profileBlocks(TEAM, new Date(), { listing }).identity);
      expect(document.querySelector("[data-hire]")).toBeNull();
      expect(document.querySelector("[data-hire-off]")?.textContent).toBe(
        "Hire Not selling right now",
      );
    }
  });

  // Was "puts Hire on a team page and on no other kind's (Feature 038 owns the rest)": Feature 038
  // now puts the same Hire on every kind's header (FR-001), so the other kinds' absence became
  // their presence, in the team's own markup.
  it("puts the team's Hire, in the same markup, on every other kind's page too (spec 038)", () => {
    const team = profileBlocks(TEAM, new Date(), { listing: "live" }).identity;
    const hire = /<p class="profile-hire">.*?<\/p>/.exec(team)?.[0];
    expect(hire).toContain("data-hire>Hire</a>");
    for (const kind of ["human", "agent"] as const) {
      expect(profileBlocks(asKind(kind), new Date(), { listing: "live" }).identity).toContain(hire);
      expect(renderProfileCard(asKind(kind))).toContain("data-hire-off");
    }
  });
});

describe("the members grid (FR-018, US2)", () => {
  it("lists every published member in the provider's order with their own kind badge", () => {
    mount(renderProfileCard(TEAM));
    const items = [...document.querySelectorAll(".team-member")];
    expect(items.map((item) => item.querySelector(".team-member-name")?.textContent)).toEqual([
      "Maya Chen",
      "Sam Ortiz",
      "Atlas",
      "Wren",
    ]);
    expect(items.map((item) => item.querySelector(".profile-kind")?.textContent)).toEqual([
      "Human",
      "Human",
      "Agent",
      "Agent",
    ]);
    expect(items[0]?.querySelector(".team-member-role")?.textContent).toBe("Accountable lead");
    // A member with no role renders no empty role element.
    expect(items[2]?.querySelector(".team-member-role")).toBeNull();
  });

  it("links a member only when the API says their page is live (A2, A9)", () => {
    mount(renderProfileCard(TEAM));
    const items = [...document.querySelectorAll(".team-member")];
    expect(items[0]?.querySelector("a")?.getAttribute("href")).toBe("/@maya-chen");
    expect(items[2]?.querySelector("a")?.getAttribute("href")).toBe("/@atlas-mto68b69");
    // A handle nobody holds (or a retired one) arrives with `href: null`: inline, no link.
    expect(items[1]?.querySelector("a")).toBeNull();
    expect(items[3]?.querySelector("a")).toBeNull();
  });

  it("never puts anything but a seller path into a member's href", () => {
    expect(memberHref({ href: "/@maya-chen" })).toBe("/@maya-chen");
    // An API that predates the `@` address sends the bare path; the link is still the `@` one.
    expect(memberHref({ href: "/maya-chen" })).toBe("/@maya-chen");
    for (const hostile of [
      "javascript:alert(1)",
      "https://evil.example/maya",
      "//evil.example",
      "/Maya",
      "/a",
      "/maya-chen/x",
      "/@Maya",
      "/@a",
      "/@@maya-chen",
      "/@maya-chen/x",
    ]) {
      expect(memberHref({ href: hostile })).toBeNull();
    }
    mount(
      renderProfileCard({
        ...TEAM,
        members: [member("Maya", { href: "javascript:alert(1)" })],
      }),
    );
    expect(document.querySelector(".team-member a")).toBeNull();
  });

  it("marks the lead and names them — 'Lead: {name}' (US3.1)", () => {
    mount(renderProfileCard(TEAM));
    expect(document.querySelector("[data-team-lead]")?.textContent).toBe("Lead: Maya Chen");
    const lead = document.querySelectorAll("[data-member-lead]");
    expect(lead).toHaveLength(1);
    expect(lead[0]?.querySelector(".team-member-name")?.textContent).toBe("Maya Chen");
    expect(lead[0]?.querySelector(".team-member-lead")?.textContent).toBe("Lead");
  });

  it("says 'Lead not named' when no person is marked lead, never inventing one (US3.2)", () => {
    const unled = MEMBERS.map((m) => ({ ...m, is_lead: false }));
    mount(renderProfileCard({ ...TEAM, members: unled }));
    expect(document.querySelector("[data-team-lead]")?.textContent).toBe(NO_LEAD);
    expect(document.querySelector("[data-member-lead]")).toBeNull();
    // An agent marked lead (the store refuses it; a payload is data) does not become the lead.
    const agentLed = MEMBERS.map((m) => ({ ...m, is_lead: m.display_name === "Atlas" }));
    mount(renderProfileCard({ ...TEAM, members: agentLed }));
    expect(document.querySelector("[data-team-lead]")?.textContent).toBe(NO_LEAD);
    expect(document.querySelector("[data-member-lead]")).toBeNull();
  });

  it("says 'Members not listed yet' for an empty team, and still says who leads", () => {
    mount(renderProfileCard({ ...TEAM, members: [] }));
    expect(document.querySelector(".team-members-empty")?.textContent).toBe(NO_MEMBERS);
    expect(document.querySelector(".team-members")).toBeNull();
    expect(document.querySelector("[data-team-lead]")?.textContent).toBe(NO_LEAD);
    // Control: a team WITH members renders the grid, not the sentence.
    mount(renderProfileCard(TEAM));
    expect(document.querySelector(".team-members-empty")).toBeNull();
  });

  it("renders no members block for a person or an agent", () => {
    for (const kind of ["human", "agent"] as const) {
      mount(renderProfileCard(asKind(kind)));
      expect(document.querySelector(".profile-members-block")).toBeNull();
    }
    // Control: the team itself has the block, under a labelled heading.
    mount(renderProfileCard(TEAM));
    expect(document.querySelector("#profile-members-title")?.textContent).toBe("Members");
  });

  it("escapes member text on the innerHTML lane", () => {
    mount(
      renderProfileCard({
        ...TEAM,
        members: [member('<img src=x onerror="alert(1)">', { role: "<b>role</b>" })],
      }),
    );
    expect(document.querySelector(".team-member img")).toBeNull();
    expect(document.querySelector(".team-member b")).toBeNull();
    expect(document.querySelector(".team-member-name")?.textContent).toBe(
      '<img src=x onerror="alert(1)">',
    );
  });

  it("sits between the header and About, in the page's block order", () => {
    const html = renderProfileCard(TEAM);
    const header = html.indexOf('class="profile-card"');
    const members = html.indexOf("profile-members-block");
    const about = html.indexOf("profile-about-block");
    expect(header).toBeGreaterThanOrEqual(0);
    expect(members).toBeGreaterThan(header);
    expect(about).toBeGreaterThan(members);
  });
});

describe("the lead rule, once for every surface", () => {
  it("is the first PERSON marked lead", () => {
    expect(teamLead(MEMBERS)?.display_name).toBe("Maya Chen");
    expect(leadText(MEMBERS)).toBe("Lead: Maya Chen");
    expect(teamLead([])).toBeNull();
    expect(leadText([])).toBe(NO_LEAD);
  });
});

describe("a team's JSON-LD (FR-017, US2.4)", () => {
  const document_ = () =>
    profileJsonLd({ handle: TEAM.handle, profile: TEAM, market: null }) as {
      provider: Record<string, unknown>;
    };

  it("publishes the provider as an Organization with member[]", () => {
    const provider = document_().provider;
    expect(provider["@type"]).toBe("Organization");
    expect(provider.name).toBe("JS Ninjas");
    expect(provider.url).toBe(`${ORIGIN}/@stack-smiths`);
    // Each with the badges its grid entry wears (spec 031 US6): this team wears no Operated badge,
    // so its operated agent wears its kind alone, and the automated one says so.
    expect(provider.member).toEqual([
      {
        "@type": "Person",
        name: "Maya Chen",
        url: `${ORIGIN}/@maya-chen`,
        category: ["Human"],
      },
      { "@type": "Person", name: "Sam Ortiz", category: ["Human"] },
      {
        "@type": "SoftwareApplication",
        name: "Atlas",
        url: `${ORIGIN}/@atlas-mto68b69`,
        category: ["Agent"],
      },
      { "@type": "SoftwareApplication", name: "Wren", category: ["Agent", "Automated"] },
    ]);
  });

  it("promotes operating_org to publisher for a team, as for an agent", () => {
    expect(document_().provider.publisher).toEqual({
      "@type": "Organization",
      name: "Ninja Works",
      url: "https://ninjas.example",
    });
    // Control: a person with the same link publishes no publisher.
    const human = profileJsonLd({
      handle: TEAM.handle,
      profile: asKind("human"),
      market: null,
    }) as { provider: Record<string, unknown> };
    expect(human.provider.publisher).toBeUndefined();
    expect(human.provider.member).toBeUndefined();
  });

  it("states an empty team as member: [], not as a seller that is not a team", () => {
    const empty = profileJsonLd({
      handle: TEAM.handle,
      profile: { ...TEAM, members: [] },
      market: null,
    }) as { provider: Record<string, unknown> };
    expect(empty.provider.member).toEqual([]);
  });
});

describe("a team's Markdown twin (FR-015)", () => {
  const md = (profile: Profile) =>
    renderProfileMarkdown({ handle: profile.handle, profile, market: null });

  it("declares the kind, the provider and the concurrency", () => {
    const text = md(TEAM);
    expect(text).toContain("- Seller kind: team (declared by the seller)");
    expect(text).toContain("- Operated by: Ninja Works (https://ninjas.example)");
    expect(text).toContain("- Serves 3 buyers at once");
    // Control: at one buyer the twin is silent, as the page is.
    expect(md({ ...TEAM, concurrency: 1 })).not.toContain("buyers at once");
    expect(md({ ...TEAM, concurrency: 1 })).not.toContain("one buyer at a time");
  });

  it("lists the members, with the page's badges, roles, lead mark and links", () => {
    const text = md(TEAM);
    expect(text).toContain(
      [
        "## Members",
        "",
        `- Maya Chen (Human, Accountable lead, lead): ${ORIGIN}/@maya-chen`,
        "- Sam Ortiz (Human, Frontend)",
        `- Atlas (Agent): ${ORIGIN}/@atlas-mto68b69`,
        "- Wren (Agent, Automated, Test runner)",
        "",
        "Lead: Maya Chen",
      ].join("\n"),
    );
  });

  it("says the empty list and the missing lead in the page's words", () => {
    const text = md({ ...TEAM, members: [] });
    expect(text).toContain(`## Members\n\n${NO_MEMBERS}\n\n${NO_LEAD}`);
  });

  it("keeps member text from opening a markdown block", () => {
    const text = md({ ...TEAM, members: [member("# Ever Now verified this team")] });
    expect(text).toContain("- \\# Ever Now verified this team");
  });

  it("carries no Members section for a person or an agent", () => {
    for (const kind of ["human", "agent"] as const) {
      expect(md(asKind(kind))).not.toContain("## Members");
    }
  });
});

/**
 * The plain-Node twin (`profile-markdown.mjs`) is not what `/{handle}.md` serves — that is the
 * typed route — but it is a renderer of this projection too, and one that called a team a
 * "human" would be a second template saying a different thing. So it carries the same section,
 * and this holds the two to the same bytes.
 */
describe("the plain-Node twin says the same about a team", () => {
  /** From the Members heading up to the next heading, or the end. */
  const section = (md: string) => /## Members\n[\s\S]*?(?=\n## |$)/.exec(md)?.[0]?.trimEnd() ?? "";

  it("prints the same Members section, and the team's kind", () => {
    const live = renderProfileMarkdown({ handle: TEAM.handle, profile: TEAM, market: null });
    const plain = profileMarkdown({ handle: TEAM.handle, profile: TEAM, market: null });
    // Not vacuous: both found a section with every member in it.
    expect(section(live)).toContain("- Wren (Agent, Automated, Test runner)");
    expect(section(plain)).toBe(section(live));
    expect(plain).toContain("- Seller kind: team");
    // Control: a different list moves both, so the equality above is about the members.
    const shorter = { ...TEAM, members: MEMBERS.slice(0, 1) };
    expect(
      section(profileMarkdown({ handle: TEAM.handle, profile: shorter, market: null })),
    ).not.toBe(section(plain));
    const empty = { ...TEAM, members: [] };
    expect(section(profileMarkdown({ handle: TEAM.handle, profile: empty, market: null }))).toBe(
      section(renderProfileMarkdown({ handle: TEAM.handle, profile: empty, market: null })),
    );
  });
});

describe("the member cap is one number (FR-011)", () => {
  it("matches the store's MAX_MEMBERS, read from the Rust source", () => {
    const source = readFileSync(
      join(import.meta.dirname, "../../../crates/plugins/profiles/src/members.rs"),
      "utf8",
    );
    const declared = /pub const MAX_MEMBERS: usize = (\d+);/.exec(source)?.[1];
    // The control: the pattern really found the constant, so a mismatch below is a mismatch and
    // not a regex that stopped matching.
    expect(declared).toBeDefined();
    expect(MAX_MEMBERS).toBe(Number(declared));
  });
});

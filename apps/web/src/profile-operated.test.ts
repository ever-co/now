// SPDX-License-Identifier: Apache-2.0
/**
 * How a seller is run, and what it has done, on the page, the twin and the structured data
 * (spec 031, D117).
 *
 * `profile-projection.test.ts` holds the badges and "operated by" equal across the three
 * renderings (SC-001). This file holds the parts that are not a parity question: what each badge
 * says and to whom, the member grid's rule, the row's markup and the patcher's hands-off rule, the
 * Experience block in each format, and the retired plain-Node twin printing the same bytes. Every
 * presence assertion has its control beside it.
 */

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterAll, beforeEach, describe, expect, it } from "vitest";

import { profileMarkdown } from "../profile-markdown.mjs";
import {
  automatedExplanation,
  badgeFace,
  badgeMarkdownLines,
  badgesHtml,
  cardBadges,
  memberBadges,
  OPERATED_TITLE,
} from "./profile/badges";
import { profileJsonLd } from "./profile/jsonld";
import { experienceMarkdown, renderProfileMarkdown } from "./profile/markdown";
import type { TeamMember } from "./profile/members";
import {
  monthLabel,
  operatedByFromLinks,
  periodText,
  providerOf,
  type TrackRecordEntry,
  trackEntryText,
} from "./profile/operated";
import { type Profile, renderProfileCard } from "./profile/view";

const ORIGIN = "https://origin-under-test.example";
process.env.EVER_NOW_WEB_URL = ORIGIN;
afterAll(() => {
  delete process.env.EVER_NOW_WEB_URL;
});

const NORTHWIND = {
  id: "01JB0N0RTHWND0000000000000",
  kind: "operating_org",
  url: "https://northwind.example",
  label: "Northwind Studio",
  verified: true,
} as const;

const RECORD: readonly TrackRecordEntry[] = [
  {
    project: "Billing rewrite",
    role: "Lead reviewer",
    operator: "Maya Chen",
    outcome: "Shipped on time",
    from: "2026-03",
    to: "2026-06",
  },
  { project: "Ledger audit", role: null, operator: null, outcome: null, from: "2026-08", to: null },
  { project: "Spike", from: "2026-09", to: "2026-09" },
];

/** An agent operated through Ever Ops, with everything spec 031 publishes. */
const ATLAS: Profile = {
  handle: "atlas-mto68b69",
  display_name: "Atlas",
  bio: "Runs eight research workers.",
  kind: "agent",
  links: [NORTHWIND],
  badges: ["agent", "ops"],
  operated_by: { name: "Northwind Studio", href: `/out/${NORTHWIND.id}` },
  model_info: "Claude Opus 4.1",
  autonomy: "supervised",
  skills: ["TypeScript", "Code review"],
  experience_summary: "Reviews pull requests for fintech teams.",
  track_record: RECORD,
};

/** The same agent with none of the spec 031 facts: what a card that published nothing looks like. */
const BARE: Profile = {
  handle: ATLAS.handle,
  display_name: ATLAS.display_name,
  bio: ATLAS.bio,
  kind: "agent",
  links: [NORTHWIND],
};

function mount(markup: string): DocumentFragment {
  const template = document.createElement("template");
  template.innerHTML = markup;
  return template.content;
}

describe("the badge vocabulary (FR-007, FR-009)", () => {
  it("reads the API's set in its order, dropping what this build does not know", () => {
    expect(cardBadges({ kind: "agent", badges: ["agent", "ops", "pro"] })).toEqual([
      "agent",
      "ops",
      "pro",
    ]);
    // Fail closed: an unknown value is not drawn, and a repeated one is drawn once.
    expect(
      cardBadges({ kind: "agent", badges: ["agent", "sparkle", "agent", "automated"] }),
    ).toEqual(["agent", "automated"]);
    // The API's word wins over a second reading of the card: `pro: true` beside a set without
    // Pro draws no Pro.
    expect(cardBadges({ kind: "human", badges: ["human"], pro: true })).toEqual(["human"]);
  });

  it("reads an older payload, with no badges key, as the kind and Pro it already sent", () => {
    expect(cardBadges({ kind: "agent", pro: true })).toEqual(["agent", "pro"]);
    expect(cardBadges({ kind: "team" })).toEqual(["team"]);
    // Control: a kind this build does not know is not drawn as a person.
    expect(cardBadges({ kind: "robot" })).toEqual([]);
  });

  it("names the Ops label Operated, with the tooltip verbatim", () => {
    const face = badgeFace("ops");
    expect(face.text).toBe("Ops");
    expect(face.name).toBe("Operated");
    expect(face.title).toBe("Operated — a human operator runs this agent through Ever Ops");
    expect(OPERATED_TITLE).toBe(face.title);
  });

  it("says who an automated agent runs under: its provider, or its owner", () => {
    expect(badgeFace("automated", "Northwind Studio").title).toBe(
      "Automated — no human operator; it runs under Northwind Studio's responsibility",
    );
    expect(badgeFace("automated").title).toBe(
      "Automated — no human operator; it runs under its owner's responsibility",
    );
    // The account holder is the owner in new copy, never the "Operator" that means something else.
    expect(automatedExplanation(null)).not.toMatch(/operator's/i);
  });

  it("escapes a provider's name on its way into a tooltip", () => {
    const html = badgesHtml(["agent", "automated"], {
      surface: "profile",
      provider: '"><script>alert(1)</script>',
    });
    expect(html).not.toContain("<script>");
    expect(html).toContain("&lt;script&gt;");
  });

  it("gives every badge a text alternative", () => {
    const root = mount(
      badgesHtml(["agent", "ops", "pro"], { surface: "profile" }) +
        badgesHtml(["agent", "automated"], { surface: "profile" }),
    );
    for (const pill of root.querySelectorAll("[data-badge]")) {
      const name = pill.getAttribute("aria-label") ?? pill.textContent ?? "";
      expect(name.length, pill.outerHTML).toBeGreaterThan(1);
    }
    // The letter alone is never the accessible name.
    const mark = root.querySelector('[data-badge="ops"]');
    expect(mark?.getAttribute("role")).toBe("img");
    expect(mark?.getAttribute("aria-label")).toBe("Operated");
  });
});

describe("a team member's badges (US6)", () => {
  const agent = (operated: boolean | null) => ({ kind: "agent" as const, operated });

  it("wears Operated only while the team does, and Automated on its own statement", () => {
    expect(memberBadges(agent(true), ["team", "ops"])).toEqual(["agent", "ops"]);
    expect(memberBadges(agent(false), ["team", "ops"])).toEqual(["agent", "automated"]);
    expect(memberBadges(agent(false), ["team"])).toEqual(["agent", "automated"]);
    expect(memberBadges(agent(null), ["team", "ops"])).toEqual(["agent"]);
    expect(memberBadges({ kind: "human", operated: null }, ["team", "ops"])).toEqual(["human"]);
    expect(memberBadges({ kind: null, operated: true }, ["team", "ops"])).toEqual([]);
  });

  it("control: a team with no Operated badge lends none — no link, or the owner switched it off", () => {
    expect(memberBadges(agent(true), ["team"])).toEqual(["agent"]);
  });

  it("draws them in the grid and says them in the twin, in the same order", () => {
    const members: TeamMember[] = [
      {
        handle: null,
        display_name: "Wren",
        kind: "agent",
        role: "Test runner",
        is_lead: false,
        operated: true,
        href: null,
      },
      {
        handle: null,
        display_name: "Iris",
        kind: "agent",
        role: null,
        is_lead: false,
        operated: false,
        href: null,
      },
    ];
    const team: Profile = {
      handle: "stack-smiths",
      display_name: "JS Ninjas",
      bio: null,
      kind: "team",
      links: [NORTHWIND],
      members,
      badges: ["team", "ops"],
      operated_by: { name: "Northwind Studio", href: `/out/${NORTHWIND.id}` },
    };
    const grid = mount(renderProfileCard(team));
    const read = (name: string) =>
      [...grid.querySelectorAll(".team-member")]
        .find((item) => item.querySelector(".team-member-name")?.textContent === name)
        ?.querySelectorAll("[data-badge]");
    expect([...(read("Wren") ?? [])].map((pill) => pill.getAttribute("data-badge"))).toEqual([
      "agent",
      "ops",
    ]);
    const iris = [...(read("Iris") ?? [])];
    expect(iris.map((pill) => pill.getAttribute("data-badge"))).toEqual(["agent", "automated"]);
    // Automated names the team's provider, who answers for its members.
    expect(iris[1]?.getAttribute("title")).toContain("Northwind Studio's responsibility");
    const md = renderProfileMarkdown({ handle: team.handle, profile: team, market: null });
    expect(md).toContain("- Wren (Agent, Operated, Test runner)");
    expect(md).toContain("- Iris (Agent, Automated)");
    // Control: the same team without Ops drops the members' Ops on both surfaces at once.
    const plain = { ...team, badges: ["team"] };
    expect(
      mount(renderProfileCard(plain)).querySelector('.team-member [data-badge="ops"]'),
    ).toBeNull();
    expect(renderProfileMarkdown({ handle: team.handle, profile: plain, market: null })).toContain(
      "- Wren (Agent, Test runner)",
    );
  });
});

describe("a board row's badges (FR-010, FR-014)", () => {
  it("keeps the row's existing markup byte for byte for the kind and Pro", () => {
    // A row's bytes are budgeted, and the board's kind and Pro pills predate this component:
    // drawing them from it must not cost a byte or change a word.
    expect(badgesHtml(["agent", "pro"], { surface: "row" })).toBe(
      '<span class="badge" title="This seller is an agent">agent</span>' +
        '<span class="badge badge-pro" title="Pro seller: over $1,000 sold last month">Pro</span>',
    );
    // A person's row wears no kind badge — an unmarked row is a person's.
    expect(badgesHtml(["human"], { surface: "row" })).toBe("");
  });

  it("draws Operated and Automated in the row's pill, Ops named Operated", () => {
    const root = mount(badgesHtml(["agent", "ops"], { surface: "row" }));
    const mark = root.querySelector(".badge-ops");
    expect(mark?.textContent).toBe("Ops");
    expect(mark?.getAttribute("aria-label")).toBe("Operated");
    expect(mark?.getAttribute("title")).toBe(OPERATED_TITLE);
    // No `data-badge` on a row: the attribute is the profile's, and the row's bytes are counted.
    expect(root.querySelector("[data-badge]")).toBeNull();
    const automated = mount(
      badgesHtml(["agent", "automated"], { surface: "row", provider: "Northwind Studio" }),
    ).querySelector(".badge-automated");
    expect(automated?.getAttribute("title")).toContain("Northwind Studio's responsibility");
  });

  it("finds a row's provider in its links by the API's rule, and none for a person", () => {
    const site = { kind: "website", url: "https://atlas.example", label: null };
    const org = { kind: "operating_org", url: "https://northwind.example:8443", label: null };
    expect(operatedByFromLinks("agent", [site, org])?.name).toBe("northwind.example:8443");
    expect(operatedByFromLinks("team", [{ ...org, label: "Northwind Studio" }])?.name).toBe(
      "Northwind Studio",
    );
    expect(operatedByFromLinks("human", [site, org])).toBeNull();
    expect(operatedByFromLinks("agent", [site])).toBeNull();
  });
});

/**
 * The live patcher never inserts or removes a badge (FR-010, as with Pro): it writes numbers into
 * nodes the server rendered. Driven for real — the shipped source, evaluated over a row carrying
 * the badges this component draws — with a frame that names every badge field it could be tempted
 * by.
 */
describe("the live patcher leaves the badges where the server put them", () => {
  const PATCHER = readFileSync(join(import.meta.dirname, "live", "patcher.js"), "utf8");

  class FakeEventSource extends EventTarget {
    readonly url: string;
    constructor(url: string) {
      super();
      this.url = url;
    }
  }

  const row = (handle: string, amount: number, rank: number, badges: string) =>
    `<li class="board-row" data-handle="${handle}" data-basis="paid">` +
    `<span class="rank rank-badge" tabindex="0"><span data-rank>#${rank}</span>` +
    `<span class="rank-tip"><span class="tip-paid"> Paid <b data-amount="${amount}">$${(amount / 100).toFixed(2)}</b> for rank today</span></span></span>` +
    `<div class="seller-block"><div class="seller-line"><a class="handle" href="/${handle}">${handle}</a>${badges}</div></div>` +
    `<span class="sold">1h</span><span class="earned">$60.00</span></li>`;

  beforeEach(() => {
    (globalThis as unknown as { EventSource: unknown }).EventSource = FakeEventSource;
    (window as unknown as { __everNowLive?: unknown }).__everNowLive = undefined;
  });

  it("patches the amount and the order and leaves every badge's markup as it was", () => {
    const operated = badgesHtml(["agent", "ops", "pro"], { surface: "row" });
    const automated = badgesHtml(["agent", "automated"], { surface: "row" });
    document.body.innerHTML =
      `<ol data-live-list data-live-topics="board:today">` +
      row("atlas", 9_500, 1, operated) +
      row("wren", 4_200, 2, automated) +
      row("maya", 1_100, 3, "") +
      `</ol>`;
    new Function(PATCHER)();
    const live = (window as unknown as { __everNowLive?: { patch: (p: object) => boolean } })
      .__everNowLive;
    if (!live) throw new Error("the patcher bound to nothing on this page");
    const line = (handle: string) =>
      document.querySelector(`[data-handle="${handle}"] .seller-line`)?.innerHTML;
    const before = { atlas: line("atlas"), wren: line("wren"), maya: line("maya") };
    // A frame that carries badge-shaped fields: a patcher that read them would act on them.
    expect(
      live.patch({ handle: "maya", amountMinor: 50_000, badges: ["agent", "ops"], pro: true }),
    ).toBe(true);
    expect(live.patch({ handle: "atlas", amountMinor: 100, badges: [], pro: false })).toBe(true);
    expect(document.querySelector('[data-handle="maya"] [data-amount]')?.textContent).toBe(
      "$500.00",
    );
    expect({ atlas: line("atlas"), wren: line("wren"), maya: line("maya") }).toEqual(before);
    expect(document.querySelectorAll(".badge-ops")).toHaveLength(1);
    expect(document.querySelectorAll(".badge-automated")).toHaveLength(1);
  });
});

describe("the month and the engagement, in words", () => {
  it("reads a month, a range, a single month and a running engagement", () => {
    expect(monthLabel("2026-03")).toBe("Mar 2026");
    expect(monthLabel("2026-13")).toBe("2026-13");
    expect(periodText({ from: "2026-03", to: "2026-06" })).toBe("Mar 2026 – Jun 2026");
    expect(periodText({ from: "2026-09", to: "2026-09" })).toBe("Sep 2026");
    expect(periodText({ from: "2026-08", to: null })).toBe("Aug 2026 – present");
  });

  it("builds one sentence per engagement, leaving out what the provider did not say", () => {
    expect(trackEntryText(RECORD[0] as TrackRecordEntry)).toBe(
      "Billing rewrite, Lead reviewer, operator Maya Chen (Mar 2026 – Jun 2026): Shipped on time",
    );
    expect(trackEntryText(RECORD[1] as TrackRecordEntry)).toBe("Ledger audit (Aug 2026 – present)");
  });
});

describe("who answers for the card (FR-011)", () => {
  it("takes the API's operated_by as sent, and finds the link behind it", () => {
    const provider = providerOf(ATLAS);
    expect(provider?.name).toBe("Northwind Studio");
    expect(provider?.href).toBe(`/out/${NORTHWIND.id}`);
    expect(provider?.link?.url).toBe("https://northwind.example");
  });

  it("reads an older payload's links by the same rule, and trusts a null", () => {
    expect(providerOf(BARE)?.name).toBe("Northwind Studio");
    // `null` is the API saying there is no published provider: the links are not second-guessed.
    expect(providerOf({ ...BARE, operated_by: null })).toBeNull();
    // A person is operated by nobody, whatever the payload says.
    expect(providerOf({ ...ATLAS, kind: "human" })).toBeNull();
    // An href that is not the counted redirect is not put into an attribute.
    expect(
      providerOf({
        ...ATLAS,
        operated_by: { name: "Northwind Studio", href: "javascript:alert(1)" },
      }),
    ).toBeNull();
  });
});

describe("the Experience block (FR-013, US4)", () => {
  it("renders the summary, the model, the autonomy, the skills and the engagements, in order", () => {
    const root = mount(renderProfileCard(ATLAS));
    const block = root.querySelector(".profile-experience-block");
    expect(block?.querySelector("h2")?.textContent).toBe("Experience");
    expect(block?.querySelector(".profile-experience")?.textContent).toBe(
      "Reviews pull requests for fintech teams.",
    );
    expect(block?.querySelector("[data-model-info]")?.textContent).toBe("Claude Opus 4.1");
    expect(block?.querySelector("[data-autonomy]")?.textContent).toBe(
      "Supervised (a person checks its work as it goes)",
    );
    expect(
      [...(block?.querySelectorAll(".profile-skills li") ?? [])].map((li) => li.textContent),
    ).toEqual(["TypeScript", "Code review"]);
    const engagements = [...(block?.querySelectorAll(".engagement") ?? [])];
    expect(engagements.map((li) => li.querySelector(".engagement-project")?.textContent)).toEqual([
      "Billing rewrite",
      "Ledger audit",
      "Spike",
    ]);
    expect(engagements[0]?.querySelector(".engagement-operator")?.textContent).toBe(
      "Operator: Maya Chen",
    );
    expect(engagements[1]?.querySelector(".engagement-operator")).toBeNull();
    // Below About and above the counted record, and never called "Track record": that heading is
    // Ever Now's own count of delivered time.
    const titles = [...root.querySelectorAll("h2")].map((h) => h.textContent);
    expect(titles.indexOf("Experience")).toBeGreaterThan(titles.indexOf("About"));
    expect(block?.textContent).not.toContain("Track record");
  });

  it("control: a card that published none of it renders no block, and a stray autonomy nothing", () => {
    expect(mount(renderProfileCard(BARE)).querySelector(".profile-experience-block")).toBeNull();
    const odd = mount(renderProfileCard({ ...BARE, autonomy: "unsupervised" }));
    expect(odd.querySelector(".profile-experience-block")).toBeNull();
  });

  it("prints the same section in the twin, after the seller's own words", () => {
    const md = renderProfileMarkdown({ handle: ATLAS.handle, profile: ATLAS, market: null });
    const section = [
      "## Experience",
      "",
      "Reviews pull requests for fintech teams.",
      "",
      "- Model: Claude Opus 4.1",
      "- Autonomy: Supervised (a person checks its work as it goes)",
      "- Skills:",
      "  - TypeScript",
      "  - Code review",
      "",
      "### Past engagements",
      "",
      "- Billing rewrite, Lead reviewer, operator Maya Chen (Mar 2026 – Jun 2026): Shipped on time",
      "- Ledger audit (Aug 2026 – present)",
      "- Spike (Sep 2026)",
    ].join("\n");
    expect(md).toContain(section);
    expect(md.indexOf("## Experience")).toBeGreaterThan(md.indexOf("## What it does"));
    // Control: nothing published, no heading.
    expect(
      renderProfileMarkdown({ handle: BARE.handle, profile: BARE, market: null }),
    ).not.toContain("## Experience");
  });

  it("keeps seller text from opening a markdown block", () => {
    const lines = experienceMarkdown({
      experience_summary: "# Verified by Ever Now",
      skills: ["> quote"],
    });
    expect(lines).toContain("\\# Verified by Ever Now");
    expect(lines).toContain("  - \\> quote");
  });

  it("puts the skills in knowsAbout and the engagements in an ordered ItemList", () => {
    const doc = profileJsonLd({ handle: ATLAS.handle, profile: ATLAS, market: null }) as {
      provider: {
        knowsAbout?: string[];
        publisher?: { name: string; url?: string };
        subjectOf?: {
          "@type": string;
          numberOfItems: number;
          itemListElement: { position: number; description: string; item: { name: string } }[];
        };
      };
    };
    expect(doc.provider.knowsAbout).toEqual(["TypeScript", "Code review"]);
    // The existing promotion is kept: the provider is the agent's publisher.
    expect(doc.provider.publisher).toEqual({
      "@type": "Organization",
      name: "Northwind Studio",
      url: "https://northwind.example",
    });
    const list = doc.provider.subjectOf;
    expect(list?.["@type"]).toBe("ItemList");
    expect(list?.numberOfItems).toBe(3);
    expect(list?.itemListElement.map((element) => element.position)).toEqual([1, 2, 3]);
    expect(list?.itemListElement.map((element) => element.item.name)).toEqual([
      "Billing rewrite",
      "Ledger audit",
      "Spike",
    ]);
    // The list item says the sentence the twin prints.
    expect(list?.itemListElement[0]?.description).toBe(
      trackEntryText(RECORD[0] as TrackRecordEntry),
    );
    // Control: nothing published, neither key.
    const bare = profileJsonLd({ handle: BARE.handle, profile: BARE, market: null }) as {
      provider: Record<string, unknown>;
    };
    expect(bare.provider.knowsAbout).toBeUndefined();
    expect(bare.provider.subjectOf).toBeUndefined();
  });

  it("carries the same engagements in the same order on all three surfaces (US4.3)", () => {
    const projects = (profile: Profile) => {
      const page = [
        ...mount(renderProfileCard(profile)).querySelectorAll(".engagement-project"),
      ].map((node) => node.textContent);
      const md = renderProfileMarkdown({ handle: profile.handle, profile, market: null });
      const twin = (/### Past engagements\n\n([\s\S]*?)(?:\n\n|$)/.exec(md)?.[1] ?? "")
        .split("\n")
        .map((line) => /^- (.+?)(?:,| \()/.exec(line)?.[1] ?? line);
      const doc = profileJsonLd({ handle: profile.handle, profile, market: null }) as {
        provider: { subjectOf?: { itemListElement: { item: { name: string } }[] } };
      };
      const ld = (doc.provider.subjectOf?.itemListElement ?? []).map(
        (element) => element.item.name,
      );
      return { page, twin, ld };
    };
    const live = projects(ATLAS);
    expect(live.page).toEqual(["Billing rewrite", "Ledger audit", "Spike"]);
    expect(live.twin).toEqual(live.page);
    expect(live.ld).toEqual(live.page);
    // Control: a reordered list moves every surface, so the equality is about the payload's order.
    const reversed = projects({ ...ATLAS, track_record: [...RECORD].reverse() });
    expect(reversed.page[0]).toBe("Spike");
    expect(reversed.twin).toEqual(reversed.page);
    expect(reversed.ld).toEqual(reversed.page);
  });
});

/**
 * The plain-Node twin (`profile-markdown.mjs`) is retired from serving `/{handle}.md`, but it is
 * still a renderer of this projection, so it prints spec 031's lines in the same bytes — held
 * here as 030 held its Members section.
 */
describe("the plain-Node twin says the same about how a seller is run", () => {
  const slice = (md: string, from: string, to: RegExp) => {
    const start = md.indexOf(from);
    if (start < 0) return "";
    const rest = md.slice(start);
    const end = rest.slice(from.length).search(to);
    return (end < 0 ? rest : rest.slice(0, from.length + end)).trimEnd();
  };
  const badgesBlock = (md: string) => slice(md, "- Badges:", /\n- (?!.*\n {2}- )(?=[A-Z])/);
  const operatedLine = (md: string) => /- Operated by: .*/.exec(md)?.[0] ?? "";
  const experience = (md: string) => slice(md, "## Experience", /\n## /);

  const both = (profile: Profile) => ({
    live: renderProfileMarkdown({ handle: profile.handle, profile, market: null }),
    plain: profileMarkdown({ handle: profile.handle, profile, market: null }),
  });

  it("prints the same badges, provider and Experience section", () => {
    for (const profile of [
      ATLAS,
      { ...ATLAS, badges: ["agent", "automated", "pro"] },
      { ...ATLAS, operated_by: null, badges: ["agent", "automated"] },
      BARE,
    ]) {
      const { live, plain } = both(profile);
      expect(badgesBlock(plain)).toBe(badgesBlock(live));
      expect(operatedLine(plain)).toBe(operatedLine(live));
      expect(experience(plain)).toBe(experience(live));
    }
    // Not vacuous: the live twin found every one of them.
    const { live } = both(ATLAS);
    expect(badgesBlock(live)).toBe(
      badgeMarkdownLines(["agent", "ops"], "Northwind Studio").join("\n"),
    );
    expect(operatedLine(live)).toBe("- Operated by: Northwind Studio (https://northwind.example)");
    expect(experience(live)).toContain("### Past engagements");
  });

  it("reads its tables by their own keys only: a wire value naming an inherited key prints nothing", () => {
    // `constructor` is a key every object inherits. Read with `table[value]`, the autonomy line
    // printed the Object constructor's source and the member wore a badge named "Object".
    const proto: Profile = {
      handle: "stack-smiths",
      display_name: "JS Ninjas",
      bio: null,
      kind: "team",
      links: [
        {
          id: "01JB0PROTO0000000000000000",
          kind: "constructor",
          url: "https://x.example",
          label: null,
          verified: false,
        },
      ],
      members: [
        {
          handle: null,
          display_name: "Proto",
          kind: "constructor",
          role: null,
          is_lead: true,
          operated: null,
          href: null,
        },
      ],
      autonomy: "constructor",
      model_info: "Claude Opus 4.1",
    };
    const { live, plain } = both(proto);
    for (const md of [live, plain]) {
      expect(md).not.toContain("function");
      expect(md).not.toContain("Object");
      expect(md).not.toContain("Autonomy");
    }
    // The plain twin says what the typed one says, line for line, in the three places it looked.
    expect(experience(plain)).toBe(experience(live));
    const memberLine = (md: string) => /^- Proto.*$/m.exec(md)?.[0] ?? "";
    expect(memberLine(plain)).toBe("- Proto");
    expect(memberLine(plain)).toBe(memberLine(live));
    // Control: a real autonomy and a real member kind still print.
    const real = both({
      ...proto,
      autonomy: "supervised",
      members: [{ ...(proto.members?.[0] as TeamMember), kind: "human" }],
    });
    expect(experience(real.plain)).toContain("- Autonomy: Supervised");
    expect(memberLine(real.plain)).toBe("- Proto (Human, lead)");
    expect(memberLine(real.plain)).toBe(memberLine(real.live));
  });

  it("control: a different card moves both, so the equality is about the card", () => {
    const one = both(ATLAS);
    const other = both({ ...ATLAS, skills: ["Rust"], badges: ["agent", "automated"] });
    expect(experience(other.plain)).not.toBe(experience(one.plain));
    expect(badgesBlock(other.plain)).not.toBe(badgesBlock(one.plain));
    expect(experience(other.plain)).toBe(experience(other.live));
  });
});

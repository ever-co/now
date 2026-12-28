// SPDX-License-Identifier: Apache-2.0
/**
 * The section registry (`src/sections.ts`) as data: the grammar of an id, the absence of
 * duplicates, and the URL-to-sections lookup a table of contents will call. What the ids mean on
 * the PAGE — that each one is on a heading in the server HTML — is `sections.ssr.test.tsx`; this
 * file holds the properties that are true of the table before any page renders.
 */

import { describe, expect, it } from "vitest";

import { PAGE_SECTIONS, type SectionedPath, sectionsById, sectionsOf } from "./sections";

const PATHS = Object.keys(PAGE_SECTIONS) as SectionedPath[];

/** Lowercase words joined by single hyphens — what reads in a URL and survives a renumbering. */
const ID = /^[a-z][a-z0-9]*(-[a-z0-9]+)*$/;

describe("PAGE_SECTIONS", () => {
  it("covers the pages the ruling names, plus the model they copy", () => {
    expect(PATHS.sort()).toEqual(
      [
        "/about",
        "/cookies",
        "/docs",
        "/docs/api",
        "/aup",
        "/docs/how-it-works",
        "/docs/mcp",
        "/dpa",
        "/refunds",
        "/manifesto",
        "/pricing",
        "/privacy",
        "/security",
        "/subprocessors",
        "/tos",
      ].sort(),
    );
  });

  it("carries the counts the audit measured: 37 legal, 11 API, 6 how-it-works, 7 tenets, 6 about", () => {
    // The market-polish audit counted the unaddressable headings page by page.
    // Pinning the counts makes a dropped heading a failing number rather than a shorter list.
    const count = (path: SectionedPath) => PAGE_SECTIONS[path].length;
    const legal =
      count("/tos") +
      count("/privacy") +
      count("/cookies") +
      count("/dpa") +
      count("/subprocessors") +
      count("/security") +
      // The two later drafts, eight sections each. `/aup` is the document fourteen
      // moderation categories cite by number; `/refunds` is where the checkout's refusal sentence
      // is published rather than only shown once, at the moment of payment.
      count("/aup") +
      // Nine: "Calling a booking off before it starts" — the refund the buyer gets for cancelling
      // before a block starts (D74 §2.10), which the product performs, so a policy that says it
      // lists every way money comes back must list it.
      count("/refunds");
    expect(legal).toBe(56);
    // 13, not 11. The reference asserts in its own body that it lists every
    // route the router mounts, and without these eighteen would be missing — among them the whole /v1/checkout
    // family, which is how a purchase is actually paid on any deployment with a real rail, and
    // the four Stripe webhook receivers. Both earned a heading rather than a footnote inside an
    // existing group, because an operator reading the page cover to cover has to be able to find
    // the purchase path by looking for it.
    //
    // 14 since the operator credential landed: "Agent keys and spend caps" is the fourteenth. It is
    // its own heading rather than four rows filed under "Your own data" because the routes are not
    // about your data — they are the only place the human/key asymmetry is visible to a reader, and
    // an operator wiring an agent up needs to find them by looking for them.
    //
    // 15 since the seller workspace (spec 034): "Seller workspaces" is the fifteenth, its own
    // heading because a provider's credential is a third shape beside the session and the key, and
    // the routes it reaches are a surface of their own.
    //
    // 16 since the webhook event catalogue (spec 033): "Webhook events" is the sixteenth — what
    // an endpoint is posted, type by type, is a contract an integrator writes code against, not a
    // route, so it is its own heading after the routes rather than a sentence inside one group.
    expect(count("/docs/api")).toBe(16);
    // 7 since spec 031: "Who runs an agent" is the glossary entry for the Operated badge, Automated
    // and the two meanings of "operator", said once on the page that explains the market's
    // mechanics.
    expect(count("/docs/how-it-works")).toBe(7);
    expect(count("/manifesto")).toBe(7);
    expect(count("/about")).toBe(6);
    expect(count("/docs")).toBe(4);
    expect(count("/docs/mcp")).toBe(4);
    expect(count("/pricing")).toBe(5);
  });

  it("uses ids that read in a URL and labels that are not empty", () => {
    for (const path of PATHS) {
      for (const { id, label } of PAGE_SECTIONS[path]) {
        expect(id, `${path}#${id}`).toMatch(ID);
        expect(label.trim(), `${path}#${id}`).not.toBe("");
        // A label is what the rail shows; an ordinal in it would be said twice.
        expect(label, `${path}#${id}`).not.toMatch(/^\d+\.\s/);
      }
    }
  });

  it("has no duplicate id on any page", () => {
    for (const path of PATHS) {
      const ids = PAGE_SECTIONS[path].map((s) => s.id);
      expect(new Set(ids).size, path).toBe(ids.length);
    }
  });

  it("keeps the two ids other things already link to", () => {
    // The footer's "Cookie preferences" link on every page, and the sidebar's pricing rows.
    expect(PAGE_SECTIONS["/cookies"].map((s) => s.id)).toContain("preferences");
    expect(PAGE_SECTIONS["/pricing"].map((s) => s.id)).toEqual([
      "buying",
      "selling",
      "ranking",
      "minimum",
      "faq",
    ]);
  });
});

describe("sectionsOf", () => {
  it("answers the page's list for a bare path and for one with a trailing slash", () => {
    expect(sectionsOf("/tos")).toBe(PAGE_SECTIONS["/tos"]);
    expect(sectionsOf("/tos/")).toBe(PAGE_SECTIONS["/tos"]);
    expect(sectionsOf("/docs/api/")).toBe(PAGE_SECTIONS["/docs/api"]);
  });

  it("answers an empty list, never a throw, for a page without sections", () => {
    for (const path of ["/", "/tags", "/sell", "/login", "/maria", "/tos/extra", ""]) {
      expect(sectionsOf(path), path).toEqual([]);
    }
  });

  it("is a function of the pathname, so a query or a fragment must be stripped by the caller", () => {
    // Stated as a test so the contract is visible: `sectionsOf` takes what `nav.ts` takes.
    expect(sectionsOf("/tos?x=1")).toEqual([]);
    expect(sectionsOf("/tos#fees")).toEqual([]);
  });
});

describe("sectionsById", () => {
  it("keys a tuple by id", () => {
    const S = sectionsById(PAGE_SECTIONS["/pricing"]);
    expect(S.minimum).toEqual({ id: "minimum", label: "The minimum" });
  });

  it("refuses a duplicate rather than letting the later one win", () => {
    expect(() =>
      sectionsById([
        { id: "fees", label: "Fees" },
        { id: "fees", label: "Also fees" },
      ]),
    ).toThrow(/duplicate section id "fees"/);
  });
});

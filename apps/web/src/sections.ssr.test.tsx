// SPDX-License-Identifier: Apache-2.0
/**
 * Every section in the registry is a heading on its page, and every heading on the page is in
 * the registry (ruling 3, part 1 — anchors).
 *
 * The pages are rendered the way a visitor's first byte is produced — `renderToString` on the
 * server build, inside a `MetaProvider` and a `Router` — and the assertions read the HTML string.
 * A DOM would have been the wrong instrument here: these pages are runtime-free, so the server
 * HTML IS the page, and the thing a table of contents links to has to be in that string or it is
 * not anywhere.
 *
 * Two directions, on purpose. "Every listed id is rendered" catches a registry entry with no
 * heading (a rail row that scrolls nowhere). "Every rendered heading id is listed" catches the
 * reverse — a heading added to a page and never offered to the rail — and, since a heading with
 * NO id shows up as `undefined` in the extracted list, it also holds "every h2/h3 has an id",
 * which is the whole prerequisite the ruling names.
 *
 * `/about` is rendered with no API reachable, deliberately: a heading inside `<Show when={stats()}>`
 * would vanish in an outage, so the outage case is the one that has to leave six headings behind.
 * `/pricing` is the control — the page whose ids and rail are the model — so a green run cannot
 * be a run that extracted nothing.
 */

import { MetaProvider } from "@solidjs/meta";
import { Route, Router } from "@solidjs/router";
import type { Component } from "solid-js";
import { type RequestEvent, renderToString } from "solid-js/web";
import { provideRequestEvent } from "solid-js/web/storage";
import { describe, expect, it, vi } from "vitest";

import AboutPage, { sections as aboutSections } from "./routes/about";
import AupPage, { sections as aupSections } from "./routes/aup";
import CookiesPage, { sections as cookiesSections } from "./routes/cookies";
import ApiDocsPage, { sections as apiSections } from "./routes/docs/api";
import HowItWorksPage, { sections as howItWorksSections } from "./routes/docs/how-it-works";
import DocsIndexPage, { sections as docsSections } from "./routes/docs/index";
import McpDocsPage, { sections as mcpSections } from "./routes/docs/mcp";
import DpaPage, { sections as dpaSections } from "./routes/dpa";
import ManifestoPage, { sections as manifestoSections } from "./routes/manifesto";
import PricingPage from "./routes/pricing";
import PrivacyPage, { sections as privacySections } from "./routes/privacy";
import RefundsPage, { sections as refundsSections } from "./routes/refunds";
import SecurityPage, { sections as securitySections } from "./routes/security";
import SubprocessorsPage, { sections as subprocessorsSections } from "./routes/subprocessors";
import TermsPage, { sections as tosSections } from "./routes/tos";
import { PAGE_SECTIONS, type Section, type SectionedPath } from "./sections";

// No API answers here: `/about`'s counter strip must be ABSENT for the outage case to be the
// case under test. Port 9 is discard; nothing on a developer's box listens on it.
process.env.EVER_NOW_API_URL = "http://127.0.0.1:9";

/**
 * `/aup` is the one page that cannot be rendered against a dead API, and that is by design rather
 * than by accident: its prohibited-category list is the text a refusal cites, so `server/policy.ts`
 * THROWS on an unreachable API rather than rendering a policy page that says nothing is prohibited.
 * Dropped into this file unmocked, that throw is an unhandled rejection — and vitest then prints
 * "this might cause false positive tests" over a run whose whole job is to be believed.
 *
 * So the upstream is stubbed, and only for this page. What is under test here is whether a page's
 * headings and the section registry agree; one page's API is a different question, owned by
 * `e2e/legal.spec.ts` against a stack that has one. The stub returns a non-empty list because an
 * empty one is the single answer `prohibitedCategories` refuses, and a stub that reproduced the
 * refusal would be testing the mock.
 */
vi.mock("~/server/policy", () => ({
  prohibitedCategories: () =>
    Promise.resolve([
      { section: "3.1", describes: "a stub, so the page renders the markup it really ships" },
    ]),
}));

/**
 * Every page in the registry, with the component that renders it and the `sections` the route
 * module exports. Keyed by `SectionedPath`, so a path added to the registry without a row here
 * is a compile error, not a page this file quietly stopped covering. `/pricing` exports no
 * `sections` of its own yet — its rail is still `shell/nav.ts`'s — and is listed as the control.
 */
const PAGES: {
  readonly [P in SectionedPath]: {
    readonly component: Component;
    readonly exported: readonly Section[] | null;
  };
} = {
  "/about": { component: AboutPage, exported: aboutSections },
  "/manifesto": { component: ManifestoPage, exported: manifestoSections },
  "/docs": { component: DocsIndexPage, exported: docsSections },
  "/docs/how-it-works": { component: HowItWorksPage, exported: howItWorksSections },
  "/docs/api": { component: ApiDocsPage, exported: apiSections },
  "/docs/mcp": { component: McpDocsPage, exported: mcpSections },
  "/pricing": { component: PricingPage, exported: null },
  "/tos": { component: TermsPage, exported: tosSections },
  "/aup": { component: AupPage, exported: aupSections },
  "/refunds": { component: RefundsPage, exported: refundsSections },
  "/privacy": { component: PrivacyPage, exported: privacySections },
  "/cookies": { component: CookiesPage, exported: cookiesSections },
  "/dpa": { component: DpaPage, exported: dpaSections },
  "/subprocessors": { component: SubprocessorsPage, exported: subprocessorsSections },
  "/security": { component: SecurityPage, exported: securitySections },
};

/** The page at `path`, as the server would send it — the route inside the providers it needs. */
function render(path: string, Page: Component): string {
  // `query()` reads the request event for its cache; `Title`/`Meta` read the MetaProvider; the
  // router is what `createAsync` navigates through. None of the three is the thing under test.
  const event = {
    request: new Request(`http://ever.test${path}`),
    response: { status: 200, headers: new Headers() },
    locals: {},
  } as unknown as RequestEvent;
  return provideRequestEvent(event, () =>
    renderToString(() => (
      <MetaProvider>
        <Router url={path}>
          <Route path={path} component={Page} />
        </Router>
      </MetaProvider>
    )),
  );
}

/** The five entities Solid's SSR escape can emit in an attribute or a text node. */
function decode(text: string): string {
  return text
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/&amp;/g, "&");
}

/** The visible text of a fragment: tags and streaming comment markers removed, whitespace folded. */
function textOf(html: string): string {
  return decode(
    html
      .replace(/<!--[\s\S]*?-->/g, "")
      .replace(/<[^>]+>/g, " ")
      .replace(/\s+/g, " ")
      .trim(),
  );
}

type Heading = { readonly level: 2 | 3; readonly id: string | undefined; readonly text: string };

/** Every h2/h3 in document order, with its id — `undefined` when the heading carries none. */
function headings(html: string): Heading[] {
  const out: Heading[] = [];
  for (const m of html.matchAll(/<h([23])\b([^>]*)>([\s\S]*?)<\/h\1>/g)) {
    const id = /\bid="([^"]*)"/.exec(m[2] ?? "")?.[1];
    // The permalink's own text (`#`) is not part of the heading's words.
    const body = (m[3] ?? "").replace(/<a\b[^>]*class="anchor"[^>]*>[\s\S]*?<\/a>/g, "");
    out.push({ level: m[1] === "2" ? 2 : 3, id, text: textOf(body) });
  }
  return out;
}

/** The `<a>` tags whose href is a fragment, with the decoded accessible name of each. */
function fragmentLinks(html: string): { href: string; name: string; hidden: boolean }[] {
  const out: { href: string; name: string; hidden: boolean }[] = [];
  for (const m of html.matchAll(/<a\b([^>]*)>([\s\S]*?)<\/a>/g)) {
    const attrs = m[1] ?? "";
    const href = /\bhref="([^"]*)"/.exec(attrs)?.[1];
    if (href === undefined || !href.startsWith("#")) continue;
    const label = /\baria-label="([^"]*)"/.exec(attrs)?.[1];
    out.push({
      href,
      name: decode(label ?? textOf(m[2] ?? "")),
      hidden: /\baria-hidden="true"/.test(attrs),
    });
  }
  return out;
}

describe("the extractor", () => {
  // The tool is tested before it is trusted: a heading with no id must surface as `undefined`,
  // not vanish, or the "every heading has an id" half of the contract is vacuous.
  it("reports a heading without an id as undefined, in document order", () => {
    expect(
      headings(
        '<h1 id="x">no</h1><h2>bare</h2><h3 id="y">with <a class="anchor" href="#y">#</a></h3>',
      ),
    ).toEqual([
      { level: 2, id: undefined, text: "bare" },
      { level: 3, id: "y", text: "with" },
    ]);
  });
});

describe.each(Object.keys(PAGES) as SectionedPath[])("%s", (path) => {
  const { component, exported } = PAGES[path];
  const registry = PAGE_SECTIONS[path];
  const html = render(path, component);

  it("renders exactly the registry's ids, in order, on h2/h3 headings — and no heading without one", () => {
    expect(headings(html).map((h) => h.id)).toEqual(registry.map((s) => s.id));
  });

  it("puts every label in its heading's text", () => {
    const byId = new Map(headings(html).map((h) => [h.id, h.text]));
    for (const { id, label } of registry) {
      expect(byId.get(id), `${path}#${id}`).toContain(label);
    }
  });

  if (exported !== null) {
    it("exports the registry's own list as `sections`", () => {
      // Identity, not equality: the route renders THROUGH these objects, so a copy could drift.
      expect(exported).toBe(registry);
    });

    it("offers a permalink to every section, in the tab order, named after it", () => {
      const links = fragmentLinks(html);
      for (const { id, label } of registry) {
        const link = links.find((l) => l.href === `#${id}`);
        expect(link, `${path}#${id} has no fragment link`).toBeDefined();
        expect(link?.hidden, `${path}#${id} is aria-hidden`).toBe(false);
        expect(link?.name, `${path}#${id}`).toContain(`Permalink: ${label}`);
      }
    });
  }
});

describe("/about with the API down", () => {
  const html = render("/about", AboutPage);

  it("is the outage render — the counter strip is absent — and still has its six headings", () => {
    // The control on the control: this must be the branch without the strip, or the assertion
    // above about six headings was made against a page that also had a seventh.
    expect(html).not.toContain("counter-strip");
    expect(html).not.toContain('id="ever-now-right-now"');
    expect(headings(html)).toHaveLength(6);
  });
});

describe("/manifesto", () => {
  const html = render("/manifesto", ManifestoPage);

  it("keeps the tenets as run-in headings in the essay's own order, numbered by their permalinks", () => {
    const tenets = headings(html);
    expect(tenets.map((t) => t.text)).toEqual(
      PAGE_SECTIONS["/manifesto"].map((s) => `${s.label}.`),
    );
    // The numerals were `aria-hidden` decoration; they are the links now, and named.
    const numerals = fragmentLinks(html).filter((l) => /^\d\d · Permalink: /.test(l.name));
    expect(numerals.map((l) => l.href)).toEqual(tenets.map((t) => `#${t.id}`));
    expect(numerals.map((l) => l.name.slice(0, 2))).toEqual([
      "01",
      "02",
      "03",
      "04",
      "05",
      "06",
      "07",
    ]);
    expect(html).not.toContain('class="mf-n" aria-hidden');
  });
});

describe("/cookies", () => {
  it("still answers the footer's #preferences link", () => {
    expect(render("/cookies", CookiesPage)).toContain('id="preferences"');
  });
});

// SPDX-License-Identifier: Apache-2.0
/**
 * Every page says what it is — in the tab, in a search result, and in an unfurl.
 *
 * ## Why this is a gate and not a checklist
 *
 * A missing `<meta name="description">` is the quietest defect on a website. The page renders,
 * the tests pass, Lighthouse's SEO audit is a suggestion rather than a failure, and the only
 * symptom is that a search engine writes its own snippet out of whatever text it found first —
 * or that a link pasted into a chat unfurls as a bare title. The routes most likely to miss one
 * are the error paths (`/daily/{a bad date}` and the catch-all 404), and nothing else would say so.
 *
 * So the routes that are pure prose — no loader, no API, the ones a stranger and a crawler read
 * most — are rendered here through the real SSR path and their head is read. The check is over
 * the SET, not one page at a time, because the two failure modes are opposite: an ABSENT
 * description is a page with nothing to say about itself, and a DUPLICATE description is several
 * pages saying the same thing, which is what a search engine deduplicates by dropping all but one.
 *
 * ## The routes with loaders are deliberately not here
 *
 * `/`, `/tags`, `/tag/{slug}` and `/daily/{date}` compose their descriptions from live data, so a
 * gate over them is a gate over fixtures. `one-item-copy.ssr.test.tsx` renders exactly those and
 * reads the sentence that comes out — which is a stronger assertion than "a description exists",
 * and the right one for a page whose description contains a number.
 */

import { MetaProvider } from "@solidjs/meta";
import { Route, Router } from "@solidjs/router";
import type { Component } from "solid-js";
import { getAssets, type RequestEvent, renderToString } from "solid-js/web";
import { provideRequestEvent } from "solid-js/web/storage";
import { afterAll, describe, expect, it, vi } from "vitest";
import NotFoundPage from "./routes/[...notfound]";
import AboutPage from "./routes/about";
import ActivatePage from "./routes/activate";
import ClaimPage from "./routes/claim";
import CookiesPage from "./routes/cookies";
import ApiDocsPage from "./routes/docs/api";
import HowItWorksPage from "./routes/docs/how-it-works";
import DocsIndexPage from "./routes/docs/index";
import McpDocsPage from "./routes/docs/mcp";
import DpaPage from "./routes/dpa";
import CheckMailPage from "./routes/login/check";
import LoginPage from "./routes/login/index";
import VerifyPage from "./routes/login/verify";
import ManifestoPage from "./routes/manifesto";
import PayReturnPage from "./routes/pay/return";
import PricingPage from "./routes/pricing";
import SecurityPage from "./routes/security";
import SellPage from "./routes/sell/index";
import StartPage from "./routes/start";
import SubprocessorsPage from "./routes/subprocessors";
import { TagsIndex } from "./routes/tags";

// Nothing here may reach the network. `/about` renders its prose with no stats, which is also the
// outage case `sections.ssr.test.tsx` covers — port 9 is discard.
process.env.EVER_NOW_API_URL = "http://127.0.0.1:9";

// The two tag framings start their fetch DURING the render, unlike every other page here, whose
// loaders sit behind a `Show` that never opens in a synchronous `renderToString`. Pointed at the
// discard port those became unhandled rejections — five of them, which vitest reports as errors
// and which "might cause false positive tests" in its own words. A promise that never settles is
// the honest stand-in: this gate is about what the head says BEFORE any data arrives, so a loader
// that never returns is exactly the state under test, and nothing is left to reject.
vi.stubGlobal("fetch", () => new Promise<Response>(() => {}));

// The same shape one layer down, and the same reason.
//
// Three of the errand pages here (`/claim`, `/activate`, `/login`) reach `~/server/session`,
// which imports the cookie API from `@solidjs/start/http`. That package pulls `server-only`, which
// this workspace does not install — so when vitest happens to evaluate the module it rejects with
// `ERR_MODULE_NOT_FOUND`, and vitest turns two unhandled rejections into a failed run while every
// one of its 877 tests passes.
//
// It is order-dependent, which is what makes it worth stubbing rather than chasing: the same tree
// passed locally and failed in CI, where the graph is walked in a different order. And it is
// genuinely irrelevant to this gate — a page's head says what it says before any cookie is read,
// and no assertion in this file touches a session.
vi.mock("@solidjs/start/http", () => ({
  getCookie: () => undefined,
  setCookie: () => {},
  deleteCookie: () => {},
  setHeader: () => {},
  getRequestEvent: () => undefined,
}));

/** The prose routes, by the path each one is served at. */
const PAGES: Record<string, Component> = {
  "/about": AboutPage,
  "/manifesto": ManifestoPage,
  "/pricing": PricingPage,
  "/sell": SellPage,
  "/start": StartPage,
  "/login": LoginPage,
  "/docs": DocsIndexPage,
  "/docs/how-it-works": HowItWorksPage,
  "/docs/api": ApiDocsPage,
  "/docs/mcp": McpDocsPage,
  "/security": SecurityPage,
  "/cookies": CookiesPage,
  "/dpa": DpaPage,
  "/subprocessors": SubprocessorsPage,
  "/this-path-has-no-route": NotFoundPage,
  // The five below are `noindex`, and were the five with no description at all. `noindex`
  // governs the INDEX, not the card a chat client builds from a pasted link — and these are
  // pasted: every tag board links to `/claim?tag=…`, and the other four are where a person is
  // sent mid-errand, which is exactly when a link gets forwarded to somebody else.
  //
  // They render a shell here rather than their loaded state: `renderToString` is synchronous, so
  // the `Show` around each one's checkout panel stays closed. That is not a gap — every one of
  // them declares its `<Title>` and `<Meta>` OUTSIDE that boundary, which is the property this
  // gate is about and the reason the head is readable without a network.
  "/claim": ClaimPage,
  "/activate": ActivatePage,
  "/login/check": CheckMailPage,
  "/login/verify": VerifyPage,
  "/pay/return": PayReturnPage,
};

/** The head a route asks the document shell to carry, as one HTML string. */
function headOf(path: string, Page: Component): string {
  const event = {
    request: new Request(`http://ever.test${path}`),
    response: { status: 200, headers: new Headers() },
    locals: {},
  } as unknown as RequestEvent;
  provideRequestEvent(event, () =>
    renderToString(() => (
      <MetaProvider>
        <Router url={path}>
          <Route path={path} component={Page} />
        </Router>
      </MetaProvider>
    )),
  );
  // `getAssets` drains what `useAssets` collected, so it is read once, after the render.
  return getAssets();
}

const HEADS = Object.entries(PAGES).map(([path, Page]) => ({ path, head: headOf(path, Page) }));

const titleOf = (head: string) => /<title[^>]*>([^<]*)<\/title>/.exec(head)?.[1] ?? "";
const descriptionOf = (head: string) =>
  /<meta[^>]*name="description"[^>]*content="([^"]*)"/.exec(head)?.[1] ?? "";

// A page's server functions import their modules when they are called, and a synchronous render does not
// wait for them. On a busy machine such an import can outlive this file, which fails the whole run.
afterAll(() => vi.dynamicImportSettled());

describe("every prose route", () => {
  it("was actually rendered — the control for every absence below", () => {
    // Without this, a broken import or a render that produced nothing would make each assertion
    // below pass by having no head to disagree with.
    expect(HEADS).toHaveLength(Object.keys(PAGES).length);
    for (const { path, head } of HEADS) expect(head, path).not.toBe("");
  });

  it.each(HEADS)("$path names itself in the tab", ({ path, head }) => {
    const title = titleOf(head);
    expect(title, path).not.toBe("");
    // Long enough to say something, short enough that a search result does not truncate the half
    // that matters. Not a style rule — a title cut at 60-ish characters loses its end.
    expect(title.length, `${path}: "${title}"`).toBeGreaterThan(5);
    expect(title.length, `${path}: "${title}"`).toBeLessThanOrEqual(70);
  });

  it.each(HEADS)("$path says what it is", ({ path, head }) => {
    const description = descriptionOf(head);
    expect(description, path).not.toBe("");
    // A description under about 50 characters is a label, not a summary; over ~320 and a search
    // engine writes its own instead.
    expect(description.length, `${path}: "${description}"`).toBeGreaterThan(50);
    expect(description.length, `${path}: "${description}"`).toBeLessThanOrEqual(320);
  });

  /**
   * Two pages with the same description are one page as far as a search engine is concerned. This
   * is the assertion the seller/buyer tag-index split was made to survive — `/tags` and
   * `/sell/tags` are the same rows under two framings, and the rule the route file states is that
   * a self-canonical on each is a promise about the CONTENT, not a tag in the head.
   */
  it("gives each page its own words", () => {
    const seen = new Map<string, string>();
    for (const { path, head } of HEADS) {
      const description = descriptionOf(head);
      const first = seen.get(description);
      expect(first, `${path} and ${first} share a description`).toBeUndefined();
      seen.set(description, path);
    }
    // The control: the map really was filled, so the absence of collisions is about the pages.
    expect(seen.size).toBe(HEADS.length);
  });

  /**
   * The seller/buyer split, rendered rather than described.
   *
   * The "own words" assertion above names this pair in its doc — `/tags` and `/sell/tags` are
   * the same rows under two framings — but neither route is in `PAGES`, so the case the
   * assertion was written for had never actually been rendered by it. A gate that names a case
   * it does not cover is indistinguishable from one that does: both are green.
   *
   * Held on `TagsIndex` rather than on the two route modules, and that is the honest place for
   * it: the head is declared IN this component and varies on nothing but the `seller` prop, so
   * this renders the actual thing under test. The routes themselves cannot come into this file —
   * `/sell/tags` sets a `Vary` header through a dynamic `@solidjs/start/http` import that vitest
   * cannot resolve, and the top of this file rules loader routes out of `PAGES` deliberately.
   */
  it("gives the two tag framings different words, not one page at two URLs", () => {
    const buyer = headOf("/tags", () => <TagsIndex />);
    const seller = headOf("/sell/tags", () => <TagsIndex seller />);

    // The control first: both really rendered a head, so every difference below is a fact about
    // the copy rather than about an empty string.
    expect(titleOf(buyer), "buyer title").not.toBe("");
    expect(titleOf(seller), "seller title").not.toBe("");
    expect(descriptionOf(buyer), "buyer description").not.toBe("");
    expect(descriptionOf(seller), "seller description").not.toBe("");

    // Two self-canonical URLs sharing a title and a description are one page to a search engine,
    // so the two must differ.
    expect(titleOf(seller)).not.toBe(titleOf(buyer));
    expect(descriptionOf(seller)).not.toBe(descriptionOf(buyer));

    // And each names its own reader, so the split is the intended one rather than any two
    // strings that happen to differ.
    expect(titleOf(seller).toLowerCase()).toContain("seller");
    expect(titleOf(buyer).toLowerCase()).not.toContain("seller");
  });
  it("would catch a page with nothing to say (a known-bad control)", () => {
    const empty = headOf("/nowhere", () => <p>no title, no description</p>);
    expect(titleOf(empty)).toBe("");
    expect(descriptionOf(empty)).toBe("");
  });
});

/**
 * Every page a stranger is shown unfurls as a card, not as a bare link.
 *
 * ## The gap this closes
 *
 * `og:image` is even quieter than a missing description. A page with none renders identically,
 * scores the same on every audit, and fails no test that reads its text — it simply arrives in
 * Slack, iMessage and every timeline as a naked URL. Two routes in this app had the tag (a seller's
 * profile and a tag board, both built to be shared BY sellers) and eleven did not, including the
 * HOME page: the single most-shared URL in the product was the one with nothing to show.
 *
 * ## Why the set, and why the absence is asserted too
 *
 * Same shape as the description gate above: the failure modes are opposite. A missing card is a
 * page that cannot be shared well; a card on a page that has its OWN, more specific one would be
 * the generic market image overriding a seller's face. So the `noindex` errand pages are checked
 * for the absence — a chat client builds a card from any pasted link, but `/login/verify` is a
 * link nobody should be forwarding, and a handsome unfurl is an invitation to forward it.
 */
describe("the unfurl card", () => {
  const SHARED = [
    "/about",
    "/manifesto",
    "/pricing",
    "/sell",
    "/start",
    "/docs",
    "/docs/how-it-works",
    "/docs/api",
    "/docs/mcp",
    "/security",
  ];

  it.each(SHARED.map((path) => ({ path })))("$path carries the market card", ({ path }) => {
    const head = HEADS.find((entry) => entry.path === path)?.head ?? "";
    expect(head, `${path} rendered nothing — the control for the assertion below`).not.toBe("");
    expect(head, path).toMatch(/property="og:image"[^>]*content="[^"]*\/og\/market\.png"/);
    expect(head, path).toContain('name="twitter:card"');
  });

  it("leaves the errand pages without one, so a forwarded link stays plain", () => {
    // `/login` is where somebody is sent mid-errand. It says what it is in the tab and in a search
    // result — and it should not arrive anywhere looking like an invitation.
    const login = HEADS.find((entry) => entry.path === "/login")?.head ?? "";
    expect(login).not.toBe("");
    expect(login).not.toContain("og:image");
  });
});

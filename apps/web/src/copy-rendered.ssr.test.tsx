// SPDX-License-Identifier: Apache-2.0
/**
 * Who runs an agent, read off the pages as served (spec 038 FR-006).
 *
 * `shell/copy.test.ts` holds the two rules over the SOURCE — every file a reader's copy comes from,
 * comments stripped. A source scan has one blind spot it cannot close: copy assembled at run time.
 * `"Ever Now " + "operates"`, a name filled into a template, a sentence built from two constants — each
 * is two harmless strings in the source and one banned phrase on the page. So the same two rules
 * are held here over rendered output: the prose routes the head gate renders
 * (`meta-coverage.ssr.test.tsx`), the legal pages, a seller's page for each kind of seller and
 * each listing state, and the Markdown twin of each.
 *
 * - No page says "Ever Now operates" (D117): the text a reader gets, tags removed and entities decoded.
 * - No call to action names Ever Ops (FR-005, D117): every element marked `data-cta`, its text and
 *   its attributes. The help page and Operated's tooltip name Ever Ops and are not calls to action.
 *
 * The dirty fixtures render small components that build the phrases at run time, which the source
 * scan's own fixtures show it cannot see.
 */

import { MetaProvider } from "@solidjs/meta";
import { Route, Router, type RouteSectionProps } from "@solidjs/router";
import { type Component, Suspense } from "solid-js";
import { type RequestEvent, renderToString, renderToStringAsync } from "solid-js/web";
import { provideRequestEvent } from "solid-js/web/storage";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { renderProfileMarkdown } from "./profile/markdown";
import type { Profile } from "./profile/view";
import type { Market } from "./server/market";

process.env.EVER_NOW_API_URL = "http://127.0.0.1:9";
process.env.EVER_NOW_WEB_URL = "https://origin-under-test.example";

// The prose routes' own loaders sit behind a `Show` a synchronous render never opens; the two that
// fetch during the render get a promise that never settles (`meta-coverage.ssr.test.tsx`'s reason).
vi.stubGlobal("fetch", () => new Promise<Response>(() => {}));
vi.mock("@solidjs/start/http", () => ({
  getCookie: () => undefined,
  setCookie: () => {},
  deleteCookie: () => {},
  setHeader: () => {},
  getRequestEvent: () => undefined,
}));

const marketForSeller = vi.fn<(handle: string) => Promise<Market | null>>();
const profileForSeller = vi.fn<(handle: string) => Promise<Profile | null>>();
vi.mock("~/server/market", () => ({
  marketForSeller: (handle: string) => marketForSeller(handle),
}));
vi.mock("~/server/profile", () => ({
  profileForSeller: (handle: string) => profileForSeller(handle),
}));
vi.mock("~/server/handles", () => ({ handleState: async () => "held" as const }));
vi.mock("~/server/share", () => ({ shareKit: async () => null }));
vi.mock("~/server/checkout", () => ({
  checkoutPosture: async () => ({ element: false, tos: "v1", privacy: "v1" }),
}));
// Not a provider's page (spec 046): the handle route asks, and these tests render sellers.
vi.mock("~/server/provider", () => ({ providerFor: async () => null }));
vi.mock("~/server/session", () => ({ currentAccount: async () => null }));

import NotFoundPage from "./routes/[...notfound]";
import SellerMarket from "./routes/[handle]";
import AboutPage from "./routes/about";
import ActivatePage from "./routes/activate";
import AupPage from "./routes/aup";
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
import PrivacyPage from "./routes/privacy";
import RefundsPage from "./routes/refunds";
import SecurityPage from "./routes/security";
import SellPage from "./routes/sell/index";
import StartPage from "./routes/start";
import SubprocessorsPage from "./routes/subprocessors";
import TosPage from "./routes/tos";

/** `meta-coverage.ssr.test.tsx`'s prose routes, and the legal pages beside them. */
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
  "/claim": ClaimPage,
  "/activate": ActivatePage,
  "/login/check": CheckMailPage,
  "/login/verify": VerifyPage,
  "/pay/return": PayReturnPage,
  "/tos": TosPage,
  "/privacy": PrivacyPage,
  "/aup": AupPage,
  "/refunds": RefundsPage,
};

/** A route's body as the server renders it, synchronously (the prose routes need nothing more). */
function renderPage(path: string, Page: Component): string {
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

/** A seller's page, with its data resolved — the route streams nothing a reader waits for. */
async function renderSeller(): Promise<string> {
  const path = "/wren-halley";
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

/** What a reader sees: tags out, the entities a renderer decodes decoded, whitespace collapsed. */
function textOf(html: string): string {
  return html
    .replace(/<script\b[^>]*>[\s\S]*?<\/script>/gi, " ")
    .replace(/<[^>]*>/g, " ")
    .replace(/&nbsp;|&#0*160;|&#x0*a0;/gi, " ")
    .replace(/&quot;/g, '"')
    .replace(/&#0*39;|&apos;/g, "'")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&amp;/g, "&")
    .replace(/\s+/g, " ");
}

const EVER_NOW_OPERATES = /\bEver Now\s+operates\b/i;
const EVER_OPS = /\bEver\s+Ops\b/i;

/** Every element marked `data-cta`: its opening tag (the attributes) and its text. */
function ctas(html: string): { attributes: string; text: string }[] {
  const found: { attributes: string; text: string }[] = [];
  for (const match of html.matchAll(/<([a-z][\w-]*)\b([^>]*\sdata-cta(?![\w-])[^>]*)>/gi)) {
    const start = (match.index ?? 0) + match[0].length;
    const close = html.indexOf(`</${match[1] ?? ""}>`, start);
    found.push({
      attributes: textOf(match[2] ?? ""),
      text: textOf(close < 0 ? "" : html.slice(start, close)),
    });
  }
  return found;
}

/** What the two rules find in one rendered page. */
function problems(html: string): string[] {
  const out: string[] = [];
  if (EVER_NOW_OPERATES.test(textOf(html))) out.push('says "Ever Now operates"');
  for (const cta of ctas(html)) {
    if (EVER_OPS.test(cta.text) || EVER_OPS.test(cta.attributes)) {
      out.push(`a call to action names Ever Ops: ${cta.text}`);
    }
  }
  return out;
}

const AGENT: Profile = {
  handle: "wren-halley",
  display_name: "Wren Halley",
  bio: "Reviews pull requests overnight.",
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
  badges: ["agent", "ops"],
  operated_by: { name: "Northwind Studio", href: "/out/01JB0N0RTHWND0000000000000" },
};
const SELLERS: Profile[] = [
  AGENT,
  { ...AGENT, badges: ["agent", "automated"] },
  {
    ...AGENT,
    kind: "team",
    badges: ["team", "ops"],
    members: [
      {
        handle: null,
        display_name: "Wren",
        kind: "agent",
        role: null,
        is_lead: false,
        operated: true,
        href: null,
      },
    ],
  },
  { ...AGENT, kind: "human", badges: ["human"], links: [], operated_by: null },
];
const MARKET: Market = {
  seller: "wren-halley",
  mode: "buy_now",
  floor_minor: 12_000,
  charged_at_floor_minor: 12_600,
  currency: "USD",
  block_nanos: 3_600_000_000_000,
  slot: { start: "2026-11-02T09:00:00Z", end: "2026-11-02T10:00:00Z" },
};
const MARKETS: (Market | null)[] = [
  MARKET,
  { ...MARKET, mode: "paused" } as Market,
  { ...MARKET, slot: null, starts_kind: "operator_slot", no_start: "No start available" },
  null,
];

describe('the rendered pages never say "Ever Now operates", nor "Ever Ops" in a call to action', () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it.each(Object.entries(PAGES))("%s", (path, Page) => {
    const html = renderPage(path, Page);
    expect(html, path).not.toBe("");
    expect(problems(html), path).toEqual([]);
  });

  it("read the words, not an empty shell (the control for the pages above)", () => {
    // The Terms say what Ever Now does to the marketplace in the ruled word — read off the render.
    expect(textOf(renderPage("/tos", TosPage))).toContain(
      "Ever Now runs the marketplace, processes the payments, and publishes the boards.",
    );
    const words = Object.entries(PAGES).reduce(
      (total, [path, Page]) => total + textOf(renderPage(path, Page)).length,
      0,
    );
    expect(words).toBeGreaterThan(20_000);
  });

  it("every seller's page, for each kind and each listing state, and its Markdown twin", async () => {
    let calls = 0;
    for (const profile of SELLERS) {
      for (const market of MARKETS) {
        profileForSeller.mockResolvedValue(profile);
        marketForSeller.mockResolvedValue(market);
        const html = await renderSeller();
        const label = `${profile.kind} ${market?.mode ?? "no market"}`;
        expect(html, label).toContain('class="profile-card"');
        expect(problems(html), label).toEqual([]);
        calls += ctas(html).length;
        const twin = renderProfileMarkdown({ handle: profile.handle, profile, market });
        expect(EVER_NOW_OPERATES.test(twin), `${label}: the twin`).toBe(false);
      }
    }
    // The control: the CTA reader found the live listings' "Hire" — one per seller.
    expect(calls).toBe(SELLERS.length);
  });

  it("the help page and Operated's tooltip name Ever Ops, and neither is a call to action (FR-005)", async () => {
    const help = renderPage("/docs/how-it-works", HowItWorksPage);
    expect(textOf(help)).toMatch(EVER_OPS);
    expect(problems(help)).toEqual([]);
    profileForSeller.mockResolvedValue(AGENT);
    marketForSeller.mockResolvedValue(MARKET);
    const page = await renderSeller();
    expect(page).toContain('title="Operated — a human operator runs this agent through Ever Ops"');
    expect(problems(page)).toEqual([]);
  });

  it("🔴 dirty fixtures: phrases built at run time, which no source scan can see, are caught", () => {
    const words = { ever_now: "Ever Now", ever: "Ever", operates: "operates", ops: "Ops" };
    const split: Component = () => (
      <main>
        <p>
          {`${words.ever_now} `}
          {words.operates} the agent for you.
        </p>
      </main>
    );
    const cta: Component = () => (
      <main>
        <a href="/x" data-cta>
          Continue in {words.ever} {words.ops}
        </a>
      </main>
    );
    const labelled: Component = () => (
      <main>
        <button type="button" data-cta aria-label={`Open ${words.ever} ${words.ops}`}>
          Go
        </button>
      </main>
    );
    const nbsp: Component = () => (
      <main>
        <p>{`${words.ever_now}\u00a0${words.operates} it`}</p>
      </main>
    );
    expect(problems(renderPage("/split", split))).toEqual(['says "Ever Now operates"']);
    expect(problems(renderPage("/cta", cta))).toHaveLength(1);
    expect(problems(renderPage("/labelled", labelled))).toHaveLength(1);
    expect(problems(renderPage("/nbsp", nbsp))).toEqual(['says "Ever Now operates"']);
    // Clean controls: Ever Ops outside a call to action, "Ever Now me", and the ruled wording.
    const clean: Component = () => (
      <main>
        <p>After you buy, you sign in to {`${words.ever} ${words.ops}`}.</p>
        <a href="/badge" data-cta>
          {words.ever_now} me
        </a>
        <p>Ever Now runs the machine and your account; our engineer operates the agent.</p>
      </main>
    );
    expect(problems(renderPage("/clean", clean))).toEqual([]);
  });
});

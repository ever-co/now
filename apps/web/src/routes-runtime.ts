// SPDX-License-Identifier: Apache-2.0
/**
 * Which routes ship the framework runtime, and which do not.
 *
 * **This list says nothing about whether a route is live.** Every route is (ruling D64) — the live
 * patcher is a separate ~1 KB file that every page loads. What this decides is only whether a page
 * also needs the *framework*, which is a question about whether the client re-derives markup, not
 * about whether numbers move.
 *
 * ## The default is to hydrate, deliberately
 *
 * A route is runtime-free only if it appears below. Anything unlisted keeps the runtime.
 *
 * That asymmetry is the whole safety property: **a route that silently lost its interactivity
 * because somebody forgot to classify it is a far worse failure than a route that ships bytes it
 * did not need.** The first breaks a checkout and nobody notices until a customer complains; the
 * second costs 30 KB and shows up in the next measurement.
 */

import { pageHandleIn } from "./handle-pages";
import { isReservedHandle } from "./reserved";

/**
 * Routes that render completely on the server and have no control of their own to operate.
 *
 * Each entry carries why it qualifies, because "it seemed static" is exactly the reasoning that
 * eventually ships a broken page.
 */
const RUNTIME_FREE: readonly { readonly pattern: RegExp; readonly why: string }[] = [
  {
    // The bounded lookup: a plain GET form and server-rendered results. There is no control on
    // the page for the framework to operate — submitting is a navigation, which is the whole
    // point of FR001 and the reason a reader with no script gets the same page.
    pattern: /^\/search\/?$/,
    why: "search: plain GET form, results server-rendered, nothing to operate",
  },
  {
    // Every row, the heading, the title and the canonical link are in the initial HTML. The market
    // switch is plain links — each market is its own URL — so there is nothing to operate.
    pattern: /^\/tag\/[^/]+\/?$/,
    why: "board: fully server-rendered, navigation is real links",
  },
  {
    // The home board: same construction as the tag board — rows, counters and feed items in the
    // initial HTML, market and scope switches are real links, the live patcher is its own file.
    // `/today` is a second door onto the same component.
    //
    // It DOES own a control now — the claim widget — and it still qualifies for the same reason
    // the seller market at the root does: the widget is a plain GET form that works with no
    // JavaScript at all, and its live rank preview is driven by `public/claim-quote.js`, a plain
    // file with its own byte budget. Nothing on this page needs markup re-derived on the client.
    pattern: /^\/(today)?\/?$/,
    why: "home board: server-rendered; the claim widget is a plain form driven by its own script",
  },
  {
    // Everyone for hire (spec 050): a list and links. Its live prices are written by `hire.js`.
    pattern: /^\/hire\/?$/,
    why: "everyone for hire: server-rendered list; prices are patched by its own script",
  },
  {
    // The tag index: a server-filtered list (the search is a plain GET form) and links.
    pattern: /^\/tags\/?$/,
    why: "tag index: server-rendered list; the filter is a plain GET form",
  },
  {
    // The archive spine and frozen day boards: lists, links, and — deliberately — no live
    // wiring on closed days: frozen means frozen.
    pattern: /^\/daily(\/[^/]+)?\/?$/,
    why: "daily archive: server-rendered; closed days are frozen by design",
  },
  {
    // Prose and tiles with nothing to operate. `/about`'s counter strip and `/stats`'s tile grid are
    // both patched by the plain `counters.js` file, not by the framework — being live has never
    // required a runtime, and both pages now prove it on the same bundle.
    pattern: /^\/(about|stats|tos|privacy)\/?$/,
    why: "prose/tiles: server-rendered, no controls",
  },
  {
    // Feature 025's pages: the seller explainer (its two doors are plain GET forms, the same seam
    // `/tags` uses), the pricing page, the manifesto, the four legal drafts, and the Get Started
    // page — prose, links and plain forms, all of it in the initial HTML. `/start` carries the
    // sign-in form, and that form was built for the no-JS submit from the start (a real POST to the
    // action; the rejection a real 303 back to `?as=signin&error=1`, held by e2e/start.spec.ts).
    // Hydrating it bought nothing and cost the mobile performance gate — perf 89–91, TBT ~100 ms,
    // LCP ~2.9 s on the 4× throttle, against 100 for every sibling — the runtime was the whole
    // difference. `/login` keeps hydrating for its own reasons; this page is not `/login`.
    pattern: /^\/(sell|sell\/tags|pricing|manifesto|start|cookies|dpa|subprocessors|security)\/?$/,
    why: "prose and plain forms: server-rendered, no controls",
  },
  {
    // The docs hub and its three pages: prose, links, and one endpoint list, all of it in the
    // initial HTML with nothing to operate. The children are NAMED rather than matched with a
    // wildcard on purpose — a docs page added later must land on the hydrating side until somebody
    // classifies it deliberately, which is the same asymmetry the header describes.
    pattern: /^\/docs(\/(how-it-works|api|mcp))?\/?$/,
    why: "docs: server-rendered prose and links, no controls",
  },
  {
    // Served as `text/plain`. There is no DOM to hydrate and no element to operate.
    pattern: /^\/llms\.txt$/,
    why: "plain text response: no DOM exists to hydrate",
  },
  {
    // 🔴 The payment pages, and here being runtime-free is a SECURITY property rather than a
    // performance one.
    //
    // Their Content-Security-Policy (design §10.4) is written without `'unsafe-inline'` and
    // without a nonce, which is only possible because these pages emit no framework bootstrap
    // script. Hydrating them would force one of the two, and both weaken exactly the header
    // standing between a card form and an injected script. So if one of these ever needs the
    // runtime, the CSP has to be re-derived in the same change — that is why they are listed
    // here together, with this note, rather than folded into the prose entry above.
    //
    // They qualify on the ordinary grounds too: the markup is server-rendered by
    // `checkout/view.ts`, and the one control is driven by the plain checkout script, which has
    // its own byte budget. `/pay/return` has no control at all — it reads state and says it.
    pattern: /^\/(claim|activate|pay\/(return|trial))\/?$/,
    why: "payment pages: server-rendered; the checkout script drives them, and no framework script means the CSP needs no 'unsafe-inline'",
  },
];

/**
 * The seller market at the root — `now.ever.co/{handle}`, the ruled IA — kept OUT of the plain
 * table because it is the one entry a regex alone cannot classify: reserved names share the
 * handle shape, and most reserved routes (dashboard, login, claim…) are exactly the ones that
 * must hydrate. `isRuntimeFree` consults the reserved table for this entry and only this one.
 *
 * The page itself qualifies the same way the tag board does: fully server-rendered; its one
 * control — the bid form — is driven by the plain market script (`public/market.js`, its own
 * byte budget), never by hydration.
 *
 * Both address forms: the page is `/@{handle}`, and the bare `/{handle}` renders the
 * same page — or, with `EVER_NOW_BARE_HANDLE_PAGES=off`, the plain 404 — and neither has anything
 * for a runtime to operate.
 */
const HANDLE_ROUTE = {
  pattern: /^\/([^/]+)\/?$/,
  why: "seller market at the root: server-rendered; the bid form is driven by the plain market script",
} as const;

/**
 * Whether this path may omit the framework runtime.
 *
 * Takes a pathname rather than a URL so it is trivially testable and cannot accidentally match on
 * a query string — `?market=agent` must not change the classification, because it does not change
 * whether the page has anything to operate.
 */
export function isRuntimeFree(pathname: string): boolean {
  if (RUNTIME_FREE.some((route) => route.pattern.test(pathname))) return true;
  const segment = HANDLE_ROUTE.pattern.exec(pathname)?.[1];
  // Match the page's single decoding step. An encoded @ must not add hydration to the page.
  return (
    segment !== undefined && pageHandleIn(segment, true, (name) => !isReservedHandle(name)) !== null
  );
}

/** The classification table, for the check that asserts it in the served HTML. */
export const runtimeFreeRoutes = [...RUNTIME_FREE, HANDLE_ROUTE];

// SPDX-License-Identifier: Apache-2.0
/**
 * The docs surface — `/docs` and the three pages under it.
 *
 * Documentation is the one place where a plausible sentence becomes a promise: a reader who acts
 * on "the MCP server exposes the same actions" has been lied to just as surely as by a route that
 * 500s, and neither a type checker nor a build catches it. So the assertions here are about
 * TRUTH, not rendering — the hub's links resolve, the worked fee example is arithmetically true
 * of D32, and the pages that describe an unbuilt capability say it is unbuilt.
 *
 * Everything is read off RAW responses (`request.get`, no browser) for the reason
 * `meta-pages.spec.ts` states: these pages are prose that must be complete without JavaScript,
 * and a browser assertion cannot tell server markup from something hydration filled in. That is
 * doubly true here, where the runtime-free claim is itself under test.
 *
 * Two absence claims carry their own control, because an absence asserted against a 404, an empty
 * body or a typo'd URL passes for exactly the wrong reason (the idiom `meta-pages.spec.ts` uses
 * for robots.txt, and `tools/check-runtime-free.mjs` for the runtime).
 */

import { expect, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import { ORIGIN } from "./helpers";

const DOCS = ["/docs", "/docs/how-it-works", "/docs/api", "/docs/mcp"] as const;

/**
 * The part of a response a crawler actually reads: from `<body`, with `<template>` content
 * removed — template content is precisely what does NOT count as server-rendered. This is the
 * trap `ssr-check.mjs` exists for: streaming SSR once parked the board rows in an inert template
 * after `</html>` and a browser looked perfect.
 */
function serverBody(html: string): string {
  const start = html.indexOf("<body");
  return (start === -1 ? html : html.slice(start)).replace(/<template[\s\S]*?<\/template>/g, "");
}

/** Everything before `</head>` — "" when there is no head at all, which then fails its assertion. */
function head(html: string): string {
  const end = html.indexOf("</head>");
  return end === -1 ? "" : html.slice(0, end);
}

/**
 * The visible prose of a fragment. Streaming SSR interleaves comment markers BETWEEN text nodes
 * (`$105<!--!$--> and…`), so a raw `toContain` on a sentence can fail on markup the reader never
 * sees; what the assertions below are about is the text.
 */
function textOf(html: string): string {
  return html
    .replace(/<script[\s\S]*?<\/script>/gi, " ")
    .replace(/<style[\s\S]*?<\/style>/gi, " ")
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/<[^>]+>/g, " ")
    .replace(/\s+/g, " ")
    .trim();
}

/** The first h1's text, nested markup and comment markers removed — "" when there is none. */
function headingOf(html: string): string {
  const inner = /<h1[^>]*>([\s\S]*?)<\/h1>/i.exec(html)?.[1];
  return inner === undefined ? "" : textOf(inner);
}

/** The canonical URL, read attribute-order-agnostically — the meta library decides that, not us. */
function canonicalHref(html: string): string | null {
  for (const tag of head(html).match(/<link[^>]*>/gi) ?? []) {
    if (!/rel="canonical"/i.test(tag)) continue;
    return /href="([^"]+)"/i.exec(tag)?.[1] ?? null;
  }
  return null;
}

/**
 * The SolidStart client entry and the framework chunks it pulls in — the SAME pattern
 * `tools/check-runtime-free.mjs` matches on, deliberately: a second spelling of this rule is a
 * second thing to keep in sync with the build output, and the one that drifts is the one that
 * silently stops finding anything.
 */
const RUNTIME = /<script[^>]+src="([^"]*(?:entry-client|_build\/assets\/(?:client|web))[^"]*)"/gi;

function runtimeScripts(html: string): string[] {
  const found: string[] = [];
  for (const match of html.matchAll(RUNTIME)) {
    // The group always participates when the pattern matches; the guard is for the type checker
    // (`noUncheckedIndexedAccess`), not a case that can happen.
    if (match[1] !== undefined) found.push(match[1]);
  }
  return found;
}

/** A worked fee example in minor units — the only unit money is compared in. */
type FeeExample = { saleMinor: number; buyerMinor: number; sellerMinor: number };

/** "$1,234.50" → 123450. Dollars are display; every comparison below happens in minor units. */
function minorFromDollars(dollars: string): number {
  return Math.round(Number(dollars.replace(/[,.]$/, "").replace(/,/g, "")) * 100);
}

/**
 * Reads a D32 worked example out of a page's prose.
 *
 * The accepted shape is the one `/about` has carried since the page existed — "On a $100 sale the
 * buyer is charged $105 and the seller receives $90": a sale figure, then the buyer's charge,
 * then the seller's proceeds, in that order. `/about` is this parser's CONTROL in the test below,
 * so if a rewrite ever moves outside the shape, the failure lands here and says so rather than
 * quietly reporting every page as fine.
 */
function feeExample(html: string): FeeExample | null {
  const match =
    /\$([\d,.]+)\s+sale\b[\s\S]{0,160}?(?:charged|pays)\s+\$([\d,.]+)[\s\S]{0,160}?(?:receives?|keeps?|gets?)\s+\$([\d,.]+)/.exec(
      textOf(serverBody(html)),
    );
  if (match === null) return null;
  const [, sale, buyer, seller] = match;
  // All three groups participate whenever the pattern matches; the guard is for the type checker
  // (`noUncheckedIndexedAccess`), not a case that can happen.
  if (sale === undefined || buyer === undefined || seller === undefined) return null;
  return {
    saleMinor: minorFromDollars(sale),
    buyerMinor: minorFromDollars(buyer),
    sellerMinor: minorFromDollars(seller),
  };
}

for (const path of DOCS) {
  test(`${path} answers 200, server-rendered, with an h1 and a canonical link`, async ({
    request,
  }) => {
    const response = await request.get(`${E2E_WEB}${path}`);
    expect(response.status()).toBe(200);
    const html = await response.text();

    // In the REAL body, not a template: a docs page a crawler cannot read is a docs page that
    // does not exist for the audience it was written for.
    expect(headingOf(serverBody(html)), `${path} has no server-rendered h1`).not.toBe("");
    // Exact, not a suffix match: a page that canonicalises to a NEIGHBOUR (the copy-paste bug
    // this shape catches) would satisfy anything looser and quietly merge two pages in an index.
    expect(canonicalHref(html), `${path} has no canonical link in its head`).toBe(
      `${ORIGIN}${path}`,
    );
  });
}

test("every docs link on the hub resolves", async ({ request }) => {
  const html = await (await request.get(`${E2E_WEB}/docs`)).text();
  const found = new Set<string>();
  for (const match of serverBody(html).matchAll(/<a[^>]+href="(\/docs\/[^"#?]+)"/gi)) {
    // The group always participates when the pattern matches; the guard is for the type checker
    // (`noUncheckedIndexedAccess`), not a case that can happen.
    if (match[1] !== undefined) found.add(match[1].replace(/\/$/, ""));
  }
  const hrefs = [...found];

  // The control for the loop below: a hub that links nothing has no broken links either, and
  // would pass an "every collected href resolves" check with an empty collection.
  for (const path of ["/docs/how-it-works", "/docs/api", "/docs/mcp"]) {
    expect(hrefs, `the hub does not link ${path}`).toContain(path);
  }

  // A docs hub whose links 404 is worse than no hub — it spends the reader's trust before it
  // spends their time. So each href is actually requested, not merely counted.
  for (const href of hrefs) {
    const response = await request.get(`${E2E_WEB}${href}`);
    expect(response.status(), `${href} is linked from /docs but answers a non-200`).toBe(200);
  }
});

test("the docs pages ship no framework runtime", async ({ request }) => {
  // ── The control runs FIRST, deliberately ──────────────────────────────────
  // If the runtime cannot be found even where it must be, nothing below means anything — a
  // changed build output, a typo'd URL and a genuinely runtime-free page all look identical.
  // `/login` hydrates: it has no entry in `src/routes-runtime.ts`, and unlisted routes keep the
  // runtime by construction (that asymmetry is the file's whole safety property).
  const control = await (await request.get(`${E2E_WEB}/login`)).text();
  expect(
    runtimeScripts(control).length,
    "/login ships no framework runtime either — this check cannot detect its absence",
  ).toBeGreaterThan(0);
  expect(
    control,
    "/login serializes no resource data — the control has stopped controlling",
  ).toContain("window._$HY");

  for (const path of DOCS) {
    const html = await (await request.get(`${E2E_WEB}${path}`)).text();
    expect(runtimeScripts(html), `${path} still ships the framework runtime`).toEqual([]);

    // The entry script is only the discriminator; the bytes are in what `serve.mjs` strips once
    // it is gone — the `_$HY` bootstrap, the `$R` resource blobs, and modulepreloads for chunks
    // nothing will execute. A page that kept those has lost the point of the classification.
    expect(html, `${path} still serializes the hydration bootstrap`).not.toContain("window._$HY");
    expect(html, `${path} still serializes resource data`).not.toContain("self.$R");
    expect(html, `${path} still preloads framework chunks`).not.toMatch(
      /<link href="\/_build\/assets\/[^"]+\.js" rel="modulepreload"/,
    );
  }
});

test("the worked fee example is arithmetically true and agrees with /about", async ({
  request,
}) => {
  // The parser's control, first: `/about` provably carries a D32 example today (asserted
  // verbatim in `meta-pages.spec.ts`). A parser that cannot find it there is broken, and its
  // verdict on the docs page would be worth nothing.
  const about = feeExample(await (await request.get(`${E2E_WEB}/about`)).text());
  expect(
    about,
    "the fee parser no longer finds /about's example — it is measuring nothing",
  ).not.toBeNull();

  const docs = feeExample(await (await request.get(`${E2E_WEB}/docs/how-it-works`)).text());
  expect(
    docs,
    "/docs/how-it-works states no worked fee example the parser recognises",
  ).not.toBeNull();

  // Unreachable past the two assertions above; TypeScript cannot narrow through `expect`.
  if (about === null || docs === null) return;

  for (const [where, example] of [
    ["/about", about],
    ["/docs/how-it-works", docs],
  ] as const) {
    // A $0 sale satisfies both fee identities trivially (0 + 0 === 0), so a garbled figure would
    // otherwise pass this test while stating nonsense on the page.
    expect(example.saleMinor, `${where}: the sale figure parsed as nothing`).toBeGreaterThan(0);
    // D32, computed from the sale figure THE PAGE ITSELF states — never from a hardcoded pair.
    // A copy edit that moves one number and not the others is exactly the defect this catches,
    // and hardcoding the strings would let it through.
    expect(example.buyerMinor, `${where}: the buyer pays the sale plus 5%`).toBe(
      example.saleMinor + Math.round(example.saleMinor * 0.05),
    );
    expect(example.sellerMinor, `${where}: the seller receives the sale minus 10%`).toBe(
      example.saleMinor - Math.round(example.saleMinor * 0.1),
    );
  }

  // Same example on both pages. Two examples that are each individually true but different is
  // how a reader ends up quoting one page at the other and neither at the ledger.
  expect(docs, "/docs/how-it-works and /about state different fee examples").toEqual(about);
});

test("/docs/mcp publishes the seven read tools and promises no write tool", async ({ request }) => {
  const html = await (await request.get(`${E2E_WEB}/docs/mcp`)).text();
  const text = textOf(serverBody(html));

  // The control for every assertion below: the page rendered, and it still describes the older
  // agent surface — the markdown projection (`/{handle}.md`, `Accept: text/markdown`, served by
  // `serve.mjs`). Without this, an empty page or a 404 could satisfy an absence perfectly.
  expect(headingOf(serverBody(html)), "/docs/mcp rendered no heading").not.toBe("");
  expect(text, "/docs/mcp does not describe the markdown projection").toMatch(/markdown/i);
  expect(text, "/docs/mcp does not name the .md projection").toContain(".md");

  // ── Why this test asserts that the MCP server exists ────────────────────────────────────────
  //
  // It read "/docs/mcp promises no MCP server, because there is none", and that was the correct
  // assertion for as long as `crates/api/src/lib.rs::router` carried no MCP route. It now carries
  // `POST /mcp` (`crates/api/src/mcp.rs`), so the page must say so — a docs page that keeps
  // denying a shipped endpoint is the same defect as one that promises an unshipped one, pointed
  // the other way.
  expect(text, "/docs/mcp does not name the endpoint").toContain("POST /mcp");
  for (const tool of [
    "get_profile",
    "get_tag_ranking",
    "search_tags",
    "get_current_auction",
    "get_platform_stats",
    "get_share_kit",
    "get_sellers",
  ]) {
    expect(text, `/docs/mcp does not name ${tool}`).toContain(tool);
  }

  // ── The half that has NOT shipped, and the promise that would cost a reader money ────────────
  //
  // Writes need an operator credential carrying a per-bid and per-day maximum before it is issued
  // (D96 §2). No such credential exists, so no write tool exists, and this page must not name one.
  // These are the tool names `mcp::tests::the_catalogue_carries_no_write_tool` forbids on the
  // server; asserting the same names here is what keeps the two lists from drifting apart.
  for (const write of ["place_bid", "claim_rank", "upsert_listing", "buy_now", "leave_feedback"]) {
    expect(text, `/docs/mcp advertises the write tool ${write}`).not.toContain(write);
  }
  // And it says the write half is unbuilt, in words a reader acts on rather than by omission.
  expect(text, "/docs/mcp does not say writes are unavailable over MCP").toMatch(
    /not (yet )?(built|implemented|shipped|available)|does not exist|no write tool|cannot (bid|spend)/i,
  );

  // Still no invented host. The endpoint is a path on the API origin; `now-mcp.ever.co` does not
  // exist, and a reader who copies one out of a docs page discovers that at DNS.
  expect(text, "/docs/mcp offers an mcp:// endpoint").not.toMatch(/mcp:\/\/[a-z0-9]/i);
  expect(text, "/docs/mcp offers an MCP host").not.toMatch(/https?:\/\/mcp\.|now-mcp\.ever\.co/i);
  expect(html, "/docs/mcp ships a client config block").not.toMatch(/mcpServers/);
});

test("/llms.txt no longer claims an MCP server exists", async ({ request }) => {
  const response = await request.get(`${E2E_WEB}/llms.txt`);

  // The control: the file still serves, still as plain text, and still carries the rule it was
  // written to state. An absence asserted against a 404 or an empty body is not an absence.
  expect(response.status()).toBe(200);
  expect(response.headers()["content-type"]).toContain("text/plain");
  const body = await response.text();
  // Collapsed whitespace before any sentence assertion: llms.txt is hand-wrapped prose, and a
  // sentence that happens to straddle a line break is still the same sentence to every reader
  // it is written for. Matching the raw text makes a re-wrap look like a deleted rule.
  const flat = body.replace(/\s+/g, " ");
  expect(flat).toContain("chat text never confirms a payment");
  // The money rule is stated as a STANDING RULE for what Ever Now builds, not as a description of a
  // chat surface that exists — there is none, and the previous phrasing implied one to exactly
  // the audience that would go looking for it.
  expect(flat).toContain("There is no chat or voice surface here today.");

  // The false sentence, verbatim as it shipped: "The public API and an MCP server expose the same
  // actions". It was false in both directions and stays forbidden — the read half of MCP is now
  // on the router, but it is a SUBSET of the API, not the same actions, and llms.txt is read by
  // exactly the audience that would try to bid over it.
  expect(body).not.toContain("The public API and an MCP server expose the same actions");

  // What llms.txt may now say, and must: the endpoint that exists, named exactly.
  expect(flat, "/llms.txt does not name the MCP endpoint").toContain("POST /mcp");
  expect(flat, "/llms.txt does not name the read tools").toContain("get_current_auction");

  // …and the limit, stated rather than implied. An agent reading only this file must learn that
  // bidding is not on the MCP surface BEFORE it builds a bidder against one.
  expect(flat, "/llms.txt does not say MCP cannot bid").toMatch(/cannot bid|not.{0,20}bid/i);
  // The control for that regex: the file does talk about bidding elsewhere, so a match above is
  // reading the MCP sentence and not a file that never mentions bids at all.
  expect(flat, "/llms.txt never mentions bidding").toContain("bid");
});

// SPDX-License-Identifier: Apache-2.0
/**
 * Every absolute URL this site publishes names the host that served the page.
 *
 * ## What this guards against
 *
 * A file that writes an origin out by hand sends every `rel=canonical`, every JSON-LD `url`, all
 * three sitemaps, `/llms.txt`, `robots.txt`'s `Sitemap:` line and `/docs/mcp`'s instruction to
 * agents to a host that did not serve the page — for a self-hosted deployment, to the hosted
 * service at `now.ever.co`.
 *
 * **Nothing fails when that happens.** Every URL keeps resolving, no page 404s, and the only
 * symptom is that crawlers and agents are sent to the wrong site. A test that asserts the
 * canonical against the same literal the code emits agrees with the bug.
 *
 * ## Why this file is not `canonical.spec.ts`
 *
 * That file is about **how many** canonicals a page publishes and on which branches. This one is
 * about **which host** every absolute URL names — across all seven surfaces at once, including the
 * three that are not HTML at all. Both are needed and neither subsumes the other.
 *
 * ## The control
 *
 * Every assertion below is "these URLs are on the origin that served them", and that predicate is
 * only worth anything if it can fail. So the same predicate is run against a deliberately wrong
 * host and REQUIRED to reject — otherwise a predicate that accepted everything would look exactly
 * like a site that got it right. The wrong host used is the hosted service's own origin, because
 * that is the value a hand-written URL would carry.
 */

import { expect, test } from "@playwright/test";

import { ORIGIN, putListing, uniqueHandle } from "./helpers";

/** The hosted service's origins, which a deployment served from anywhere else must never publish. */
const HOSTED = ["https://now.ever.co", "https://now-stage.ever.co", "https://now-dev.ever.co"];

/**
 * Every absolute `http(s)` URL in a document.
 *
 * Deliberately greedy: it takes the sitemaps' `<loc>`, the head's `href`/`content` attributes, the
 * markdown links in `/llms.txt` and the plain URL on `robots.txt`'s `Sitemap:` line with one
 * expression, because the failure being guarded against does not care which syntax it hides in.
 */
function absoluteUrls(body: string): string[] {
  return [...body.matchAll(/https?:\/\/[^\s"'<>)\]]+/g)].map((m) => m[0]);
}

/**
 * The predicate under test: is every absolute URL in this body on `origin`?
 *
 * Returns the offenders rather than a boolean so a failure names them, and so the control below
 * can assert that a wrong origin produces some.
 */
function urlsNotOn(origin: string, body: string): string[] {
  const served = new URL(origin).host;
  return absoluteUrls(body).filter((u) => {
    // Judged on the HOST, never on the text. The share panel's intent anchors are x.com,
    // linkedin.com and reddit.com URLs that carry this page's own URL percent-encoded in a
    // query parameter, so a substring match read one of them as an off-origin copy of this
    // site — and failed nineteen tests for it. Where a URL points is decided by its host.
    let host: string;
    try {
      host = new URL(u).host;
    } catch {
      return false;
    }
    // Third-party hosts are not this test's business: schema.org vocabulary terms, a seller's
    // own link, a font host, a share intent, and Ever's other products (the footer and the app
    // launcher link to them). Only hosts that claim to BE this site are.
    const bare = host.replace(/:\d+$/, "");
    const ours =
      /^now(-\w+)?\.ever\.co$/.test(bare) || bare === "127.0.0.1" || bare === "localhost";
    return ours && host !== served;
  });
}

/** The surfaces a crawler or an agent reads, none of which needs a browser. */
const SURFACES = [
  "/",
  "/about",
  "/docs/mcp",
  "/sitemap.xml",
  "/sitemap-static.xml",
  "/llms.txt",
  "/robots.txt",
] as const;

test("the predicate rejects a wrong host — the control, first", async ({ request }) => {
  // Without this, every assertion below could pass on a site that publishes nothing at all, or
  // through a matcher that accepts anything. Run the real predicate over a real response, with
  // the origin swapped for the one a hand-written URL would carry.
  const body = await (await request.get("/sitemap-static.xml")).text();
  expect(absoluteUrls(body).length, "the sitemap published no URLs at all").toBeGreaterThan(5);
  expect(urlsNotOn(ORIGIN, body), "the served sitemap is on the served origin").toEqual([]);
  expect(
    urlsNotOn("https://now.ever.co", body).length,
    "the predicate accepted a host that never served this page",
  ).toBeGreaterThan(5);
});

for (const path of SURFACES) {
  test(`${path} names only the host that served it`, async ({ request }) => {
    const response = await request.get(path);
    expect(response.status()).toBe(200);
    const body = await response.text();
    expect(urlsNotOn(ORIGIN, body)).toEqual([]);
    for (const host of HOSTED) {
      expect(body, `${path} still names ${host}`).not.toContain(host);
    }
  });
}

test("a seller page's canonical and its JSON-LD agree with the host that served them", async ({
  request,
}) => {
  // The one surface where the origin appears in four places at once — the canonical, the markdown
  // alternate, the og:image and every URL inside the structured data — and the one an agent is
  // told to fetch by name.
  const handle = uniqueHandle("origin");
  await putListing(handle, { floorMinor: 7000 });

  const html = await (await request.get(`/@${handle}`)).text();

  const canonical = /<link[^>]*rel="canonical"[^>]*href="([^"]+)"/i.exec(html)?.[1];
  expect(canonical, "the seller page published no canonical").toBeTruthy();
  expect(canonical).toBe(`${ORIGIN}/@${handle}`);

  const raw = /<script[^>]*ld\+json[^>]*>([\s\S]*?)<\/script>/i.exec(html)?.[1];
  expect(raw, "the seller page published no JSON-LD").toBeTruthy();
  const ld = JSON.parse(raw ?? "{}") as {
    url?: string;
    provider?: { url?: string };
    offers?: { url?: string };
  };
  expect(ld.url).toBe(`${ORIGIN}/@${handle}`);
  expect(ld.provider?.url).toBe(`${ORIGIN}/@${handle}`);
  expect(ld.offers?.url).toBe(`${ORIGIN}/@${handle}`);

  // And the whole document, including the markdown alternate and the og:image.
  expect(urlsNotOn(ORIGIN, html)).toEqual([]);
});

test("the markdown twin an agent fetches points at this host, not the old one", async ({
  request,
}) => {
  // `/docs/mcp` tells an agent, in so many words, to fetch `{origin}/{handle}.md`. This is the
  // document that instruction produces, and its own pointers have to survive being followed.
  const handle = uniqueHandle("origin-md");
  await putListing(handle, { floorMinor: 7000 });

  const md = await (await request.get(`/@${handle}.md`)).text();
  expect(md.length, "the markdown twin was empty").toBeGreaterThan(200);
  expect(urlsNotOn(ORIGIN, md)).toEqual([]);
  // The control for that absence: the twin does publish URLs on this origin, so an empty result
  // above would have been a document with nothing in it rather than a document that is correct.
  expect(md).toContain(`${ORIGIN}/docs/`);
});

// SPDX-License-Identifier: Apache-2.0
/**
 * The site-wide 404, and proof that adding it did not swallow the routes it sits behind.
 *
 * Before `[...notfound].tsx` this app had no catch-all: `[handle].tsx` answered a bad handle and
 * `tag/[slug].tsx` a bad tag, but anything with a second path segment — a stale deep link, a
 * scanner probing `/wp-admin/setup-config.php` — fell through to the framework's own bare page.
 *
 * # Half of this file is controls, on purpose
 *
 * A root-level splat is exactly the kind of route that passes its own test while quietly eating
 * every other route in the app. Solid's router ranks static above dynamic above splat, so it
 * should not — but "should not" is the claim under test, and the cheapest way to be wrong here is
 * to assert only that the new page works. So every route class that a greedy splat would capture
 * is asserted to still answer for itself: the index, a seller page, a tag board, and the two
 * single-segment 404s that belong to `[handle].tsx` rather than to this route.
 *
 * The single-segment 404s matter most: they answer the same STATUS as the catch-all, so a splat
 * that had swallowed them would leave every status assertion green while the wrong component
 * rendered. They are distinguished by their body text, which is the only thing that differs.
 */

import { expect, test } from "@playwright/test";

import { E2E_WEB } from "./global-setup";
import { putListing, uniqueHandle } from "./helpers";

async function ssr(path: string): Promise<{ status: number; html: string }> {
  const response = await fetch(`${E2E_WEB}${path}`);
  return { status: response.status, html: await response.text() };
}

/** Every canonical href in the document, so "none" is measurable rather than assumed. */
function canonicalHrefs(html: string): string[] {
  const head = /<head[^>]*>([\s\S]*?)<\/head>/i.exec(html)?.[1] ?? html;
  return (head.match(/<link[^>]*>/gi) ?? [])
    .filter((tag) => /rel="canonical"/i.test(tag))
    .map((tag) => /href="([^"]+)"/i.exec(tag)?.[1] ?? "");
}

/** The deep paths a catch-all exists for: nothing else in the app claims any of them. */
const UNCLAIMED = [
  "/foo/bar",
  "/wp-admin/setup-config.php",
  "/docs/how-it-works/extra",
  "/tag/some-tag/deeper",
  "/a/b/c/d/e",
];

for (const path of UNCLAIMED) {
  test(`an unclaimed address answers a real 404: ${path}`, async () => {
    const { status, html } = await ssr(path);

    // 404 and not 200. A soft 404 gets the body indexed, turns every probed URL into a real page
    // in the index, and makes the site's own error rate read as zero because nothing reported one.
    expect(status).toBe(404);
    // The catch-all's OWN heading. `[handle].tsx` has a different one ("Nothing lives at this
    // address"), so asserting this string proves which component rendered, not merely that some
    // 404 did — the two are indistinguishable by status alone.
    expect(html).toContain("This page does not exist");
  });
}

test("the 404 page is a real page in the shell, not a bare framework string", async () => {
  const { html } = await ssr("/foo/bar");

  // The shell's header and footer. Without these the visitor has a dead end with no way out,
  // which is the state this route was added to replace.
  expect(html).toContain("Skip to content");
  // The footer's legal row (with no standing "Ranked placement is always disclosed." line), and
  // the header's search: a reader on a dead end can look for the
  // page they meant.
  expect(html).toContain('aria-label="Legal"');
  expect(html).toContain('action="/search"');
  // The way out points at the product, not only at the front door.
  expect(html).toContain('href="/tags"');
  expect(html).toContain('href="/daily"');
});

test("the 404 page tells a crawler not to keep it, and offers nothing to canonicalise", async () => {
  const { html } = await ssr("/foo/bar");

  expect(html).toMatch(/<meta[^>]*name="robots"[^>]*content="noindex"/i);
  // Canonicalising a dead end asks a crawler to index the address we just said holds nothing.
  expect(canonicalHrefs(html)).toEqual([]);
});

/**
 * The OTHER two 404s say the same thing to a crawler.
 *
 * Each needs the status, no canonical AND `noindex`, as the catch-all above has: the status
 * alone is not enough, because status and `noindex` answer different questions, one for the agent reading the response line and one for
 * the crawler deciding what to retain — and spec 016 requires both outright: FR-022 for an empty
 * tag coordinate, FR-023 for an invalid or nonexistent daily archive.
 *
 * Fetched raw rather than through a browser, because the assertion is about the bytes a crawler
 * receives, and both branches render server-side behind a `deferStream` read.
 */
test("an unclaimed tag board tells a crawler not to keep it, and still offers the claim door", async () => {
  const { status, html } = await ssr("/tag/nobody-has-claimed-this-016");

  expect(status).toBe(404);
  // Which branch rendered: the tag route's, not the catch-all's.
  expect(html).toContain("unclaimed on Ever Now");
  expect(html).toMatch(/<meta[^>]*name="robots"[^>]*content="noindex/i);
  expect(canonicalHrefs(html)).toEqual([]);
  // `follow`, not a blanket refusal: FR-022 calls this a claim/mint surface, and the door on it
  // is the point of the page. A `noindex` that also said `nofollow` would wall off the one link
  // this 404 exists to offer.
  expect(html).toMatch(/<meta[^>]*name="robots"[^>]*content="noindex,\s*follow"/i);
  expect(html).toContain("data-claim-cta");
});

test("a daily archive with no board tells a crawler not to keep it", async () => {
  const { status, html } = await ssr("/daily/not-a-date");

  expect(status).toBe(404);
  expect(html).toContain("No board for this day");
  expect(html).toMatch(/<meta[^>]*name="robots"[^>]*content="noindex,\s*follow"/i);
  expect(canonicalHrefs(html)).toEqual([]);
});

/**
 * The control for the two above, and the reason they are not a blanket "every page is noindex".
 *
 * A board that DOES exist is the product's most valuable indexable page. If a refactor moved the
 * `noindex` up out of the 404 branch, the two tests above would still pass and the market would
 * quietly disappear from search.
 */
test("CONTROL: a frozen day that DOES have a board carries no noindex and one canonical", async () => {
  const { status, html } = await ssr("/daily");
  expect(status).toBe(200);
  expect(html).not.toMatch(/<meta[^>]*name="robots"[^>]*content="noindex/i);
  expect(canonicalHrefs(html)).toHaveLength(1);
});

// ── controls: the splat must not have eaten the app ───────────────────────────────────────────

test("CONTROL: the index still answers 200 and is the board", async () => {
  const { status, html } = await ssr("/");
  expect(status).toBe(200);
  expect(html).not.toContain("This page does not exist");
});

test("CONTROL: a real seller page still answers 200", async () => {
  const handle = uniqueHandle("e404-ctl");
  await putListing(handle, { blockMinutes: 60, floorMinor: 7000, currency: "USD" });

  const { status, html } = await ssr(`/@${handle}`);
  expect(status).toBe(200);
  expect(html).toContain(handle);
  expect(html).not.toContain("This page does not exist");
});

test("CONTROL: a tag board still answers for itself", async () => {
  const { status } = await ssr("/tags");
  expect(status).toBe(200);
});

/**
 * The sharpest control. These two are 404s owned by `[handle].tsx`, not by the catch-all — a splat
 * that had captured them would keep every status assertion green while rendering the wrong page,
 * so the body text is what separates them.
 */
test("CONTROL: a single-segment 404 is still answered by the handle route, not the catch-all", async () => {
  // A well-formed handle nobody holds, and a malformed one: different code paths, both owned by
  // `[handle].tsx`.
  for (const path of [`/@${uniqueHandle("e2e-unclaimed")}`, "/UPPER"]) {
    const { status, html } = await ssr(path);
    expect(status).toBe(404);
    expect(html).not.toContain("It may have moved, or the link was wrong.");
  }
});

/**
 * Review A8: the market route's two 404 branches are PAGES, with the same rhythm the /404 and
 * /500 surfaces already have.
 *
 * They render inside `main.market-page`, which carries none of `.page-prose`'s vertical spacing,
 * so the heading sat against the top of the canvas and the two paragraphs ran together as one
 * block — on the surface whose most likely reader is the person who wants that handle.
 */
for (const [what, path, kicker] of [
  ["a handle nobody holds", "/nobody-holds-this-name", "Handle available"],
  ["a reserved name", "/admin", "Error 404"],
] as const) {
  test(`the market 404 for ${what} reads as a page, not a crammed string`, async ({ page }) => {
    const response = await page.goto(path);
    expect(response?.status()).toBe(404);

    // The kicker names the status before the heading does, exactly as /404 and /500 do.
    await expect(page.locator("main .kicker")).toHaveText(kicker);
    const measured = await page.evaluate(() => {
      const branch = document.querySelector(".market-404");
      if (!branch) return null;
      const paragraphs = [...branch.querySelectorAll("p:not(.kicker)")];
      return {
        headingSize: Number.parseFloat(
          getComputedStyle(branch.querySelector("h1") as Element).fontSize,
        ),
        paragraphs: paragraphs.length,
        gapBetween: paragraphs[1]
          ? Number.parseFloat(getComputedStyle(paragraphs[1]).marginTop)
          : 0,
        lineHeight: paragraphs[0]
          ? Number.parseFloat(getComputedStyle(paragraphs[0]).lineHeight)
          : 0,
      };
    });
    expect(measured, "the branch must render inside .market-404").not.toBeNull();
    expect(measured?.paragraphs).toBeGreaterThanOrEqual(2);
    // The two paragraphs are separated rather than run together, and the prose is set at the
    // loose leading the other prose pages use.
    expect(measured?.gapBetween).toBeGreaterThan(8);
    expect(measured?.lineHeight).toBeGreaterThan(20);
    expect(measured?.headingSize).toBeGreaterThan(24);
  });
}

/**
 * CONTROL for the two above: a page that is NOT one of those branches carries no `.market-404`
 * at all. Without it, a selector that matched everything — or a rule applied site-wide — would
 * pass them both while proving nothing about the 404s.
 *
 * It navigates to a REAL SELLER, not to `/`. The branches under test are both branches of
 * `routes/[handle].tsx`, so the 200 branch of that same route is the only place a `.market-404`
 * could leak into a page that must not have one; the home board is a different route and would
 * have exonerated the route without ever entering it.
 */
test("CONTROL: a real seller page is not a market-404 branch", async ({ page }) => {
  const seller = uniqueHandle("ctl-live");
  await putListing(seller, { blockMinutes: 60, floorMinor: 6_000 });

  await page.goto(`/@${seller}`);
  // The 200 branch of the very route the two tests above exercise.
  await expect(page.locator(".market-panel")).toBeVisible();
  await expect(page.locator(".market-404")).toHaveCount(0);
});

test("a script this build does not have is a 404 no cache may keep", async () => {
  // During a release a new page can ask an old pod for its script. Cloudflare keeps a bare 404 on
  // a `.js` address for three minutes, so one such miss would break that script for everybody.
  const missing = await fetch(`${E2E_WEB}/not-in-this-build.js`);
  expect(missing.status).toBe(404);
  expect(missing.headers.get("cache-control")).toBe("no-store");
  // The control: a script that is there keeps its own rule.
  const present = await fetch(`${E2E_WEB}/shell.js`);
  expect(present.status).toBe(200);
  expect(present.headers.get("cache-control")).toBe("public, max-age=0, must-revalidate");
});

// SPDX-License-Identifier: Apache-2.0
/**
 * Matrix row 72, the e2e half — **no third-party request, and therefore nothing to consent to.**
 *
 * # The claim, and why it is one assertion rather than two
 *
 * Ever Now counts its own traffic on its own server. That is a product decision with a visible
 * consequence: there is nothing on this site that another company watches, so there is nothing to
 * ask a reader's permission for. The moment one third-party script lands that stops being true.
 *
 * So this spec walks the pages a first visit actually touches and requires that **every single
 * request goes to this site's own origin**. Not "no known trackers": an allow-list of bad domains
 * is a list somebody has to keep, and the failure it misses is the one nobody had heard of yet.
 * The set of origins is compared for EQUALITY against exactly one — this stack's own.
 *
 * # The controls
 *
 * An assertion about requests that were never made would pass on a page that failed to load. So
 * every route is checked to have rendered, the captured requests are checked to include the
 * document AND the live bundle each page ships, and the count is checked to be non-trivial before
 * the origin set is allowed to mean anything.
 *
 * # The cookie notice is a notice, not a consent gate
 *
 * All three Ever Now sites carry a cookie notice (D74 §2.22), so this file does not assert that
 * there is no bar at all.
 *
 * What it proves is the fact underneath — this site gates nothing — so the bar is a NOTICE and not
 * a consent gate. The words a consent wall is made of must not appear, because a fake Accept and a
 * fake Reject over nothing optional is a dishonesty in itself. That is checked in the presence of
 * the bar, and the pairing with the policy stands: a notice must never be what a site puts up
 * INSTEAD of writing `/cookies`.
 */

import { expect, test } from "@playwright/test";
import { ORIGIN, putListing, uniqueHandle } from "./helpers";

/**
 * The routes a first visit touches: the board, a real seller, the tag pages, the docs, and the
 * legal set. Deliberately spanning every page CLASS the shell renders — a third-party script added
 * to one template rather than to the shell would hide from a spec that only ever loaded the home
 * page.
 */
const FIRST_VISIT = ["/", "/tags", "/stats", "/docs", "/pricing", "/tos", "/cookies"] as const;

test("every byte this site fetches comes from this site", async ({ page }) => {
  const requests: string[] = [];
  page.on("request", (request) => requests.push(request.url()));

  // A real seller page as well as the static ones: it is the page that carries the market client,
  // the live stream and an avatar, which is where a third party would most plausibly appear.
  const handle = uniqueHandle("privacy");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6_000 });

  for (const route of [...FIRST_VISIT, `/@${handle}`]) {
    const response = await page.goto(route);
    expect(response?.status(), `${route} should render`).toBeLessThan(400);
    // The control that this route actually produced a page rather than an empty document.
    await expect(page.locator("h1").first()).toBeVisible();
    await page.waitForLoadState("networkidle");
  }

  // ── The controls, before the claim ────────────────────────────────────────
  //
  // Requests were captured, they include the documents themselves, and they include the live
  // bundle every page ships. Without these three the assertion below would be equally satisfied by
  // a listener that heard nothing at all.
  expect(requests.length).toBeGreaterThan(FIRST_VISIT.length);
  expect(requests).toContain(`${ORIGIN}/`);
  expect(requests.some((url) => url.endsWith("/live.js"))).toBe(true);

  // ── The claim ─────────────────────────────────────────────────────────────
  //
  // Equality against exactly one origin, not a search for known trackers: a deny-list is a list
  // somebody has to maintain, and the request it misses is the one nobody had heard of yet.
  const origins = [...new Set(requests.map((url) => new URL(url).origin))].sort();
  expect(origins).toEqual([ORIGIN]);
});

/**
 * The cookie notice: a NOTICE, and provably not a consent wall.
 *
 * This test does not assert that there is no bar at all: all three Ever Now sites carry a cookie
 * notice (D74 §2.22).
 *
 * The fact underneath is that this site gates nothing, which the test above proves by comparing
 * every request's origin for equality against exactly one. So the bar asks for nothing and
 * switches nothing on or off, and the words a CONSENT WALL is made of must not appear. A banner
 * offering "Accept all" and "Reject all" where nothing is optional would be a control whose only
 * behaviour is to look like one, and that is the failure this list looks for, in the presence of
 * the bar.
 */
test("the cookie notice is a notice, not a consent wall, and it stays dismissed", async ({
  page,
}) => {
  await page.goto("/");
  await expect(page.locator("h1").first()).toBeVisible();

  // It is there on a first visit. A named landmark, not a modal.
  const notice = page.getByRole("complementary", { name: "Cookie notice" });
  await expect(notice).toBeVisible();
  await expect(page.locator('[role="dialog"]')).toHaveCount(0);

  // The words a consent wall is made of. Searched case-insensitively across the whole rendered
  // page, so a fake choice cannot hide behind a class name this spec did not guess.
  const text = ((await page.locator("body").textContent()) ?? "").toLowerCase();
  for (const phrase of [
    "accept all",
    "reject all",
    "we use cookies",
    "manage preferences",
    "cookie settings",
    "consent",
  ]) {
    expect(text, `the front page must not say "${phrase}"`).not.toContain(phrase);
  }
  // One control, and it acknowledges — it does not "accept". Two buttons here would be the fake
  // choice above wearing different words.
  await expect(notice.getByRole("button")).toHaveCount(1);
  // It does not block the page it sits over: the header is still clickable with the bar up.
  await expect(page.getByRole("navigation", { name: "Sections" })).toBeVisible();

  // ── The pair ──────────────────────────────────────────────────────────────
  //
  // A notice must mean the policy exists — never that a bar was put up instead of writing one.
  // The policy is reachable from the bar itself, and it is a real page with its own heading.
  await notice.getByRole("link", { name: /cookie policy/i }).click();
  await expect(page).toHaveURL(/\/cookies$/);
  await expect(page.locator("h1")).toBeVisible();
  const policy = ((await page.locator("body").textContent()) ?? "").toLowerCase();
  expect(policy).toContain("cookie");

  // ── It stays dismissed ────────────────────────────────────────────────────
  //
  // A form POST, so this is the no-script path as well: the acknowledgement is a cookie written
  // by the server, and the reader lands back where they were rather than on some other page.
  await page.getByRole("complementary", { name: "Cookie notice" }).getByRole("button").click();
  await expect(page).toHaveURL(/\/cookies$/);
  await expect(page.getByRole("complementary", { name: "Cookie notice" })).toHaveCount(0);
  // Across a navigation, and across a reload — the state is a cookie, not a page's memory.
  await page.goto("/");
  await expect(page.locator("h1").first()).toBeVisible();
  await expect(page.getByRole("complementary", { name: "Cookie notice" })).toHaveCount(0);
});

/**
 * The known-good control for the absence above.
 *
 * "The bar is gone after dismissal" is an absence assertion, and an absence assertion passes just
 * as happily when the bar never rendered at all — which is the state an earlier version of this
 * file asserted, so it is a live failure mode here rather than a theoretical one. A browser that has
 * never dismissed it must still SEE it.
 */
test("a browser that has not dismissed the notice is still shown it", async ({ browser }) => {
  const context = await browser.newContext();
  const page = await context.newPage();
  try {
    await page.goto(`${ORIGIN}/tags`);
    await expect(page.locator("h1").first()).toBeVisible();
    await expect(page.getByRole("complementary", { name: "Cookie notice" })).toBeVisible();
  } finally {
    await context.close();
  }
});

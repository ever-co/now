// SPDX-License-Identifier: Apache-2.0
/**
 * `/stats` is LIVE (spec 016 US3 + 019 US8, ruling D64).
 *
 * The transparency page's whole claim is that its figures are the database's. A page arguing that
 * cannot be the one page on the site whose numbers stop at first paint — so a claim landing on a
 * board must move a tile, in place, with no reload and no framework runtime; and when the stream
 * is gone the page must SAY the figures are as of a moment, rather than showing a frozen number
 * that looks current.
 *
 * Both halves are asserted here, and the second is the control for the first: the killed-stream
 * test is what proves the patched tile in the first test was patched by the live layer rather than
 * by a reload, a poll, or the server having rendered the new figure all along.
 *
 * The SERVER-SIDE half of row 13 — that the numbers are in the raw HTML at all — is asserted on
 * the raw response in `meta-pages.spec.ts`, where a browser cannot paper over it.
 */

import { expect, test } from "@playwright/test";
import { postClaim, uniqueHandle } from "./helpers";

const TILE = '[data-counter="rank_spend_today_minor"]';

test("a rank claim patches a /stats tile in place, with no runtime on the page", async ({
  page,
}) => {
  // The subscription must exist BEFORE the claim is posted: there is no replay on this stream
  // (`Last-Event-ID` is emitted but not consumed), so an event published into the gap between
  // first paint and `EventSource` connecting is one this page never hears — and the test would be
  // measuring a race rather than the feature.
  const streamOpen = page.waitForResponse((response) => response.url().includes("/rt/sse"));
  await page.goto("/stats");
  const tile = page.locator(TILE);
  await expect(tile).toBeVisible();
  await streamOpen;

  // Pin the page's identity: a marker a navigation would destroy, and a handle to the tile NODE
  // itself, which a re-render would orphan.
  await page.evaluate(() => {
    (window as unknown as { __e2eNoReload: number }).__e2eNoReload = 13;
  });
  const tileNode = await page.evaluateHandle(
    () => document.querySelector('[data-counter="rank_spend_today_minor"]') as Element,
  );
  const before = Number(await tile.getAttribute("data-raw"));
  const beforeText = (await tile.textContent()) ?? "";
  expect(Number.isFinite(before)).toBe(true);
  expect(beforeText).toMatch(/^\$[\d,]+\.\d{2}$/);
  // The methodology note is part of the acceptance, not decoration: it is the sentence that makes
  // the moving figures believable, and it must survive the page becoming live.
  //
  // It is TWO paragraphs, which is why this addresses the first by index rather
  // than by class alone. The claim about the DATABASE and the claim about LIVENESS are separate
  // claims and were separately true and false: the numbers really are the product's own, and
  // "the tiles update in place as the market moves" was not true of five of the eight, because
  // `counters.js` refreshes on `rank.claimed` and a settled sale publishes on `seller/{handle}`.
  const methodology = page.locator(".stat-methodology");
  await expect(methodology.first()).toContainText(
    "Computed live from the same database the product runs on, with no analytics mirror.",
  );
  // The second paragraph is the one THIS test is the proof of: it says three tiles move on a
  // claim, and the rest of this test lands a claim and watches one move.
  await expect(methodology.nth(1)).toContainText("Three of the eight tiles update in place");
  await expect(methodology.nth(1)).toContainText("a rank claim is the only event");

  // A real claim on a real board, through the product surface — the same event a seller buying
  // today's placement publishes. It lands on `boards//human`, which is what the grid subscribes
  // to, and it can only push today's rank spend UP.
  await postClaim({
    seller: uniqueHandle("stats-live"),
    tag: uniqueHandle("stats-tag"),
    amountMinor: 2_300,
  });

  // Other workers claim concurrently, so the assertion is that the figure GREW — never an exact
  // number, which would be a race against the rest of the suite.
  await expect
    .poll(async () => Number(await tile.getAttribute("data-raw")), { timeout: 15_000 })
    .toBeGreaterThan(before);
  // The text moved with the attribute. A tile whose machine-readable half updates while the
  // human-readable half sits frozen is the worst of both, and it is exactly what a patcher writing
  // only the attribute would produce.
  await expect(tile).not.toHaveText(beforeText);
  await expect(tile).toHaveText(/^\$[\d,]+\.\d{2}$/);

  // No navigation happened — the marker survived…
  expect(
    await page.evaluate(() => (window as unknown as { __e2eNoReload: number }).__e2eNoReload),
  ).toBe(13);
  // …and the node the page loaded with IS the node now showing the new figure: patched in place,
  // never replaced.
  expect(
    await page.evaluate(
      (el) => el === document.querySelector('[data-counter="rank_spend_today_minor"]'),
      tileNode,
    ),
  ).toBe(true);

  // Nothing was displaced by the update: the tile grid sits where it sat.
  await expect(page.locator(".stale-note")).toHaveCount(0);

  // And it did all of that with no framework runtime on the page — the control for the claim that
  // being live never required one. `entry-client` is the discriminator `serve.mjs` itself uses.
  expect(await page.locator('script[src*="entry-client"]').count()).toBe(0);
  // The bundle it DID load is the counter one, not the board patcher: `/stats` has no board, and
  // spec 001 NFR-1's budget is per visitor.
  expect(await page.locator('script[src="/counters.js"]').count()).toBe(1);
  expect(await page.locator('script[src="/live.js"]').count()).toBe(0);
});

/**
 * The control, and the second half of the acceptance: a killed stream must produce the as-of
 * label — not a frozen tile that still looks current.
 *
 * This is what gives the first test its meaning. If a tile moved with the stream blocked, the
 * movement there was never the live layer's doing.
 */
test("a killed stream freezes the tiles and says as of when, over them rather than under", async ({
  page,
}) => {
  // Refused at the network, which is what a dropped connection looks like to the page.
  await page.route("**/rt/sse**", (route) => route.abort());
  await page.goto("/stats");

  const tile = page.locator(TILE);
  await expect(tile).toBeVisible();
  const frozenRaw = await tile.getAttribute("data-raw");
  const frozenText = (await tile.textContent()) ?? "";

  // The label: the page says the figures are as of a moment, in UTC and 24-hour like every other
  // stamp on the site (D36) — never the reader's local 12-hour clock.
  const note = page.locator(".stale-note");
  await expect(note).toBeVisible();
  await expect(note).toHaveText(/Live updates paused, showing values as of \d{2}:\d{2} UTC/);
  await expect(note).toHaveAttribute("role", "status");

  // The figures stay: they were true when the server wrote them, and blanking them would replace
  // an old truth with no information at all.
  await expect(tile).toHaveAttribute("data-raw", String(frozenRaw));
  await expect(tile).toHaveText(frozenText);

  // A claim now moves nothing here — the page cannot hear it. That is the point of the label.
  await postClaim({
    seller: uniqueHandle("stats-dead"),
    tag: uniqueHandle("stats-dead-tag"),
    amountMinor: 4_100,
  });
  await page.waitForTimeout(3_000);
  await expect(tile).toHaveAttribute("data-raw", String(frozenRaw));

  // The note FLOATS over the grid rather than pushing it down: the layout-shift budget is zero,
  // and a notice that displaced every tile would be the shift its own surface exists to prevent.
  const overlaps = await page.evaluate(() => {
    const element = document.querySelector(".stale-note");
    return element ? getComputedStyle(element).position : null;
  });
  expect(overlaps).toBe("absolute");
});

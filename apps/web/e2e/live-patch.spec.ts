// SPDX-License-Identifier: Apache-2.0
/**
 * US2 + D64 — the ascending auction is live on every open page: a rival's bid patches the
 * leader amount and the minimum-next-bid IN PLACE over SSE, with no reload and no node
 * replacement. Two real browser contexts, one seller, money moving between them.
 */

import { expect, test } from "@playwright/test";
import { accountBid, postClaim, putListing, signInBrowser, uniqueHandle } from "./helpers";

test("a bid in one browser patches the other in place via SSE", async ({ browser }) => {
  const handle = uniqueHandle("e2e-live");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6000 });
  // A buy-now purchase opens the rolling auction for the next slot at the ratcheted floor.
  const opener = await accountBid(handle, {
    as: "opener",
    amountMinor: 6000,
    idempotencyKey: `${handle}-open`,
  });
  expect(opener.outcome).toBe("won");

  const contextA = await browser.newContext();
  const contextB = await browser.newContext();
  // Both browsers signed in, as two DIFFERENT buyers: A places the bid, B is the bystander whose
  // page must patch in place. Under the launch posture an anonymous A cannot bid at all, and this
  // spec is about the SSE patch rather than about the gate.
  await signInBrowser(contextA, `bidder-${handle}`);
  await signInBrowser(contextB, `watcher-${handle}`);
  const pageA = await contextA.newPage();
  const pageB = await contextB.newPage();
  await pageA.goto(`/@${handle}`);
  await pageB.goto(`/@${handle}`);
  await expect(pageA.locator("[data-market]")).toHaveAttribute("data-mode", "auction");
  await expect(pageB.locator("[data-leader]")).toHaveText("No bids yet");

  // Pin page B's identity before anything happens: a window marker that a navigation would
  // destroy, and a handle to the actual leader NODE that a re-render would orphan.
  await pageB.evaluate(() => {
    (window as unknown as { __e2eNoReload: number }).__e2eNoReload = 42;
  });
  const leaderNodeB = await pageB.evaluateHandle(
    () => document.querySelector("[data-leader]") as Element,
  );

  // Page A bids $70 — real form, real POST, real hold.
  await pageA.locator(".bid-amount").fill("70");
  await pageA.locator("[data-bid-submit]").click();
  await expect(pageA.locator("[data-bid-status]")).toContainText("You lead");
  await expect(pageA.locator("[data-bid-status]")).toContainText("$73.50 committed");

  // Page B hears it on the stream: leader and minimum-next-bid update in place. D80's $5 floor
  // binds below $100; the server-computed value rides the event and the client cannot derive it.
  await expect(pageB.locator("[data-leader]")).toHaveAttribute("data-minor", "7000");
  await expect(pageB.locator("[data-leader]")).toHaveText("$70.00");
  await expect(pageB.locator("[data-min-bid]")).toHaveAttribute("data-minor", "7500");
  await expect(pageB.locator("[data-min-bid]")).toHaveText("$75.00");
  // The bid form's client-side gate was patched too.
  await expect(pageB.locator("[data-bid-form]")).toHaveAttribute("data-min-minor", "7500");

  // No navigation happened — the marker survived…
  expect(
    await pageB.evaluate(() => (window as unknown as { __e2eNoReload: number }).__e2eNoReload),
  ).toBe(42);
  // …and the node the page loaded with IS the node now showing the new value: patched, never
  // replaced (values patch in place; structure never patches).
  expect(await leaderNodeB.evaluate((el) => el.getAttribute("data-minor"))).toBe("7000");
  expect(
    await pageB.evaluate((el) => el === document.querySelector("[data-leader]"), leaderNodeB),
  ).toBe(true);

  // Page B bids exactly the minimum it was shown — the displayed number is a real promise.
  await pageB.locator(".bid-amount").fill("75");
  await pageB.locator("[data-bid-submit]").click();
  await expect(pageB.locator("[data-bid-status]")).toContainText("You lead");

  // And page A sees the counter-bid live.
  await expect(pageA.locator("[data-leader]")).toHaveAttribute("data-minor", "7500");
  await expect(pageA.locator("[data-leader]")).toHaveText("$75.00");

  await contextA.close();
  await contextB.close();
});

/**
 * D64 on a page with no framework runtime at all: `/about` ships pre-built HTML and its counter
 * strip still moves after paint, driven by the board stream and re-read from `/v1/stats`.
 *
 * This is the acceptance's second clause. The first — that the figures are in the SERVER HTML —
 * is asserted on the raw response in `meta-pages.spec.ts`, where a browser cannot paper over it.
 */
test("a rank claim moves /about's counters in place, with no runtime on the page", async ({
  page,
}) => {
  // The subscription must exist BEFORE the claim is posted. There is no replay on this stream
  // (`Last-Event-ID` is emitted but not consumed), so an event published into the gap between
  // first paint and `EventSource` connecting is one this page never hears about — and the test
  // would then be measuring a race rather than the feature.
  const streamOpen = page.waitForResponse((response) => response.url().includes("/rt/sse"));
  await page.goto("/about");
  const counter = page.locator('[data-counter="rank_spend_today_minor"]');
  await expect(counter).toBeVisible();
  await streamOpen;

  // Pin the page's identity the way the board spec does: a marker a navigation would destroy, and
  // a handle to the counter NODE itself, which a re-render would orphan.
  await page.evaluate(() => {
    (window as unknown as { __e2eNoReload: number }).__e2eNoReload = 7;
  });
  const counterNode = await page.evaluateHandle(
    () => document.querySelector('[data-counter="rank_spend_today_minor"]') as Element,
  );
  const before = Number(await counter.getAttribute("data-raw"));
  const beforeText = (await counter.textContent()) ?? "";
  expect(Number.isFinite(before)).toBe(true);
  expect(beforeText).toMatch(/^\$[\d,]+\.\d{2}$/);

  // A real claim on a real board, through the product surface — the same event a seller buying
  // today's placement publishes. It lands on `boards//human`, which is what the strip subscribes
  // to, and it can only push today's rank spend UP.
  await postClaim({
    seller: uniqueHandle("about-live"),
    tag: uniqueHandle("about-tag"),
    amountMinor: 1_700,
  });

  // The strip re-reads the totals. Other workers claim concurrently, so the assertion is that the
  // figure GREW — never an exact number, which would be a race against the rest of the suite.
  await expect
    .poll(async () => Number(await counter.getAttribute("data-raw")), { timeout: 15_000 })
    .toBeGreaterThan(before);
  // The text moved with the attribute. A strip whose machine-readable half updates while the
  // human-readable half sits frozen is the worst of both — and it is exactly what a patcher that
  // wrote only the attribute would produce.
  await expect(counter).not.toHaveText(beforeText);
  await expect(counter).toHaveText(/^\$[\d,]+\.\d{2}$/);

  // No navigation happened — the marker survived…
  expect(
    await page.evaluate(() => (window as unknown as { __e2eNoReload: number }).__e2eNoReload),
  ).toBe(7);
  // …and the node the page loaded with IS the node now showing the new figure: patched in place,
  // never replaced.
  expect(
    await page.evaluate(
      (el) => el === document.querySelector('[data-counter="rank_spend_today_minor"]'),
      counterNode,
    ),
  ).toBe(true);

  // And it did all of that with no framework runtime on the page — the control for the claim that
  // being live never required one. `entry-client` is the discriminator `serve.mjs` itself uses.
  expect(await page.locator('script[src*="entry-client"]').count()).toBe(0);
});

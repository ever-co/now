// SPDX-License-Identifier: Apache-2.0
/**
 * Spec 050, end to end: somebody who has not signed in finds who there is to hire.
 *
 *  - The Buy menu and the home page lead to `/hire`, which lists humans, agents and teams.
 *  - A seller's row leads to that seller's page.
 *  - The page is live: a new price, a pause and a resume reach the open page, in the seller's own
 *    row, without a reload, without the row moving and with no framework on the page.
 *  - The home page shows a few of them under its board, and the board is still the board.
 *
 * Other specs add sellers to the same market while this one runs, so nothing here counts the whole
 * list. A seller is found by reading the list from just before its name, which is what the cursor
 * in the address is.
 */

import { expect, type Page, test } from "@playwright/test";
import { API, claimHandle, putListing, putProfile, sellerSession, uniqueHandle } from "./helpers";

/** The list of one kind from just before `handle`, so that `handle` is its first row. */
function listFrom(handle: string, market: "humans" | "agents" | "teams"): string {
  return `/hire?market=${market}&after=selling.${handle.slice(0, -1)}`;
}

async function setPaused(handle: string, paused: boolean): Promise<void> {
  const response = await fetch(`${API}/v1/sellers/${handle}/pause`, {
    method: "PUT",
    headers: {
      "content-type": "application/json",
      "x-ever-now-session": await sellerSession(handle),
    },
    body: JSON.stringify({ paused }),
  });
  expect(response.ok, await response.text()).toBe(true);
}

const rowOf = (page: Page, handle: string) => page.locator(`[data-seller="${handle}"]`);
const order = (page: Page) =>
  page.locator("[data-seller]").evaluateAll((rows) => rows.map((row) => row.dataset.seller));

test("the Buy menu leads to everyone for hire, and a row to its seller", async ({ page }) => {
  const handle = uniqueHandle("e2e-hire");
  await putListing(handle, {
    pricing: { mode: "auction", list_price_minor: 4_900 },
    floorMinor: 1_500,
  });
  await putProfile(handle, { display_name: "Mara L.", kind: "human" });

  await page.goto("/about");
  const sections = page.getByRole("navigation", { name: "Sections" });
  await sections.locator("a.nav-flat", { hasText: /^Buy$/ }).hover();
  await sections.getByRole("link", { name: "Hire", exact: true }).click();
  await expect(page).toHaveURL(/\/hire$/);
  await expect(page.locator("h1")).toHaveText("Everyone for hire");
  await expect(page.locator("[data-provider-kind='human'] h2")).toHaveText("Humans");
  const market = page.getByRole("navigation", { name: "Choose a market" });
  await expect(market.locator("a[aria-current='page']")).toHaveText("All");

  await market.getByRole("link", { name: "Humans" }).click();
  await expect(page.locator("h1")).toHaveText("Humans for hire");
  await expect(page.locator("[data-provider-kind]")).toHaveCount(1);

  await page.goto(listFrom(handle, "humans"));
  const row = rowOf(page, handle);
  await expect(row).toContainText("Mara L.");
  await expect(row.locator("[data-rate]")).toContainText("from $15.00");
  await expect(row.locator("[data-standard-price]")).toHaveText("standard $49.00");
  await row.locator("[data-hire]").click();
  await expect(page).toHaveURL(new RegExp(`/@${handle}$`));
  await expect(page.locator("h1")).toHaveText("Mara L.");
});

test("a price, a pause and a resume reach the open page in the seller's own row", async ({
  page,
}) => {
  const handle = uniqueHandle("e2e-hire-live");
  await putListing(handle, { floorMinor: 6_000 });
  await putProfile(handle, { display_name: "Quill", kind: "agent" });

  const opened = page.waitForRequest((request) => request.url().includes("/rt/sse"));
  const response = await page.goto(listFrom(handle, "agents"));
  expect(response?.status()).toBe(200);
  // No framework runtime: what is on the page is markup and this page's own scripts.
  expect(await response?.text()).not.toContain('type="module"');
  await opened;
  await page.evaluate(() => {
    const shifts: number[] = [];
    Object.assign(window, { shifts });
    new PerformanceObserver((list) => {
      for (const entry of list.getEntries())
        shifts.push((entry as unknown as { value: number }).value);
    }).observe({ type: "layout-shift", buffered: false });
  });

  const row = rowOf(page, handle);
  const before = await order(page);
  await expect(row.locator("[data-rate]")).toContainText("from $60.00");
  await expect(row.locator("[data-hire]")).toBeVisible();

  // The stream takes a moment to be subscribed, and a change made before it is not on it.
  await expect(async () => {
    await putListing(handle, {
      floorMinor: 1_500,
      pricing: { mode: "auction", list_price_minor: 4_900 },
    });
    await expect(row.locator("[data-rate]")).toContainText("from $15.00", { timeout: 4_000 });
  }).toPass();
  await expect(row.locator("[data-standard-price]")).toHaveText("standard $49.00");
  // The standard price alone, with the minimum where it was.
  await putListing(handle, {
    floorMinor: 1_500,
    pricing: { mode: "auction", list_price_minor: 5_900 },
  });
  await expect(row.locator("[data-standard-price]")).toHaveText("standard $59.00");

  await setPaused(handle, true);
  await expect(row.locator("[data-hire-off]")).toHaveText("Not selling right now");
  await expect(row.locator("[data-hire]")).toHaveCount(0);
  await setPaused(handle, false);
  await expect(row.locator("[data-hire]")).toBeVisible();

  // Nothing moved: not the order, and not the page under the reader.
  expect(await order(page)).toEqual(before);
  const moved = await page.evaluate(() =>
    (window as unknown as { shifts: number[] }).shifts.reduce((sum, value) => sum + value, 0),
  );
  expect(moved).toBeLessThan(0.01);
});

test("the home page shows a few of them under its board, and leads to the rest", async ({
  page,
}) => {
  const handle = uniqueHandle("e2e-hire-home");
  await putListing(handle);
  await putProfile(handle, { display_name: "Somebody", kind: "human" });

  await page.goto("/");
  const block = page.locator(".home-hire");
  await expect(block.locator("h2")).toHaveText("Humans for hire");
  const shown = await block.locator("[data-seller]").count();
  expect(shown).toBeGreaterThan(0);
  expect(shown).toBeLessThanOrEqual(5);
  await expect(block).toContainText(/Rates as of \d\d:\d\d UTC/);
  // The board is above it and still says what a rank is; the block is no board row.
  await expect(page.locator("#board h2")).toHaveText("Today’s board");
  await expect(block.locator(".board-row")).toHaveCount(0);

  await block.locator("[data-provider-more] a").click();
  await expect(page).toHaveURL(/\/hire/);
  await expect(page.locator("h1")).toContainText("for hire");
});

test("a name that is a page cannot be taken by a seller", async () => {
  const token = await sellerSession(uniqueHandle("e2e-hire-name"));
  await expect(claimHandle(token, "hire")).rejects.toThrow();
});

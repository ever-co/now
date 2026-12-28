// SPDX-License-Identifier: Apache-2.0
/**
 * Board filters in a real browser on a real stack (spec 036 phase B).
 *
 * `src/board-filters.ssr.test.tsx` holds the markup over a faked API. What only this stack can
 * hold is the round trip: a form submitted with no JavaScript, through `serve.mjs`'s `308`, to the
 * API's own owners' answer — and the status codes `serve.mjs` writes, which the route's own
 * redirect cannot (the router flattens it to 302).
 *
 * The board is one this spec builds on a tag nobody else claims on, with two people whose prices
 * point opposite ways to their ranks: the one who paid most for rank sells at $60 an hour, the one
 * who paid least at $20. A filter that did nothing would still list both, in paid order.
 */
import { expect, test } from "@playwright/test";

import { E2E_WEB } from "./global-setup";
import { postClaim, putListing, uniqueHandle } from "./helpers";

/** A board of two: `dear` ranks #1 and sells at $60/h, `cheap` ranks #2 and sells at $20/h. */
async function twoSellerBoard(): Promise<{ tag: string; dear: string; cheap: string }> {
  const tag = uniqueHandle("filt").replace(/[^a-z0-9-]/g, "");
  const dear = uniqueHandle("filt-dear");
  const cheap = uniqueHandle("filt-cheap");
  await putListing(dear, { blockMinutes: 60, floorMinor: 6_000 });
  await putListing(cheap, { blockMinutes: 60, floorMinor: 2_000 });
  await postClaim({ seller: dear, tag, amountMinor: 5_000 });
  await postClaim({ seller: cheap, tag, amountMinor: 500 });
  return { tag, dear, cheap };
}

test("the filter bar works with JavaScript off and lands on the canonical URL", async ({
  browser,
}) => {
  const { tag, dear, cheap } = await twoSellerBoard();
  const context = await browser.newContext({ javaScriptEnabled: false });
  const page = await context.newPage();
  const handles = () =>
    page
      .locator(".board-row")
      .evaluateAll((rows) => rows.map((row) => row.getAttribute("data-handle")));
  const ranks = () =>
    page
      .locator(".board-row [data-rank]")
      .evaluateAll((cells) => cells.map((cell) => (cell.textContent ?? "").trim()));

  // The control: unfiltered, both, in paid order.
  await page.goto(`/tag/${tag}`);
  expect(await handles()).toEqual([dear, cheap]);
  // The people's board offers what it can read, and nothing about how a seller is run.
  const bar = page.getByRole("form", { name: "Filter this board" });
  await expect(bar.getByLabel("Rate per hour")).toBeVisible();
  await expect(bar.getByLabel("Starts within")).toBeVisible();
  await expect(bar.getByLabel("Operated by")).toHaveCount(0);

  // An ordinary GET: the untouched "Starts within" is submitted empty, and `serve.mjs` answers
  // that spelling with one 308 to the canonical URL.
  await bar.getByLabel("Rate per hour").selectOption("lt25");
  await bar.getByRole("button", { name: "Filter" }).click();
  await page.waitForURL(`**/tag/${tag}?rate=lt25`);

  // Only the $20 seller — at the rank they hold on the WHOLE board, not renumbered to #1.
  expect(await handles()).toEqual([cheap]);
  expect(await ranks()).toEqual(["#2"]);
  await expect(page.getByText("1 of 2 humans on this board matches.")).toBeVisible();
  // A filtered view is not a page of its own: out of the index, the board as its canonical.
  await expect(page.locator('meta[name="robots"]')).toHaveAttribute("content", "noindex");
  await expect(page.locator('link[rel="canonical"]')).toHaveAttribute(
    "href",
    new RegExp(`/tag/${tag}$`),
  );

  // "Clear filters" is the whole board again.
  await bar.getByRole("link", { name: "Clear filters" }).click();
  await page.waitForURL(new RegExp(`/tag/${tag}$`));
  expect(await handles()).toEqual([dear, cheap]);
  await expect(page.locator('meta[name="robots"]')).toHaveCount(0);
  await context.close();
});

test("a non-canonical filter is ONE 308 to the canonical URL, and that URL is served", async () => {
  const { tag } = await twoSellerBoard();
  for (const [asked, canonical] of [
    [`/tag/${tag}?starts=&rate=LT25`, `/tag/${tag}?rate=lt25`],
    [`/tag/${tag}?starts=7D&rate=lt25`, `/tag/${tag}?rate=lt25&starts=7d`],
    [`/?market=agents&run=Operated`, `/?market=agents&run=operated`],
    // The Teams board (spec 032) reads how a team is run, like the Agents board.
    [`/?market=teams&starts=&run=Operated`, `/?market=teams&run=operated`],
    [`/tag/${tag}?market=teams&rate=LT25`, `/tag/${tag}?market=teams&rate=lt25`],
    // The slug and the filter together are still one hop (the tag lane's 301 carries the filter).
    [`/tag/${tag.toUpperCase()}?rate=LT25`, `/tag/${tag}?rate=lt25`],
  ] as const) {
    const first = await fetch(`${E2E_WEB}${asked}`, { redirect: "manual" });
    expect(first.status, asked).toBe(asked.includes(tag.toUpperCase()) ? 301 : 308);
    expect(first.headers.get("location"), asked).toBe(canonical);
    // ONCE — the CONTROL: the canonical URL is answered, never redirected again.
    const landed = await fetch(`${E2E_WEB}${canonical}`, { redirect: "manual" });
    expect(landed.status, canonical).toBe(200);
  }
});

test("a filter the board cannot read is its 422 error state, never a 500", async ({ page }) => {
  const { tag } = await twoSellerBoard();
  // How a seller is run is not a fact about a person: the API refuses it, and the page says the
  // API's sentence where the rows would be.
  const refused = await page.goto(`/tag/${tag}?run=operated`);
  expect(refused?.status()).toBe(422);
  await expect(page.getByText("this filter does not apply to people")).toBeVisible();
  await expect(page.locator(".board-row")).toHaveCount(0);
  // A value outside its vocabulary is the API's sentence too.
  const bad = await page.goto(`/tag/${tag}?rate=cheap`);
  expect(bad?.status()).toBe(422);
  await expect(page.getByText("`rate` must be")).toBeVisible();
  // Control: a filter it can read is a 200 board.
  expect((await page.goto(`/tag/${tag}?rate=lt25`))?.status()).toBe(200);
});

test("a filter that matches nobody says so, with Clear filters — never blank, never 404", async ({
  page,
}) => {
  const { tag } = await twoSellerBoard();
  const response = await page.goto(`/tag/${tag}?rate=100-plus`);
  expect(response?.status()).toBe(200);
  await expect(page.getByText("No human on this board matches these filters.")).toBeVisible();
  await expect(
    page.locator(".board-section").getByRole("link", { name: "Clear filters" }),
  ).toHaveAttribute("href", `/tag/${tag}`);
});

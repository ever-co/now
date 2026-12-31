// SPDX-License-Identifier: Apache-2.0
/**
 * Spec 049, end to end on the fake rail: a seller whose hour normally costs $49 takes bids from $15.
 *
 *  - The page states both amounts. A free seller's hour goes for the minimum to the first buyer,
 *    who is charged the minimum and the 5% fee, and never the standard price.
 *  - The next hour is a round: a buyer bids the minimum from the page, a rival bids over them, and
 *    the page follows. The standard price stays beside the bids, with no percentage to go stale.
 *  - The seller states, keeps and takes away the standard price from the dashboard form, with no
 *    script involved.
 *
 * The seller with no minimum bid, hired at the standard price, is `fixed-price.spec.ts`.
 */

import { expect, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import {
  accountBid,
  apiSession,
  claimHandle,
  getMarket,
  gotoDashboard,
  putListing,
  putProfile,
  signInBrowser,
  uniqueHandle,
} from "./helpers";

const PROMO = {
  blockMinutes: 60,
  floorMinor: 1_500,
  pricing: { mode: "auction", list_price_minor: 4_900 },
} as const;

test("a free seller is hired at the minimum bid, with the standard price beside it", async ({
  page,
  context,
}) => {
  const handle = uniqueHandle("e2e-promo");
  await signInBrowser(context, `buyer-${handle}`);
  await putListing(handle, PROMO);
  await putProfile(handle, { display_name: "Mara L." });

  await page.goto(`/@${handle}`);
  const market = page.locator("[data-market]");
  await expect(market).toHaveAttribute("data-mode", "buy_now");
  await expect(market.locator("dt").first()).toHaveText("Minimum bid");
  await expect(market.locator("[data-floor]")).toHaveText("$15.00");
  await expect(market.locator("[data-standard-price]")).toHaveText("$49.00 (69% off)");
  await expect(page.locator(".profile-offer [data-standard-price]")).toHaveText(
    "standard $49.00 (up to 69% off)",
  );

  // What will be paid is the minimum and its fee: $15.00 + 5% = $15.75.
  await expect(page.locator(".bid-amount")).toHaveValue("15");
  await expect(page.locator("[data-charged]")).toHaveAttribute("data-minor", "1575");
  const take = page.locator("[data-bid-submit]");
  await expect(take).toHaveText("Take it now");
  await expect(take).toBeEnabled();
  await take.click();
  const status = page.locator("[data-bid-status]");
  await expect(status).toContainText("You won this slot");
  await expect(status).toContainText("Charged $15.75");

  const after = await getMarket(handle);
  expect(after.mode).toBe("auction");
  expect(after.floor_minor).toBe(1_500);
  expect(after.standard_price_minor).toBe(4_900);
});

test("the next hour goes to the highest bid, and the page keeps the standard price beside it", async ({
  page,
  context,
}) => {
  const handle = uniqueHandle("e2e-round");
  await putListing(handle, PROMO);
  await putProfile(handle, { display_name: "Mara L." });
  // Somebody has the hour that is running, so the next one is a round.
  await accountBid(handle, { as: "first", amountMinor: 1_500, idempotencyKey: `first-${handle}` });

  await signInBrowser(context, `buyer-${handle}`);
  await page.goto(`/@${handle}`);
  const market = page.locator("[data-market]");
  await expect(market).toHaveAttribute("data-mode", "auction");
  await expect(market.locator("[data-min-bid]")).toHaveText("$15.00");
  await expect(market.locator("[data-standard-price]")).toHaveText("$49.00");

  const bid = page.locator("[data-bid-submit]");
  await expect(bid).toHaveText("Place bid");
  await expect(bid).toBeEnabled();
  await page.fill(".bid-amount", "15");
  await bid.click();
  await expect(market.locator("[data-leader]")).toHaveText("$15.00");
  await expect(market.locator("[data-min-bid]")).toHaveText("$20.00");

  // A rival under the next minimum changes nothing; at it, they lead and this page follows.
  const under = await accountBid(handle, {
    as: "rival",
    amountMinor: 1_999,
    idempotencyKey: `under-${handle}`,
  });
  expect(under.outcome).toBe("rejected");
  const over = await accountBid(handle, {
    as: "rival",
    amountMinor: 2_000,
    idempotencyKey: `over-${handle}`,
  });
  expect(over.outcome).toBe("leading");
  await expect(market.locator("[data-leader]")).toHaveText("$20.00");
  await expect(market.locator("[data-min-bid]")).toHaveText("$25.00");
  await expect(market.locator("[data-standard-price]")).toHaveText("$49.00");
  await expect(page.locator(".profile-offer [data-standard-price]")).toHaveText("standard $49.00");

  // Bidding passes the standard price: the open page stops comparing with it, as a reload does.
  await accountBid(handle, { as: "keen", amountMinor: 5_000, idempotencyKey: `keen-${handle}` });
  await expect(market.locator("[data-leader]")).toHaveText("$50.00");
  await expect(market.locator("[data-standard-price]")).toBeHidden();
  await page.reload();
  await expect(market.locator("[data-leader]")).toHaveText("$50.00");
  await expect(market.locator("[data-standard-price]")).toHaveCount(0);
});

test("a seller states, keeps and takes away a standard price from the dashboard form", async ({
  browser,
}) => {
  const token = await apiSession(`${uniqueHandle("dash-promo")}@example.test`);
  const handle = uniqueHandle("dash-promo");
  await claimHandle(token, handle);
  const context = await browser.newContext({ javaScriptEnabled: false });
  await context.addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);
  const page = await context.newPage();
  const stated = page.locator("[data-dash-standard-price]");

  await gotoDashboard(page, "sell");
  await page.selectOption("#listing-block", { label: "1 hour" });
  await page.fill("#listing-floor", "15");
  await page.fill("#listing-standard-price", "49");
  await page.getByRole("button", { name: "Create listing" }).click();
  await expect(stated).toHaveText("$49.00/h");
  await expect(page.locator("#listing-standard-price")).toHaveValue("49");
  expect((await getMarket(handle)).standard_price_minor).toBe(4_900);

  // A save about something else keeps it.
  await page.fill("#listing-floor", "20");
  await page.getByRole("button", { name: "Save listing" }).click();
  await expect(page.locator(".dash-facts").first()).toContainText("$20.00");
  const kept = await getMarket(handle);
  expect(kept.floor_minor).toBe(2_000);
  expect(kept.standard_price_minor).toBe(4_900);

  // Emptied, it goes.
  await page.fill("#listing-standard-price", "");
  await page.getByRole("button", { name: "Save listing" }).click();
  await expect(stated).toHaveCount(0);
  const dropped = await getMarket(handle);
  expect(dropped.floor_minor).toBe(2_000);
  expect(dropped.standard_price_minor).toBeUndefined();
  await context.close();
});

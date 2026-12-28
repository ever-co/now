// SPDX-License-Identifier: Apache-2.0
/**
 * US1 — buy-now: an idle seller's first buyer at the price wins instantly, and the page holds
 * D36 the whole way: the exact slot datetime renders BEFORE the purchase control, and the win
 * confirmation carries the same concrete datetimes.
 */

import { expect, test } from "@playwright/test";
import { getMarket, putListing, signInBrowser, uniqueHandle } from "./helpers";

test("buy-now: datetime first, instant win, market flips to auction", async ({ page, context }) => {
  const handle = uniqueHandle("e2e-buy");
  // A signed-in buyer: under the launch posture an anonymous browser cannot bid, and this spec is
  // about what the PAGE does on a successful buy-now, not about who is allowed to attempt one.
  await signInBrowser(context, `buyer-${handle}`);
  await putListing(handle, { blockMinutes: 60, floorMinor: 6000 }); // $60 / hour

  await page.goto(`/@${handle}`);
  await expect(page.locator("[data-market]")).toHaveAttribute("data-mode", "buy_now");

  // The exact slot datetime is on the page BEFORE any bid happens — as server-rendered text,
  // not something a later patch filled in.
  const slotRange = page.locator("[data-slot-range]");
  await expect(slotRange).toBeVisible();
  const rangeBefore = (await slotRange.textContent()) ?? "";
  expect(rangeBefore).toMatch(
    // Same-day slots compress ("2026-08-30 01:00–02:00 UTC"); cross-midnight ones do not.
    /^\d{4}-\d{2}-\d{2} \d{2}:\d{2}(–\d{2}:\d{2} UTC|.*→ \d{4}-\d{2}-\d{2} \d{2}:\d{2} UTC)$/,
  );

  // …and BEFORE the purchase control in document order (D36: read the commitment, then commit).
  const slotPrecedesButton = await page.evaluate(() => {
    const slot = document.querySelector("[data-slot-range]");
    const button = document.querySelector("[data-bid-submit]");
    if (!slot || !button) return false;
    return Boolean(slot.compareDocumentPosition(button) & Node.DOCUMENT_POSITION_FOLLOWING);
  });
  expect(slotPrecedesButton).toBe(true);

  // Buy-now is a fixed price: the amount is prefilled with the floor and readonly, and the
  // charged line already includes the 5% buyer fee.
  await expect(page.locator(".bid-amount")).toHaveValue("60");
  await expect(page.locator(".bid-amount")).toHaveAttribute("readonly", "");
  await expect(page.locator("[data-charged]")).toHaveAttribute("data-minor", "6300");

  // The submit ships disabled and market.js arms it — toBeEnabled waits for exactly that.
  const submit = page.locator("[data-bid-submit]");
  await expect(submit).toHaveText("Take it now");
  await expect(submit).toBeEnabled();
  await submit.click();

  // The won confirmation names the slot datetimes (D36 all the way to the receipt) and the
  // charged amount: $60 + 5% fee = $63.00.
  const status = page.locator("[data-bid-status]");
  await expect(status).toContainText("You won this slot");
  await expect(status).toContainText("Charged $63.00");
  const statusText = (await status.textContent()) ?? "";
  expect(statusText).toMatch(/You won this slot: \d{4}-\d{2}-\d{2} \d{2}:\d{2}/);
  // The receipt and the page's slot line agree — the response patched [data-slot-range], and the
  // confirmation embeds the identical range.
  const rangeAfter = (await slotRange.textContent()) ?? "";
  expect(statusText).toContain(rangeAfter);

  // The sale opened the rolling auction for the NEXT slot: the market is now an
  // auction whose floor ratcheted to the sale price (D9).
  const market = await getMarket(handle);
  expect(market.mode).toBe("auction");
  expect(market.floor_minor).toBe(6000);
  expect(market.leader_amount_minor).toBeNull();
});

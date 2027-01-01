// SPDX-License-Identifier: Apache-2.0
/**
 * Spec 037, end to end on the fake rail: a seller sells at a fixed price, and a buyer takes an
 * offer.
 *
 *  - The buyer reads each offer's concrete start BEFORE its "Take it now" (D36), takes the 10-hour
 *    block at 10% off, and is charged exactly the total the page printed: $261.00 + the 5% buyer
 *    fee = $274.05. The sale does not move the price (no ratchet on a fixed price).
 *  - The seller sets the price from the dashboard form with no script involved: the mode, the
 *    price per hour and one hour block with its discount, and the floor left blank.
 */

import { expect, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import {
  apiSession,
  claimHandle,
  getMarket,
  gotoDashboard,
  putListing,
  signInBrowser,
  sql,
  uniqueHandle,
} from "./helpers";

/** Writes the booked checkout a purchase of `handle` by `buyer` was paid through. */
async function bookedCheckoutOf(handle: string, buyer: string): Promise<void> {
  await sql(
    `INSERT INTO checkout_intent
       (id, public_token, kind, state, account_id, buyer_email, seller, amount_minor, fee_minor,
        charged_minor, currency, lane, platform_entity, rail, rail_mode, idempotency_key,
        request_fingerprint, tos_version, privacy_version, disclosures_version, account_created,
        signin_link_sent, domain_ref, purchase_quote)
     SELECT 'rcpt-' || s.id, 'token-' || s.id, 'purchase', 'booked', $2, 'fixed@e2e.test', s.seller,
            s.amount_minor, s.charged_minor - s.amount_minor, s.charged_minor, 'USD', 'capture',
            'ever-technologies-ltd', 'fake', 'test',
            substring(s.capture_ref FROM '^purchase:(.*):capture$'),
            'v1:e2e', '2026-12-06', '2026-12-06', '2026-12-06', FALSE, FALSE, s.id,
            jsonb_build_object('offer', 'hours:10', 'list_price_minor', 2900, 'hours', 10,
              'block_minutes', 600, 'discount_bps', 1000, 'starts_at', s.start_at,
              'block_is_what_you_bought', 'The block is what you bought.')
       FROM p_auction.slot s WHERE s.seller = $1`,
    [handle, buyer],
  );
}

test("a buyer takes a fixed-price offer: the start first, the printed total charged, no ratchet", async ({
  page,
  context,
}) => {
  const handle = uniqueHandle("e2e-fixed");
  const buyer = await signInBrowser(context, `buyer-${handle}`);
  await putListing(handle, {
    blockMinutes: 60,
    floorMinor: 2_900,
    pricing: {
      mode: "fixed_price",
      list_price_minor: 2_900,
      offers: [{ hours: 10, discount_bps: 1_000 }],
    },
  });

  await page.goto(`/@${handle}`);
  const market = page.locator("[data-market]");
  await expect(market).toHaveAttribute("data-listing-mode", "fixed_price");
  await expect(page.locator("[data-list-price]")).toHaveText("$29.00/h");

  const offer = page.locator('[data-offer="hours:10"]');
  await expect(offer.locator("[data-offer-price]")).toHaveText("$261.00");
  await expect(offer.locator("[data-offer-charged]")).toHaveText("$274.05");

  // The start is server-rendered text, and it precedes the button in document order.
  const range = offer.locator("[data-slot-range]");
  await expect(range).toBeVisible();
  expect((await range.textContent()) ?? "").toMatch(/^\d{4}-\d{2}-\d{2} \d{2}:\d{2}/);
  const startFirst = await page.evaluate(() => {
    const row = document.querySelector('[data-offer="hours:10"]');
    const start = row?.querySelector("[data-slot-range]");
    const button = row?.querySelector("[data-purchase-submit]");
    if (!start || !button) return false;
    return Boolean(start.compareDocumentPosition(button) & Node.DOCUMENT_POSITION_FOLLOWING);
  });
  expect(startFirst).toBe(true);

  // The button ships disabled and the script arms it once it can attach a key.
  const take = offer.locator("[data-purchase-submit]");
  await expect(take).toHaveText("Take it now");
  await expect(take).toBeEnabled();
  await take.click();

  const status = offer.locator("[data-purchase-status]");
  await expect(status).toContainText("You took this offer");
  await expect(status).toContainText("Charged $274.05");
  // Bought: the button stays disabled, so a second press cannot be a second purchase.
  await expect(take).toBeDisabled();

  // A fixed price is not an auction: the sale leaves the price and the mode where they were.
  const after = await getMarket(handle);
  expect(after.listing_mode).toBe("fixed_price");
  expect(after.list_price_minor).toBe(2_900);

  // Taken straight on the API, as this posture does, the purchase has no checkout and no receipt.
  await gotoDashboard(page, "purchases");
  const bought = page.locator("[data-purchase]");
  await expect(bought).toHaveCount(1);
  await expect(bought.locator("[data-purchase-receipt]")).toHaveCount(0);

  // The same purchase with the checkout that would have paid for it beside it.
  await bookedCheckoutOf(handle, buyer);
  await gotoDashboard(page, "purchases");
  await bought.locator("[data-purchase-receipt]").click();
  await expect(page).toHaveURL(/\/receipts\//);
  await expect(page.getByRole("main")).toContainText("$274.05");
});

test("a seller sets a fixed price from the dashboard form, and the public page sells it", async ({
  browser,
}) => {
  const email = `${uniqueHandle("dash-fixed")}@example.test`;
  const token = await apiSession(email);
  const handle = uniqueHandle("dash-fixed");
  await claimHandle(token, handle);
  // The form must work with no script: every field is plain HTML, posted as it is.
  const context = await browser.newContext({ javaScriptEnabled: false });
  await context.addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);
  const page = await context.newPage();

  await gotoDashboard(page, "sell");
  await page.selectOption("#listing-block", { label: "1 hour" });
  await page.check('input[name="mode"][value="fixed_price"]');
  await page.fill("#listing-list-price", "29");
  await page.fill("#offer_0_hours", "10");
  await page.fill("#offer_0_discount", "10");
  // The floor is left blank: a fixed price keeps one block at its price for a later auction.
  await page.getByRole("button", { name: "Create listing" }).click();

  await expect(page.locator('[data-dash-mode="fixed_price"]')).toBeVisible();
  await expect(page.locator("[data-dash-list-price]")).toHaveText("$29.00/h");
  await expect(page.locator('[data-dash-offer="hours:10"]')).toContainText("$261.00");
  // The form re-renders with what was saved, ready for the next edit.
  await expect(page.locator('input[name="mode"][value="fixed_price"]')).toBeChecked();
  await expect(page.locator("#offer_0_hours")).toHaveValue("10");

  const market = await getMarket(handle);
  expect(market.listing_mode).toBe("fixed_price");
  expect(market.list_price_minor).toBe(2_900);

  await page.goto(`/@${handle}`);
  await expect(page.locator("[data-market]")).toHaveAttribute("data-listing-mode", "fixed_price");
  await expect(page.locator('[data-offer="hours:10"] [data-offer-price]')).toHaveText("$261.00");
  await context.close();
});

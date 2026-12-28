// SPDX-License-Identifier: Apache-2.0
/**
 * D36 — no purchase control without the concrete slot datetime, held as an absence assertion
 * WITH its controls (constitution VII: every absence assertion needs a test that proves the
 * check can fail).
 *
 * The renderer's no-slot branch itself is unit-tested from fixtures (`market-view.test.ts`);
 * there is no fixture route in the app, so e2e holds the rule on real pages:
 *
 *  - Presence (the control for the button selector): a live listing page HAS the button — the
 *    selector demonstrably finds purchase controls when they exist, so counting zero elsewhere
 *    is a proven absence, not a typo'd selector.
 *  - Coupling: the markup structurally couples the two — the slot commitment and the bid form
 *    are siblings inside the same live region, commitment first. A button cannot render without
 *    the datetime unless that structure breaks, which this pins.
 *  - Absence on a real page: a paused seller (D43) sells nothing — the page renders fine, says
 *    why, and carries NEITHER a purchase control NOR a slot promise (a datetime nobody can buy
 *    would read as a listing).
 */

import { expect, test } from "@playwright/test";
import { putListing, sql, uniqueHandle } from "./helpers";

test("the purchase control only exists alongside the exact datetime", async ({ page }) => {
  const handle = uniqueHandle("e2e-d36");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6000 });
  await page.goto(`/@${handle}`);

  // Control: on a sellable page both exist — exactly once each.
  await expect(page.locator("[data-bid-submit]")).toHaveCount(1);
  await expect(page.locator("[data-slot-range]")).toHaveCount(1);

  // Coupling: commitment and form are siblings in .market-live, commitment first (view.ts
  // renders the form only inside the hasSlot branch, immediately after the commitment).
  const structure = await page.evaluate(() => {
    const live = document.querySelector(".market-live");
    const commitment = document.querySelector("[data-slot]");
    const form = document.querySelector("[data-bid-form]");
    if (!live || !commitment || !form) return "missing";
    if (commitment.parentElement !== live || form.parentElement !== live) return "uncoupled";
    return commitment.compareDocumentPosition(form) & Node.DOCUMENT_POSITION_FOLLOWING
      ? "commitment-then-form"
      : "form-first";
  });
  expect(structure).toBe("commitment-then-form");
  // The commitment is not an empty shell: it carries the machine-readable datetimes.
  await expect(page.locator("[data-slot-range]")).toHaveAttribute(
    "data-start",
    /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}/,
  );
  await expect(page.locator("[data-slot-range]")).toHaveAttribute(
    "data-end",
    /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}/,
  );

  // Absence case on a real page: pause the seller (SQL as a setup shortcut; `PUT
  // /v1/sellers/{seller}/pause` does exist and is session-guarded, so reaching it here would mean
  // minting a session for a fixture this test does not otherwise need signed in) and
  // the purchase surface honestly offers nothing.
  const paused = uniqueHandle("e2e-d36-paused");
  await putListing(paused, { blockMinutes: 60, floorMinor: 6000 });
  await sql("UPDATE p_auction.listing SET paused = TRUE WHERE seller = $1", [paused]);

  await page.goto(`/@${paused}`);
  // The page rendered — this is what makes the zero-counts below absences rather than a blank
  // page passing vacuously. No card for this seller, so the market's h1 carries the handle, written
  // as an address (`@handle`); a carded page would name the seller in the card instead.
  await expect(page.locator("h1.market-handle")).toHaveText(`@${paused}`);
  await expect(page.locator("[data-paused]")).toBeVisible();
  await expect(page.locator("[data-market]")).toHaveAttribute("data-mode", "paused");
  // No purchase control, and no datetime promise either.
  await expect(page.locator("[data-bid-submit]")).toHaveCount(0);
  await expect(page.locator("[data-bid-form]")).toHaveCount(0);
  await expect(page.locator("[data-slot-range]")).toHaveCount(0);
});

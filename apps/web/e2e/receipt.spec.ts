// SPDX-License-Identifier: Apache-2.0
/**
 * `/receipts/{id}?token=` — the record a buyer keeps, through a real browser.
 *
 * # What this holds, and what it deliberately leaves to the API tests
 *
 * The happy path — a booked purchase rendering the entity that was in force when the charge
 * happened (D66 §3), the three money figures (D32 §3), and neither of the two secrets on the row —
 * is held by `crates/api/tests/receipt.rs`, where a completed checkout can be written directly and
 * the row-versus-configuration distinction can be made observable. Reproducing that here would
 * mean driving a real card through the checkout stack to assert something already proven.
 *
 * What only a browser can answer is whether the ROUTE EXISTS and refuses correctly — which is
 * exactly the shape of the defect this work started from. `/dashboard/payouts` was minted as a
 * return URL by the Rust side and resolved to the site's 404 for months, because no test ever
 * asked a browser for it. `receipts` has been reserved in `~/reserved.ts` the whole time, held for
 * a page nobody built.
 *
 * So: the route answers, it answers 404 for anything that is not your receipt, and it says so in a
 * sentence rather than showing the site's generic not-found page.
 */

import { expect, test } from "@playwright/test";

import { E2E_WEB } from "./global-setup";

/** A ULID-shaped id that was never minted. */
const NEVER_MINTED = "01M2H4TQ9PHPPRYJ0KNNBKJDB6";
/** A token of the right shape that is nobody's. */
const WRONG_TOKEN = "0".repeat(64);

test("a receipt link that is not yours is refused, in a sentence", async ({ page }) => {
  const response = await page.goto(`${E2E_WEB}/receipts/${NEVER_MINTED}?token=${WRONG_TOKEN}`);

  // 404 — the status, because an agent client or a monitor reads that and nothing else.
  expect(response?.status(), "an id that was never minted must be 404").toBe(404);

  // …and a sentence, not the site's generic not-found page. A person who followed a receipt link
  // out of an email needs to know the link is the problem, not that Ever Now lost their purchase.
  await expect(page.locator("h1")).toHaveText("No receipt here");
  await expect(page.locator("main")).toContainText("Receipt links are long");

  // It must not hint at WHICH way it failed. The API answers alike for an unknown id, a wrong
  // token and a purchase that never completed, so the id space cannot be probed; a page that
  // distinguished them would hand back exactly that difference.
  const body = (await page.locator("main").innerText()).toLowerCase();
  expect(body).not.toContain("token");
  expect(body).not.toContain("expired");

  // The route is private: a crawler that indexed one of these would publish a link that reads
  // somebody else's purchase.
  await expect(page.locator('meta[name="robots"]')).toHaveAttribute("content", "noindex, nofollow");
});

test("a receipt link carrying no capability at all is refused the same way", async ({ page }) => {
  // The control for the test above: same route, same outcome, with the token absent rather than
  // wrong. If this 404'd for a different reason — say the route not existing — the assertion above
  // would be measuring the same nothing.
  const response = await page.goto(`${E2E_WEB}/receipts/${NEVER_MINTED}`);
  expect(response?.status()).toBe(404);
  await expect(page.locator("h1")).toHaveText("No receipt here");
});

test("the return page ships a receipt link that stays hidden until the server says booked", async ({
  page,
}) => {
  // `/pay/return` is where a buyer stands immediately after paying, and it is the only surface
  // that currently reaches a receipt — the confirmation mail carrying the same link is not built.
  // The anchor ships in the markup with an empty href and `hidden`, and the script reveals it only
  // on a `booked` the SERVER reported (D83 §3: the browser's return is not authority).
  //
  // Here there is no checkout at all, so it must stay hidden — asserting the link is NOT offered
  // to a page that cannot have a receipt.
  await page.goto(`${E2E_WEB}/pay/return`);

  const wrap = page.locator("[data-checkout-receipt-wrap]");
  // Present in the DOM — that is the control. If the element were simply absent, "hidden" below
  // would pass against a page that never shipped the link at all.
  await expect(wrap).toHaveCount(1);
  await expect(wrap).toBeHidden();

  // And with a forged success in the query string it must STILL stay hidden: that branch chooses a
  // sentence, never a fact about money.
  await page.goto(`${E2E_WEB}/pay/return?redirect_status=succeeded`);
  await expect(page.locator("[data-checkout-receipt-wrap]")).toBeHidden();
});

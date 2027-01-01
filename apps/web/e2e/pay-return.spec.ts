// SPDX-License-Identifier: Apache-2.0
/**
 * Matrix row 6 — `/pay/return`, the one page on the site that is careful to know nothing.
 *
 * # What it is for
 *
 * `allow_redirects` is on, so several methods the Payment Element presents take a buyer to their
 * bank and back, and the hosted-checkout fallback lands here too. Stripe appends
 * `payment_intent`, `redirect_status` and friends to the URL on the way back.
 *
 * **None of that is authority (D83 §3).** The account is minted and the purchase booked by a
 * verified webhook; this page learns the outcome by polling `GET /v1/checkout/intents/{id}?token=`,
 * which reads what that webhook wrote. A page that believed `redirect_status=succeeded` would be a
 * page anybody could make say "Bid placed" by typing a URL — and the URL is the one thing on this
 * route that a stranger controls completely.
 *
 * So this spec types the URL a stranger would type and insists the page never claims a purchase
 * happened. Every absence is paired with proof that the page rendered and is doing its work: a
 * blank page passes "no success word" perfectly.
 *
 * # The sentence this spec changed
 *
 * The `redirect_status=succeeded` branch does not say **"Payment authorised — finishing up."** That
 * would be an assertion about money chosen by a string in the address bar, which is exactly what D83 §3
 * forbids treating it as. It attributes the claim instead — *"The payment page sent you back.
 * Checking our own record, which is what decides it…"* — which stays reassuring on a genuine
 * return and says nothing untrue on a forged one.
 *
 * # What this posture cannot reach
 *
 * There is no checkout rail here, so no real intent can be minted and the SUCCESS case cannot be
 * produced: `e2e/checkout/hosted-fallback.spec.ts` owns the real return. The row's other half —
 * the hosted fallback landing back in the step that opened it — is likewise on that lane. What is
 * reachable, and what nothing else asserts, is the forged case and the `noindex` on the three
 * payment routes, which the matrix records as being in the markup and asserted by no test.
 */

import { expect, type Page, test } from "@playwright/test";
import { API, uniqueHandle } from "./helpers";

/** Words a page must never show about a payment nobody made. Case-insensitive, whole page. */
const CLAIMS_OF_SUCCESS = [
  "bid placed",
  "rank claimed",
  "you won",
  "payment authorised",
  "payment received",
  "paid",
  "succeeded",
  "confirmed",
];

/** Everything the reader can see, folded for a case-insensitive search. */
async function visibleText(page: Page): Promise<string> {
  return ((await page.locator("body").textContent()) ?? "").toLowerCase();
}

test("a return link that names no payment says so, and offers a way out", async ({ page }) => {
  await page.goto("/pay/return");

  // The control for every absence below: this is the real page, rendered, with its own heading.
  await expect(page.locator("h1")).toHaveText("Your payment");
  const status = page.locator("[data-checkout-status]");
  await expect(status).toHaveText(
    "This link does not say which payment it is about. Your receipt email has the details.",
  );

  // Nothing on it claims a purchase. The list is asserted item by item so a failure names the word.
  const text = await visibleText(page);
  for (const claim of CLAIMS_OF_SUCCESS) {
    expect(text, `the page must not say "${claim}"`).not.toContain(claim);
  }

  // A dead end is its own defect: the two doors that always work are on the page — scoped to the
  // route's own links, because `a[href="/today"]` matches several things in the shell (the crumb, two
  // nav entries, the language item, the drawer) and matching one of those would be asserting that
  // the site has a header. The brand is not in the set: the wordmark links to the company home.
  // How many things match is not stated here: nothing below depends on it, the scoping does.
  const doors = page.locator(".checkout-return-links");
  await expect(doors.locator('a[href="/dashboard"]')).toHaveText("Go to your dashboard");
  await expect(doors.locator('a[href="/today"]')).toHaveText("Back to the board");
});

test("a forged return link cannot make the page say a payment happened", async ({ page }) => {
  // The URL a stranger types: an invented checkout id, a made-up 64-hex token, and the query
  // parameter Stripe appends on a real success. Every part of it is under the attacker's control
  // and none of it is evidence.
  const invented = uniqueHandle("forged").toUpperCase().replace(/-/g, "");
  const token = "de4dbeef".repeat(8);
  await page.goto(
    `/pay/return?checkout=${invented}&token=${token}&redirect_status=succeeded&payment_intent=pi_forged`,
  );

  await expect(page.locator("h1")).toHaveText("Your payment");
  const status = page.locator("[data-checkout-status]");

  // The page IS acting on the link — it is polling our own record — which is what makes the
  // absences below meaningful rather than a description of a page that ignored the URL entirely.
  await expect(status).toHaveText(
    "The payment page sent you back. Checking our own record, which is what decides it…",
  );

  // The record it asks is the authority, and it does not know this id. 404, not a 200 with an
  // empty body — an attacker learns nothing and the page is told nothing it could round up.
  const answer = await fetch(
    `${API}/v1/checkout/intents/${encodeURIComponent(invented)}?token=${token}`,
  );
  expect(answer.status).toBe(404);

  // Now watch it for longer than a render: through several poll ticks the page must never resolve
  // into a purchase. The note element — where a booked payment writes "We created your Ever Now
  // account…" — must stay empty, and no success word may appear anywhere.
  for (let tick = 0; tick < 3; tick += 1) {
    await page.waitForTimeout(1_000);
    const text = await visibleText(page);
    for (const claim of CLAIMS_OF_SUCCESS) {
      expect(text, `a forged link must not make the page say "${claim}"`).not.toContain(claim);
    }
    await expect(page.locator("[data-checkout-return-note]")).toHaveText("");
  }

  // And it never navigated anywhere on the strength of the URL: a booked payment sends the buyer
  // on to what they bought, and that is a door a forged link must not be able to open.
  expect(new URL(page.url()).pathname).toBe("/pay/return");
});

test("the payment routes tell crawlers to keep none of it", async ({ page }) => {
  // The matrix records this as being in the markup and asserted by no test. It matters most on
  // `/pay/return`, whose URL carries a checkout id AND its read token: a crawler that indexed one
  // would publish a link that reads somebody else's purchase.
  for (const [route, robots] of [
    ["/pay/return", "noindex, nofollow"],
    ["/claim", "noindex"],
    ["/activate", "noindex"],
    ["/pay/trial", "noindex"],
  ] as const) {
    await page.goto(route);
    // The control: the route is a real page rather than a 404 that would also carry no index.
    await expect(page.locator("h1")).toBeVisible();
    const meta = page.locator('meta[name="robots"]');
    await expect(meta).toHaveCount(1);
    await expect(meta).toHaveAttribute("content", robots);
  }
});

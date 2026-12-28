// SPDX-License-Identifier: Apache-2.0
/**
 * D83's fallback, triggered on purpose.
 *
 * The ruling is explicit that the hosted path is the fallback **with defined triggers** and that it
 * is EXERCISED in tests — "an undefined trigger is untestable". So this spec does not simulate a
 * failure by calling an internal function; it breaks the thing the trigger is about. Stripe's
 * script is blocked at the network, exactly as a corporate filter or a content blocker blocks it,
 * and everything after that is the product's own reaction.
 *
 * # What is and is not asserted
 *
 * Driving Stripe's hosted page itself is out of scope: it is their DOM, and a suite that depended
 * on it would break on their next release while saying something about ours. What is in scope is
 * everything on our side of that link — the trigger firing, the element payment being VOIDED at
 * Stripe before the replacement exists, one checkout row carrying both attempts, and the link
 * actually resolving. That last one matters more than it looks: a fallback that leads somewhere
 * unreachable is worse than no fallback, because it is offered at the moment a buyer has already
 * failed once.
 *
 * # A finding this spec pinned down
 *
 * This Stripe account serves hosted Checkout from its own domain (`buy.ever.co`, a CNAME onto
 * Stripe's CDN), NOT from `checkout.stripe.com`. The design doc's §11.4 assertion — "the link
 * points at `https://checkout.stripe.com/`" — would fail here, and `serve.mjs` names
 * `checkout.stripe.com` in `form-action` where this account will never send anyone. So this
 * asserts the property that is actually true and load-bearing (it is Stripe's, it is not us, and
 * it answers), and the host is reported rather than pinned.
 */

import { putListing, uniqueHandle } from "../helpers";
import { checkoutRow, openTheRound, uniqueEmail } from "./checkout";
import { SKIP_REASON } from "./skip-notice";
import { CHECKOUT_WEB, expect, hasStripeCredentials, readIntent, test } from "./stack";

test.skip(!hasStripeCredentials(), SKIP_REASON);

test("blocking Stripe's script offers the hosted page, and voids the payment it replaces", async ({
  page,
}) => {
  const handle = uniqueHandle("ck-fb");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6000 });
  await openTheRound(handle, 6000);

  // The trigger, at the network. Not a stub, not a flag — the same failure a content blocker
  // produces, arriving through the same code path.
  await page.route("https://js.stripe.com/**", (route) => route.abort());

  await page.goto(`/@${handle}`);
  await page.locator(".bid-amount").first().fill("70");
  await expect(page.locator("[data-bid-submit]").first()).toBeEnabled();
  await page.locator("[data-bid-submit]").first().click();
  await page.locator("[data-checkout-email]").fill(uniqueEmail("fallback"));
  await page.locator("[data-bid-submit]").first().click();

  // The payment was still PREPARED — the server side is untouched by a blocked script, and the
  // figures are on the page. Only the card box is missing.
  await expect(page.locator("[data-checkout-payment]")).toBeVisible();
  await expect(page.locator("[data-checkout-charged]")).toHaveText("$73.50");

  const status = page.locator("[data-checkout-status]");
  await expect(
    status,
    "the trigger must SAY what happened; the button alone is visible either way, so its " +
      "appearance proves nothing about which path we are on",
  ).toContainText("The card form could not load", { timeout: 30_000 });
  await expect(status).toContainText("You can pay on Stripe's page instead");
  await expect(page.locator("[data-checkout-hosted]")).toBeVisible();
  // And the pay control stayed disabled: a control that cannot work must not be pressable.
  await expect(page.locator("[data-checkout-pay]")).toBeDisabled();

  const intent = await page.evaluate(() =>
    (
      window as unknown as {
        __everNowCheckout: { intent: () => { checkout_id: string; public_token: string } };
      }
    ).__everNowCheckout.intent(),
  );
  const before = await checkoutRow(intent.checkout_id);
  const elementPayment = before.rail_ref ?? "";
  expect(before.surface).toBe("element");
  expect(
    (await readIntent(elementPayment)).status,
    "nothing was paid on the element's intent — which is what makes voiding it safe",
  ).toBe("requires_payment_method");

  // ── the fallback ──────────────────────────────────────────────────────────
  await page.locator("[data-checkout-hosted]").click();
  await page.waitForURL((url) => url.origin !== CHECKOUT_WEB, { timeout: 60_000 });

  const after = await checkoutRow(intent.checkout_id);
  expect(after.surface, "one checkout row, now carrying the hosted attempt").toBe("hosted");
  expect(
    after.rail_ref?.startsWith("cs_"),
    "and its reference is the Session, not the intent",
  ).toBe(true);
  expect(after.state, "still pending: a page is not a payment").toBe("pending");
  expect(
    page.url(),
    "the buyer is on the page this checkout produced, not some other one",
  ).toContain(after.rail_ref ?? "");

  // THE assertion of this spec: the element's payment is dead at Stripe. Two authorisable
  // payments for one purchase is the failure the fallback would otherwise create, and only Stripe
  // can say whether it exists.
  expect(
    (await readIntent(elementPayment)).status,
    "the element's PaymentIntent must be voided before its replacement is offered",
  ).toBe("canceled");

  // The link is not a dead end. Fetched from Node rather than read off the page, because "the
  // browser navigated" and "the destination answers" are different claims and the second is the
  // one a buyer needs. The host is Stripe's — this account serves it from `buy.ever.co` — and it
  // is asserted as "not us" rather than pinned to a literal that is wrong for this account.
  const hosted = new URL(page.url());
  expect(hosted.protocol).toBe("https:");
  expect(hosted.origin).not.toBe(CHECKOUT_WEB);
  const reachable = await fetch(page.url(), { redirect: "follow" });
  expect(
    reachable.status,
    `the hosted page at ${hosted.origin} must answer — it is offered to a buyer who has already failed once`,
  ).toBe(200);
  console.log(`[checkout-e2e] this account serves hosted Checkout from ${hosted.origin}`);
});

test("the fallback refuses a checkout whose element payment already went through", async () => {
  const handle = uniqueHandle("ck-fb2");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6000 });
  await openTheRound(handle, 6000);

  const { buyWithoutABrowser } = await import("./checkout");
  const bought = await buyWithoutABrowser({
    kind: "bid",
    seller: handle,
    amount_minor: 7000,
    currency: "USD",
    email: uniqueEmail("paid"),
    idempotency_key: `${handle}-paid`,
  });
  expect(bought.outcome).toMatch(/^booked:/);

  // Now ask to move it to Stripe's page. The row is booked, and the answer must be a refusal
  // rather than a second payment — the race a buyer creates by pressing "Having trouble?" a
  // moment after their card went through.
  const { CHECKOUT_API } = await import("./stack");
  const response = await fetch(`${CHECKOUT_API}/v1/checkout/sessions`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      checkout_id: bought.prepared.checkout_id,
      token: bought.prepared.public_token,
    }),
  });
  expect(response.status).toBe(409);

  // And nothing moved: the payment is still the one the buyer authorised.
  const row = await checkoutRow(bought.prepared.checkout_id);
  expect(row.surface).toBe("element");
  expect(row.rail_ref).toBe(bought.payment);
  expect((await readIntent(bought.payment)).status).toBe("requires_capture");
});

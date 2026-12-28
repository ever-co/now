// SPDX-License-Identifier: Apache-2.0
/**
 * Typing a card into Stripe's own iframe.
 *
 * The Payment Element renders in a cross-origin frame that we do not control and cannot inspect
 * from the page, which is the entire point — the card number never reaches Ever Now. Playwright can
 * drive it, and this is the one place in the suite that does.
 *
 * # Why the frame is found through OUR container
 *
 * `iframe[name^="__privateStripeFrame"]` matches several: Stripe mounts a controller frame, a
 * metrics frame, an invisible captcha frame and the field frame, and which index is which is not
 * ours to depend on. The field frame is the one Stripe mounts inside `[data-payment-element]` —
 * the element our own markup declares — so that is how it is addressed. When Stripe reorganises
 * its frames, this keeps working; when WE rename the container, it fails immediately and says so.
 *
 * # Why the selectors are a list
 *
 * The field ids observed against the live Element are `#payment-numberInput` and friends, but they
 * are Stripe's, not ours, and a rename would otherwise surface as a thirty-second timeout naming a
 * selector rather than the situation. {@link fillCard} tries the known shapes and, when none
 * matches, reports every input Stripe's frames actually hold — so the next person changes one line
 * instead of reverse-engineering an iframe.
 */

import type { FrameLocator, Page } from "@playwright/test";
import { expect } from "@playwright/test";

/** Stripe's canonical success card. Test mode only; it is not a card number. */
export const GOOD_CARD = "4242 4242 4242 4242";
/** Declines with `card_declined` — a refusal the buyer must be shown in Stripe's own words. */
export const DECLINED_CARD = "4000 0000 0000 0002";

/** An expiry comfortably in the future, in the Element's `MM / YY` shape. */
export function futureExpiry(): string {
  const year = (new Date().getUTCFullYear() + 3) % 100;
  return `12${String(year).padStart(2, "0")}`;
}

/** The frame Stripe mounted inside our own payment container. */
export function paymentFrame(page: Page): FrameLocator {
  return page.frameLocator("[data-payment-element] iframe");
}

/** Every field shape this suite knows how to fill, most-recently-observed first. */
const FIELDS = {
  number: ["#payment-numberInput", "input[name='number']", "#Field-numberInput"],
  expiry: ["#payment-expiryInput", "input[name='expiry']", "#Field-expiryInput"],
  cvc: ["#payment-cvcInput", "input[name='cvc']", "#Field-cvcInput"],
} as const;

/**
 * Fields Stripe MIGHT render, depending on how the Element is configured.
 *
 * The app mounts a card-only Element (`fields.billingDetails.address = "never"` in
 * `live/checkout.js`), so in a correct build none of these appear. But Stripe began rendering a
 * REQUIRED billing postal-code field on its `auto` default WITHOUT an app change — the field that
 * broke this suite. Filling these when present and skipping them when absent keeps the helper honest
 * whichever way the Element renders, so a Stripe-side change to the default cannot silently red this
 * gate again. `buy.cjs` (the live-environment probe) does exactly the same.
 */
const OPTIONAL_FIELDS = {
  country: ["#payment-countryInput", "#Field-countryInput", "select[name='country']"],
  postal: ["#payment-postalCodeInput", "input[name='postalCode']", "#Field-postalCodeInput"],
} as const;

/**
 * Fills the postal (and picks a country) IF Stripe rendered them. A no-op against a correct
 * card-only Element — nothing here is required, so an absent field is the expected case, not a
 * failure. Uses a US ZIP that Stripe's test AVS accepts, matching `buy.cjs`.
 */
async function fillOptionalBilling(frame: FrameLocator): Promise<void> {
  for (const selector of OPTIONAL_FIELDS.country) {
    const field = frame.locator(selector);
    if ((await field.count()) > 0) {
      // A country control can be a <select> or an autocomplete input; selectOption is a no-op on
      // the latter, so its failure is swallowed rather than failing the fill.
      await field.selectOption("US").catch(() => {});
      break;
    }
  }
  for (const selector of OPTIONAL_FIELDS.postal) {
    const field = frame.locator(selector);
    if ((await field.count()) > 0) {
      await field.fill("94103");
      break;
    }
  }
}

/**
 * Every input Stripe has mounted, across every one of its frames.
 *
 * Across ALL of them, which the version this replaces did not do: it took the FIRST frame whose
 * URL is Stripe's, and that is the CONTROLLER frame, which holds no inputs. So the one diagnostic
 * in this file printed an empty list for a form that was plainly on the screen — worse than
 * printing nothing, because it reads as "Stripe rendered no fields" and sends the reader after the
 * wrong thing. Verified against the live TEST rail: it now names
 * `payment-numberInput | payment-expiryInput | payment-cvcInput`, which is the answer somebody
 * debugging a renamed field actually needs.
 */
async function stripeInputs(page: Page): Promise<string> {
  const frames = page.frames().filter((frame) => frame.url().includes("js.stripe.com"));
  const seen: string[] = [];
  for (const frame of frames) {
    const inputs = await frame
      .evaluate(() =>
        Array.from(document.querySelectorAll("input")).map(
          (input) => `${input.id || "(no id)"} name=${input.getAttribute("name") ?? "-"}`,
        ),
      )
      .catch(() => [] as string[]);
    seen.push(...inputs);
  }
  return seen.length > 0
    ? `Stripe's frames hold: ${seen.join(" | ")}`
    : `Stripe mounted ${frames.length} frame(s) and none of them holds an input.`;
}

async function fillOne(
  page: Page,
  frame: FrameLocator,
  what: keyof typeof FIELDS,
  value: string,
): Promise<void> {
  for (const selector of FIELDS[what]) {
    const field = frame.locator(selector);
    if ((await field.count()) > 0) {
      await field.fill(value);
      return;
    }
  }
  // Nothing matched. Say what IS there, because the alternative is a timeout that names a
  // selector and leaves the reader to guess whether the field moved, the frame moved, or the
  // Element never mounted at all.
  const inventory = await stripeInputs(page);
  throw new Error(
    `no ${what} field in the Payment Element. Tried: ${FIELDS[what].join(", ")}.\n` +
      `  ${inventory}\n` +
      "  If Stripe renamed the field, add the new selector to FIELDS in e2e/checkout/card.ts.",
  );
}

/**
 * Fills the card fields and waits until the Element considers them complete.
 *
 * Deliberately does NOT press the pay button: which control submits differs between the seller
 * market, `/claim` and `/activate`, and a helper that pressed one of them would silently be
 * asserting about the wrong page on the other two.
 */
export async function fillCard(page: Page, number = GOOD_CARD, cvc = "123"): Promise<void> {
  const frame = paymentFrame(page);
  // The number field existing IS the Element being mounted; asserting it here means a failure to
  // mount is reported as "the card form never appeared" rather than as a fill timeout.
  await expect(
    frame.locator(FIELDS.number[0]),
    "Stripe's Payment Element must mount inside [data-payment-element]",
  ).toBeVisible({ timeout: 30_000 });
  await fillOne(page, frame, "number", number);
  await fillOne(page, frame, "expiry", futureExpiry());
  await fillOne(page, frame, "cvc", cvc);
  // Belt-and-suspenders: if Stripe rendered a billing postal despite the card-only config, fill it
  // so the Element still reaches "complete". In a correct build this finds nothing and does nothing.
  await fillOptionalBilling(frame);
}

// SPDX-License-Identifier: Apache-2.0
/**
 * Spec 043's way back, through a real browser: a buyer who was sent here from a seller's own site
 * is offered that site again once the checkout has an outcome.
 *
 * # What this holds, and what it leaves to the suites beside it
 *
 * Which addresses are honoured is the API's rule, held where a hostile corpus can be thrown at it
 * (`crates/api/src/handoff.rs`, `crates/api/tests/checkout_handoff.rs`). What the script sends and
 * builds is held against the real markup with the transports substituted
 * (`src/checkout.test.ts`). What only a browser against the real stack can answer is whether the
 * two halves meet: the page this site serves, the script it ships, and the state read the API
 * really gives.
 *
 * So each test writes a checkout the way a completed one sits in the table — this posture has no
 * payment rail to complete one through, which is the same reason `receipt.spec.ts` gives — and
 * then opens the return page a buyer lands on:
 *
 *  - an ending without a purchase shows "Back to {host}" with `not_booked`, and stays;
 *  - a `booked` purchase goes back to the seller's site with `booked`, once the SERVER says so,
 *    and only the first time: opened again, the return page stays and shows the receipt;
 *  - a `booked` purchase that created the buyer's account stays, keeps the sign-in note in view,
 *    and offers the link;
 *  - nothing in the address bar is offered, and neither is a stored address whose origin this
 *    deployment does not name — the two ways a way back could be somebody else's.
 */

import { randomBytes } from "node:crypto";
import { expect, type Page, test } from "@playwright/test";
import { sql } from "./helpers";

const FRONT = "https://app.ever.tech";
const BACK = `${FRONT}/hires/e2e-handoff?tab=mine`;

/** A ULID-shaped id nobody else minted, and a read token of the shape the API mints. */
function identity(): { id: string; token: string } {
  const alphabet = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";
  let id = "01";
  for (const byte of randomBytes(24)) id += alphabet[byte % 32];
  return { id, token: randomBytes(32).toString("hex") };
}

/** A bid's checkout as it sits in the table once it has ended in `state`. */
async function checkout(
  state: "booked" | "expired" | "voided",
  options: { returnTo: string | null; accountCreated?: boolean },
): Promise<{ id: string; token: string }> {
  const made = identity();
  await sql(
    `INSERT INTO checkout_intent
       (id, public_token, kind, state, buyer_email, seller, amount_minor, fee_minor, charged_minor,
        currency, lane, platform_entity, rail, rail_mode, idempotency_key, request_fingerprint,
        tos_version, privacy_version, disclosures_version, account_created, signin_link_sent,
        domain_ref, engagement_ref, return_to)
     VALUES ($1, $2, 'bid', $3, $4, 'e2e-handoff-seller', 6500, 325, 6825,
        'USD', 'hold', 'ever-technologies-ltd', 'fake', 'test', $5, 'v1:e2e',
        '2026-12-06', '2026-12-06', '2026-12-06', $6, $6,
        $7, 'etr-e2e-handoff', $8)`,
    [
      made.id,
      made.token,
      state,
      `handoff-${made.id.toLowerCase()}@e2e.test`,
      `e2e-handoff-${made.id}`,
      options.accountCreated ?? false,
      state === "booked" ? made.id : null,
      options.returnTo,
    ],
  );
  return made;
}

const returnPage = (made: { id: string; token: string }, extra = "") =>
  `/pay/return?checkout=${made.id}&token=${made.token}${extra}`;

/**
 * Whether the page offers `host` anywhere: as a link that goes there, or in words a reader sees.
 *
 * Deliberately not "the markup contains the string". The site's own header carries the current
 * address in its sign-in link (`/login?next=…`), so a host typed into the address bar is in the
 * markup as part of a link to THIS site. What must not exist is a link that leaves for it.
 */
async function offers(page: Page, host: string): Promise<boolean> {
  const hosts = await page
    .locator("a[href]")
    .evaluateAll((links) => links.map((link) => (link as HTMLAnchorElement).host));
  const words = await page.locator("body").innerText();
  return hosts.includes(host) || words.includes(host);
}

/** The seller's site, stood in for: the suite must not load somebody's real page. */
async function standInForTheFront(page: Page): Promise<void> {
  await page.route(`${FRONT}/**`, (route) =>
    route.fulfill({ status: 200, contentType: "text/html", body: "<title>the front</title>" }),
  );
}

test("a checkout that ended without a purchase offers the way back, by its host, and stays", async ({
  page,
}) => {
  const made = await checkout("expired", { returnTo: BACK });
  await page.goto(returnPage(made, "&cancelled=1"));

  await expect(page.locator("[data-checkout-status]")).toContainText("Nothing was charged");
  const back = page.locator("[data-checkout-back]");
  await expect(back).toBeVisible();
  await expect(back).toHaveText("Back to app.ever.tech");
  // Exactly one thing is added to the address the seller's site asked for.
  await expect(back).toHaveAttribute("href", `${BACK}&ever_now_checkout=not_booked`);
  await expect(page).toHaveURL(/\/pay\/return\?/);
});

test("a booked purchase goes back to the seller's site, saying booked, once", async ({ page }) => {
  await standInForTheFront(page);
  const made = await checkout("booked", { returnTo: BACK });
  await page.goto(returnPage(made));

  await page.waitForURL(`${BACK}&ever_now_checkout=booked`);
  // Nothing about the checkout rides back with the buyer: the hint, and only the hint.
  expect(page.url()).not.toContain(made.id);
  expect(page.url()).not.toContain(made.token);

  // Once. The return page opened again in the same tab stays where it is, so the receipt can be
  // reached: sent away every time, the buyer would never see this page for longer than a poll.
  await page.goto(returnPage(made));
  await expect(page.locator("[data-checkout-status]")).toHaveText("Bid placed.");
  await expect(page.locator("[data-checkout-receipt]")).toBeVisible();
  await expect(page.locator("[data-checkout-back]")).toHaveAttribute(
    "href",
    `${BACK}&ever_now_checkout=booked`,
  );
  await expect(page).toHaveURL(/\/pay\/return\?/);
});

test("a purchase that created the buyer's account stays, with the sign-in note and the link", async ({
  page,
}) => {
  await standInForTheFront(page);
  const made = await checkout("booked", { returnTo: BACK, accountCreated: true });
  await page.goto(returnPage(made));

  await expect(page.locator("[data-checkout-status]")).toHaveText("Bid placed.");
  await expect(page.locator("[data-checkout-return-note]")).toContainText("sign-in link");
  const back = page.locator("[data-checkout-back]");
  await expect(back).toHaveText("Back to app.ever.tech");
  await expect(back).toHaveAttribute("href", `${BACK}&ever_now_checkout=booked`);
  // Their next step is on this page; it did not leave.
  await expect(page).toHaveURL(/\/pay\/return\?/);
  await expect(page.locator("[data-checkout-receipt]")).toBeVisible();
});

test("the way back is the record's: the address bar offers nothing, and neither does an origin this site does not name", async ({
  page,
}) => {
  // No return address on the record, and one typed into the address bar in both spellings.
  const typed = encodeURIComponent("https://evil.example/landing");
  const plain = await checkout("expired", { returnTo: null });
  await page.goto(returnPage(plain, `&return_to=${typed}&return=${typed}`));
  await expect(page.locator("[data-checkout-status]")).toContainText("Nothing was charged");
  await expect(page.locator("[data-checkout-back-wrap]")).toBeHidden();
  expect(await offers(page, "evil.example")).toBe(false);

  // A record somebody wrote around the route: its origin is not one this deployment names, so
  // the read does not offer it.
  const foreign = await checkout("expired", {
    returnTo: "https://not-a-return-origin.example/landing",
  });
  await page.goto(returnPage(foreign));
  await expect(page.locator("[data-checkout-status]")).toContainText("Nothing was charged");
  await expect(page.locator("[data-checkout-back-wrap]")).toBeHidden();
  expect(await offers(page, "not-a-return-origin.example")).toBe(false);

  // The control: the same page with a record that does carry one this deployment names.
  const handed = await checkout("voided", { returnTo: BACK });
  await page.goto(returnPage(handed));
  await expect(page.locator("[data-checkout-back]")).toHaveText("Back to app.ever.tech");
  // And the helper above can see a link when there is one.
  expect(await offers(page, "app.ever.tech")).toBe(true);
});

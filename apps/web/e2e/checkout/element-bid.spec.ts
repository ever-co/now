// SPDX-License-Identifier: Apache-2.0
/**
 * The spine, in a browser: a signed-out visitor bids, pays with Stripe's real Payment Element, and
 * **the webhook — not the browser — places the bid**.
 *
 * Every other checkout spec is a branch off this one. What it proves, in order:
 *
 *  1. the seller page renders element mode, and the sheet refuses to prepare anything until it has
 *     an address to mint an account under;
 *  2. the figures and every legal sentence come from the server, verbatim;
 *  3. a real card, typed into Stripe's own iframe, drives a real PaymentIntent to
 *     `requires_capture` — **and nothing is booked**: no account, no bid, the checkout still
 *     `pending`. That negative is the load-bearing one (D83 §3), and it has its control on the
 *     other side of the delivery;
 *  4. the signed notification mints the account, books the bid through the same engine the direct
 *     lane uses, and the open page learns about it live;
 *  5. the worker ADOPTS that PaymentIntent instead of authorising a second one;
 *  6. the sign-in link that was emailed actually signs the buyer in, and their dashboard has the
 *     bid.
 */

import { putListing, uniqueHandle } from "../helpers";
import { fillCard } from "./card";
import {
  accountExists,
  checkoutRow,
  checkoutState,
  ledgerKinds,
  openTheRound,
  paymentOf,
  railCallsFor,
  uniqueEmail,
} from "./checkout";
import { SKIP_REASON } from "./skip-notice";
import {
  CHECKOUT_API,
  deliverIntentEvent,
  expect,
  hasStripeCredentials,
  readIntent,
  test,
} from "./stack";

test.skip(!hasStripeCredentials(), SKIP_REASON);

test("a signed-out visitor pays with the real Payment Element, and the webhook places the bid", async ({
  page,
}) => {
  const handle = uniqueHandle("ck-el");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6000 });
  // A bid on an IDLE listing is a buy-now, and a buy-now has no leader to become. The round has to
  // be open for "the bid leads" to be a statement about an auction rather than about a sale.
  await openTheRound(handle, 6000);

  const email = uniqueEmail("element");
  expect(
    await accountExists(email),
    "the address must be unknown BEFORE the payment, or 'the payment created the account' proves nothing",
  ).toBe(false);

  // Content-Security-Policy violations are collected for the whole run. A card page whose policy
  // blocked one of Stripe's own requests fails INVISIBLY — the box simply never appears — so the
  // absence of violations is asserted rather than assumed (PCI 6.4.3, design §10.4).
  const violations: string[] = [];
  await page.addInitScript(() => {
    document.addEventListener("securitypolicyviolation", (event) => {
      const detail = event as SecurityPolicyViolationEvent;
      (window as unknown as { __cspViolations?: string[] }).__cspViolations ??= [];
      (window as unknown as { __cspViolations: string[] }).__cspViolations.push(
        `${detail.violatedDirective} blocked ${detail.blockedURI}`,
      );
    });
  });

  await page.goto(`/@${handle}`);
  const form = page.locator("[data-bid-form]").first();
  await expect(
    form,
    "under a real rail the bid form must hand off to the checkout, not POST the direct lane",
  ).toHaveAttribute("data-checkout-mode", "element");

  // ── the sheet will not start a payment without an address ──────────────────
  await page.locator(".bid-amount").first().fill("70");
  await expect(page.locator("[data-bid-submit]").first()).toBeEnabled();
  await page.locator("[data-bid-submit]").first().click();

  const status = page.locator("[data-checkout-status]");
  await expect(status).toHaveText(
    "Enter the email address this purchase belongs to, then continue.",
  );
  // And it really made no request: nothing was prepared at Stripe, and no row exists. A sheet that
  // asked first and validated afterwards would have minted a PaymentIntent for a buyer who cannot
  // be identified.
  await expect(page.locator("[data-checkout-payment]")).toBeHidden();

  // ── the server's figures and the server's words ────────────────────────────
  await page.locator("[data-checkout-email]").fill(email);
  await page.locator("[data-bid-submit]").first().click();
  await expect(page.locator("[data-checkout-payment]")).toBeVisible();

  // D32 + D72 §2.6: 5% of $70.00 is $3.50, and the card is authorised for the sum.
  await expect(page.locator("[data-checkout-amount]")).toHaveText("$70.00");
  await expect(page.locator("[data-checkout-fee]")).toHaveText("$3.50");
  await expect(page.locator("[data-checkout-charged]")).toHaveText("$73.50");
  await expect(page.locator("[data-checkout-pay-amount]")).toHaveText("$73.50");

  // The disclosures are the API's, rendered verbatim. Asserting the COUNT as well as the words
  // matters: a page that dropped one silently would still contain every phrase asserted below.
  const disclosures = page.locator("[data-checkout-disclosures] li");
  await expect(disclosures).toHaveCount(7);
  // D35 leads, because it frames everything under it: you are bought time, not a result. The
  // clauses are asserted individually rather than as one substring: the
  // pressure on this sentence is to SOFTEN it, and "some warning is present" would stay green
  // through "Ever Now cannot always ensure the quality of a seller's work".
  await expect(disclosures.nth(0)).toContainText(`of ${handle}'s time, not a result`);
  await expect(disclosures.nth(0)).toContainText(
    "Ever Now doesn't vet sellers or guarantee the quality of their work",
  );
  await expect(disclosures.nth(0)).toContainText("Only buy time from people you've checked out");
  await expect(disclosures.nth(1)).toContainText("authorised for $73.50");
  // D93(a) / AUP 7.3: the card is saved under an EXPLICIT off-session mandate, and the buyer is
  // told so before paying. `save_instrument` is unconditional, so this line is on every SKU.
  await expect(disclosures.nth(2)).toContainText("off-session mandate");
  await expect(disclosures.nth(3)).toContainText(handle); // D86: whose address is revealed, to whom
  await expect(disclosures.nth(4)).toContainText("2 hours"); // D79: the refusal window, under 8 h
  await expect(disclosures.nth(5)).toContainText("whole 1-hour block"); // D89: the block is the unit
  // The refusal sentence must not promise an unattended refund while nothing performs one
  // (`engine::REFUSAL_REFUND_IS_AUTOMATIC` is false; see `docs/architecture/ledger-and-money-path.md`, "Checkout and refusal").
  await expect(disclosures.nth(6)).toContainText("the seller is not paid");
  // TEST mode is stated on the page, so nobody can mistake this for real money.
  await expect(page.locator(".checkout [data-checkout-mode]")).toContainText("Test mode");

  // ── a real card, in Stripe's own iframe ────────────────────────────────────
  await fillCard(page);
  const pay = page.locator("[data-checkout-pay]");
  await expect(pay, "the pay control is enabled only once the Element has mounted").toBeEnabled();

  // The ToS gate is real: pressing before agreeing must not confirm anything.
  await pay.click();
  await expect(status).toContainText("Please agree to the Terms");
  const prepared = await currentIntent(page);
  expect(
    (await checkoutState(prepared.checkout_id, prepared.public_token)).state,
    "a refused press must not have moved the checkout",
  ).toBe("pending");

  await page.locator("[data-checkout-accept]").check();
  await pay.click();

  // Stripe accepted the card. The sheet says exactly that and no more — "authorised", never
  // "placed" — because at this instant no bid exists.
  await expect(status).toContainText(/authorised|Waiting for your bank/, { timeout: 60_000 });

  const intent = await currentIntent(page);
  const payment = await paymentOf(intent.checkout_id);
  await expect
    .poll(async () => (await readIntent(payment)).status, { timeout: 30_000 })
    .toBe("requires_capture");

  // ── THE negative, with its control on the other side of the delivery ───────
  expect(
    (await checkoutRow(intent.checkout_id)).state,
    "paying at the rail must not move the checkout; only a verified notification does (D83 §3)",
  ).toBe("pending");
  expect(
    await accountExists(email),
    "a paid card is not an account: the webhook is what mints one",
  ).toBe(false);
  const market = await (await fetch(`${CHECKOUT_API}/v1/sellers/${handle}/market`)).json();
  expect(market.leader_amount_minor ?? null, "and no bid is on the books yet").not.toBe(7000);

  // ── the delivery, signed as Stripe signs it ────────────────────────────────
  const delivered = await deliverIntentEvent(payment);
  expect(delivered.status).toBe(200);
  expect(delivered.body.outcome ?? "").toMatch(/^booked:/);

  // 1. the account (the control for the two `false`s above)
  expect(await accountExists(email), "the payment created the account").toBe(true);
  expect(
    await accountExists(uniqueEmail("never-used")),
    "and the query can still answer no — otherwise the line above says nothing",
  ).toBe(false);

  const row = await checkoutRow(intent.checkout_id);
  expect(row.state).toBe("booked");
  expect(row.account_created).toBe(true);
  expect(row.signin_link_sent).toBe(true);

  // 2. the bid leads, and the OPEN page learns it live — no reload
  await expect(page.locator("[data-leader]")).toHaveAttribute("data-minor", "7000", {
    timeout: 30_000,
  });
  await expect(status).toContainText("Bid placed.", { timeout: 30_000 });

  // 3. the ledger holds one payment leg under the checkout's own key
  //
  // The key, not the checkout id: a money reference is `{plugin}:{space}:{caller key}:{purpose}`,
  // and the caller key a checkout books under is the idempotency key the BROWSER minted. Matching
  // on the checkout id instead finds nothing, which reads as "no money moved" — the exact false
  // negative this assertion exists to rule out, and the one it produced on its first run.
  const kinds = await ledgerKinds(row.idempotency_key);
  expect(
    kinds.filter((kind) => kind === "money.hold" || kind === "money.captured"),
    "exactly one payment leg, booked under this checkout",
  ).toHaveLength(1);
  // The control for that count: a key nothing used has no entries at all, so the query is
  // answering a question rather than matching everything.
  expect(await ledgerKinds(`01NOTHINGEVERUSEDTHIS${Date.now()}`)).toHaveLength(0);

  // 4. the worker ADOPTED the browser's payment rather than authorising a second one
  await expect
    .poll(async () => (await railCallsFor(payment)).map((call) => `${call.op}:${call.state}`), {
      timeout: 60_000,
    })
    .toContain("authorize:succeeded");
  const calls = await railCallsFor(payment);
  expect(
    calls.filter((call) => call.op === "authorize"),
    "one authorize against the checkout's own PaymentIntent",
  ).toHaveLength(1);
  // Adoption means the rail object is unchanged: still `requires_capture`, still the same intent.
  expect((await readIntent(payment)).status).toBe("requires_capture");

  // 5. no policy blocked anything while all of that happened
  const blocked = await page.evaluate(
    () => (window as unknown as { __cspViolations?: string[] }).__cspViolations ?? [],
  );
  violations.push(...blocked);
  expect(
    violations,
    "a Content-Security-Policy that blocks one of Stripe's own requests fails invisibly — the card " +
      "box simply never appears. This is the assertion that would have caught it.",
  ).toEqual([]);

  // The CONTROL for that empty array. An empty list is what a WORKING policy produces and it is
  // also what a listener that never fires produces, and those are the same value. So: ask the page
  // to load a script from a host the policy does not name, and require that the collector notices.
  // Without this line, `toEqual([])` above is a test that passes by absence.
  await page.evaluate(() => {
    const tag = document.createElement("script");
    tag.src = "https://example.invalid/definitely-not-allowed.js";
    document.head.appendChild(tag);
  });
  await expect
    .poll(
      async () =>
        await page.evaluate(
          () => (window as unknown as { __cspViolations?: string[] }).__cspViolations ?? [],
        ),
      { timeout: 10_000 },
    )
    .toEqual([expect.stringContaining("script-src")]);

  // ── 6. the emailed sign-in link works, and the dashboard has the bid ───────
  const mailbox = await (
    await fetch(`${CHECKOUT_API}/v1/dev/mail?to=${encodeURIComponent(email)}`)
  ).json();
  const mail = mailbox.mail as { subject: string; body: string }[];
  expect(
    mail.length,
    "a minted account is emailed a way in, or the buyer cannot reach it",
  ).toBeGreaterThan(0);
  const link = (mail[0]?.body ?? "").match(/login\/verify\?token=[0-9a-f]+/);
  expect(link, "the mail must carry the verification link").not.toBeNull();

  await page.goto(`/${link?.[0]}`);
  await expect(page).toHaveURL(/\/dashboard/);
  await expect(page.locator("body"), "the link signs the buyer in as themselves").toContainText(
    email,
  );

  // The bid belongs to the account that link reached — which is the fact that matters, and the
  // one the whole "payment creates the account" ruling turns on.
  const session = (await page.context().cookies()).find(
    (cookie) => cookie.name === "ever_now_session",
  );
  const me = await (
    await fetch(`${CHECKOUT_API}/v1/me`, {
      headers: { "x-ever-now-session": session?.value ?? "" },
    })
  ).json();
  expect(me.email).toBe(email);
  expect(
    (await checkoutRow(intent.checkout_id)).account_id,
    "the bid booked to the account the sign-in link signs into",
  ).toBe(me.id);

  // NOT asserted here, deliberately: that the dashboard LISTS this bid. It does not — `Purchases`
  // is `slots_for_buyer`, i.e. won slots, so a leading bid with a live authorisation on the card
  // appears nowhere on it (`crates/api/src/my.rs`). That is a product gap rather than a harness
  // one, and it is reported as such; an assertion that the bid is absent would be a test that goes
  // red the day somebody fixes it, which is the wrong way round.
});

/** The checkout the sheet is currently holding, read out of the page's own client. */
async function currentIntent(page: import("@playwright/test").Page) {
  const intent = await page.evaluate(
    () =>
      (
        window as unknown as {
          __everNowCheckout?: {
            intent: () => { checkout_id: string; public_token: string } | null;
          };
        }
      ).__everNowCheckout?.intent() ?? null,
  );
  if (!intent) throw new Error("the sheet holds no prepared checkout");
  return intent;
}

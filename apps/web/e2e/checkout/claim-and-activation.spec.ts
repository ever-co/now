// SPDX-License-Identifier: Apache-2.0
/**
 * The two other things a payment can create: a rank claim, and an account with nothing on a board.
 *
 * Both are the same machinery as the bid with one difference that shows up at Stripe: a claim and
 * an activation are **capture-lane** purchases, so the PaymentIntent is created with automatic
 * capture and the event Stripe emits is `payment_intent.succeeded` rather than
 * `amount_capturable_updated`. If the handler's routing table were wrong, the bid spec would pass
 * and these would not — which is why they are separate files rather than a parameter.
 *
 * D93's activation is the genesis SKU: a fixed $5 that creates the account and captures the
 * off-session mandate, and lands the buyer on **no board at all**. That last part is the one worth
 * a test, because an activation that quietly claimed rank would look like a success everywhere
 * except on a board somebody else paid for.
 */

import { sql, uniqueHandle } from "../helpers";
import { fillCard } from "./card";
import {
  accountExists,
  checkoutRow,
  checkoutState,
  prepareCheckout,
  uniqueEmail,
} from "./checkout";
import { SKIP_REASON } from "./skip-notice";
import {
  CHECKOUT_API,
  deliverIntentEvent,
  expect,
  hasStripeCredentials,
  payIntentServerSide,
  readIntent,
  test,
} from "./stack";

test.skip(!hasStripeCredentials(), SKIP_REASON);

test("a rank claim through the real Element mints the account and lands on the tag board", async ({
  page,
}) => {
  const tag = uniqueHandle("ck-tag");
  const handle = uniqueHandle("ck-clm");
  const email = uniqueEmail("claim");
  expect(await accountExists(email)).toBe(false);

  await page.goto("/claim");
  // Signed out, the page must ask for the handle the rank is bought FOR. Rank belongs to a seller,
  // and a claim with no seller is refused at the quote — a page that hid this field would render a
  // form that cannot succeed.
  await expect(page.locator("[data-checkout-handle]")).toBeVisible();

  await page.locator("[data-checkout-tag]").fill(tag);
  await page.locator("[data-checkout-amount-input]").fill("25");
  await page.locator("[data-checkout-handle]").fill(handle);
  await page.locator("[data-checkout-email]").fill(email);
  await page.locator("[data-checkout-continue]").click();

  await expect(page.locator("[data-checkout-payment]")).toBeVisible();
  // D115: a rank claim carries no fee. $25.00 is the charge, and the sheet shows no fee line.
  await expect(page.locator("[data-checkout-amount]")).toHaveText("$25.00");
  await expect(page.locator("[data-checkout-fee]")).toBeHidden();
  await expect(page.locator("[data-checkout-charged]")).toHaveText("$25.00");

  await fillCard(page);
  await page.locator("[data-checkout-accept]").check();
  await expect(page.locator("[data-checkout-pay]")).toBeEnabled();
  await page.locator("[data-checkout-pay]").click();
  await expect(page.locator("[data-checkout-status]")).toContainText(
    /authorised|Waiting for your bank/,
    { timeout: 60_000 },
  );

  const intent = await page.evaluate(() =>
    (
      window as unknown as {
        __everNowCheckout: { intent: () => { checkout_id: string; public_token: string } };
      }
    ).__everNowCheckout.intent(),
  );
  const row = await checkoutRow(intent.checkout_id);
  const payment = row.rail_ref ?? "";

  // The lane, at Stripe. A claim is bought outright, so the intent captures automatically and
  // reaches `succeeded` — a different event type from the bid's, through the same routing table.
  expect(row.lane).toBe("capture");
  await expect
    .poll(async () => (await readIntent(payment)).status, { timeout: 30_000 })
    .toBe("succeeded");
  // Still nothing booked: the browser's success is not the product's.
  expect((await checkoutRow(intent.checkout_id)).state).toBe("pending");
  expect(await accountExists(email)).toBe(false);

  const delivered = await deliverIntentEvent(payment);
  expect(delivered.status).toBe(200);
  expect(delivered.body.outcome ?? "").toMatch(/^booked:/);

  expect(await accountExists(email), "the payment created the seller's account").toBe(true);
  const booked = await checkoutRow(intent.checkout_id);
  expect(booked.state).toBe("booked");
  // The domain reference names the board the claim landed on, so the row itself says where.
  expect(booked.domain_ref).toContain(`board:${tag}/`);

  // The public board agrees — the claim is rank somebody paid for, and it is visible as such.
  //
  // `$25`, not `$25.00`: a board column is read as "bigger than the row below", so it renders
  // whole units (`money()` in board-format.ts) while a receipt renders cents (`moneyExact()`).
  // Asserting the receipt's shape here matched only intermittently, which is the worst of both —
  // so the DISPLAY is asserted as the board displays it, and the exact figure is asserted against
  // the row, where it is exact.
  await page.goto(`/tag/${tag}`);
  await expect(page.locator("main")).toContainText(handle);
  await expect(page.locator("main")).toContainText("$25");
  const claimRows = await sql<{ amount_minor: string }>(
    "SELECT amount_minor FROM p_ranks.claim WHERE seller = $1 AND tag = $2",
    [handle, tag],
  );
  expect(claimRows.map((row) => Number(row.amount_minor))).toEqual([2500]);

  // And the handle really became theirs: the seller page exists at the root.
  await page.goto(`/@${handle}`);
  await expect(page.locator("main")).toContainText(handle);
});

test("D93's $5 activation creates an account and puts it on no board", async ({ page }) => {
  // The page first: an activation has ONE price, set by the API, so there is no amount to type.
  // A field here would offer a purchase the API is going to refuse.
  await page.goto("/activate");
  await expect(page.locator("[data-checkout]")).toHaveAttribute("data-checkout", "element");
  await expect(page.locator("[data-checkout-amount-input]")).toHaveCount(0);
  await expect(page.locator("[data-checkout-continue]")).toBeVisible();

  const email = uniqueEmail("activate");
  expect(await accountExists(email)).toBe(false);

  const prepared = await prepareCheckout({
    kind: "activation",
    email,
    idempotency_key: `activate-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`,
  });
  // D93 = D55 = D11 = D90: five dollars, and no buyer fee on a platform SKU.
  expect(prepared.amount_minor).toBe(500);
  expect(prepared.fee_minor).toBe(0);
  expect(prepared.charged_minor).toBe(500);
  expect(prepared.lane).toBe("capture");

  const payment = (await checkoutRow(prepared.checkout_id)).rail_ref ?? "";
  await payIntentServerSide(payment);
  const delivered = await deliverIntentEvent(payment);
  expect(delivered.status).toBe(200);
  expect(delivered.body.outcome ?? "").toMatch(/^booked:/);

  expect(await accountExists(email)).toBe(true);
  const accounts = await sql<{ id: string; activated_at: string | null; handle: string | null }>(
    "SELECT id, activated_at, handle FROM account WHERE email = $1",
    [email],
  );
  const account = accounts[0];
  if (!account) throw new Error(`no account row for ${email} after a booked activation`);
  expect(account.activated_at, "the activation SKU is what activates the account").not.toBeNull();
  expect(account.handle, "and it claims no name — it is not a listing").toBeNull();

  // Nothing on any board. The control is the claim test above: the same query shape, on a claim,
  // finds a row — so "zero" here is an answer rather than a query that never matches.
  const boardRows = await sql<{ n: string }>(
    "SELECT count(*)::text AS n FROM p_ranks.claim WHERE seller = $1",
    [account.id],
  );
  expect(Number(boardRows[0]?.n ?? 0), "an activation buys no rank (D93)").toBe(0);

  // D86: the raw account ULID is never put in front of a person — and the ruling is read the
  // strict way, so it is not SERVED either. An activation's state answers `domain_ref: null`;
  // the page not rendering a value it was sent is one refactor away from rendering it.
  const state = await checkoutState(prepared.checkout_id, prepared.public_token);
  expect(state.domain_ref, "an activation must not serve the account ULID").toBeNull();
  // The control for that absence: this response is describing a BOOKED activation, so `null`
  // above is an answer about the field rather than an empty body or an unbooked checkout. (The
  // claim test earlier in this file is the other half: there `domain_ref` names the board.)
  expect(state.state, "the control for the absence above").toBe("booked");
  expect(state.kind).toBe("activation");
  await page.goto(
    `/pay/return?checkout=${prepared.checkout_id}&token=${prepared.public_token}&redirect_status=succeeded`,
  );
  await expect(page.locator("[data-checkout-status]")).toContainText("Account activated.", {
    timeout: 30_000,
  });
  const rendered = (await page.locator("body").textContent()) ?? "";
  expect(rendered, "the account ULID must not appear on the page").not.toContain(account.id);
  // The control for that absence: the page IS showing this checkout, so the assertion above is
  // about what was omitted rather than about a page that rendered nothing.
  expect(rendered).toContain("Account activated.");

  // A second activation for the same account is refused, not sold twice (D93).
  const again = await fetch(`${CHECKOUT_API}/v1/checkout/intents`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      kind: "activation",
      email,
      idempotency_key: `activate-again-${Date.now().toString(36)}`,
      accept: {
        tos: (await (await fetch(`${CHECKOUT_API}/v1/checkout/terms`)).json()).tos,
        privacy: (await (await fetch(`${CHECKOUT_API}/v1/checkout/terms`)).json()).privacy,
      },
    }),
  });
  expect(again.status, "the address now has an account, so this lane sends them to sign in").toBe(
    409,
  );
});

// SPDX-License-Identifier: Apache-2.0
/**
 * What stack this is — asserted, not assumed.
 *
 * Every other spec in this folder is written for one posture: a real Stripe rail, and the direct
 * money lanes shut. If either turned out not to hold, those specs would still run and would still
 * report on something — a payment sheet that never appeared, a bid that went through without a
 * card — and every one of those reports would be about the harness while naming the product.
 *
 * So this file states the preconditions once, with the control each of them needs, and it is the
 * first thing to read when the folder goes red.
 */

import { putListing, sessionFor, uniqueHandle } from "../helpers";
import { terms } from "./checkout";
import { SKIP_REASON } from "./skip-notice";
import { CHECKOUT_API, expect, hasStripeCredentials, test } from "./stack";

test.skip(!hasStripeCredentials(), SKIP_REASON);

test("this deployment takes payment at a checkout, and says so", async () => {
  const current = await terms();
  expect(current.checkout, "a checkout rail must be installed on the stack under test").toBe(true);
  // The versions are what a payment page echoes back; empty ones make `element` mode unusable and
  // the web falls back to `direct` — which would silently turn every spec here into a bid form.
  expect(current.tos).not.toBe("");
  expect(current.privacy).not.toBe("");
  expect(current.disclosures).not.toBe("");
});

test("the direct money lanes are shut, and the checkout is why", async () => {
  const current = await terms();
  expect(
    current.required,
    "these specs are written for the LAUNCH posture, where a purchase must be paid for at the " +
      "checkout. A stack booted with EVER_NOW_DEMO_MODE=1 answers here with `false` and every " +
      "assertion below would be about a different product.",
  ).toBe(true);

  const handle = uniqueHandle("ck-shut");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6000 });

  const post = (headers: Record<string, string>) =>
    fetch(`${CHECKOUT_API}/v1/sellers/${handle}/bids`, {
      method: "POST",
      headers: { "content-type": "application/json", ...headers },
      body: JSON.stringify({
        bidder: "someone",
        amount_minor: 6000,
        currency: "USD",
        idempotency_key: `${handle}-direct-${Date.now().toString(36)}`,
      }),
    });

  // Credential-free first, and the answer is the CHECKOUT's, not D77's. That is the opposite of
  // and the handler does this on purpose: `place_bid` refuses
  // with 402 before it looks for a credential at all, because on a deployment whose purchase route
  // accepts no credential, "sign in first" tells the caller to do the thing the checkout exists to
  // make unnecessary. The account is BORN at the checkout. `checkout_required.rs`'s
  // `a_credential_free_caller_is_sent_to_the_checkout_rather_than_to_a_dead_end` holds the same
  // rule one layer down, with the control this one cannot have: where NO rail is configured there
  // is no door to point at, and the credential-free request is still 401.
  const guest = await post({});
  expect(guest.status, "a signed-out direct bid is shown the checkout, not a dead end").toBe(402);
  const guestBody = (await guest.text()).toLowerCase();
  // Not merely "a 402": the refusal has to say where to pay and that the door needs nothing.
  expect(guestBody).toContain("/v1/checkout/intents");
  expect(guestBody).toContain("no credential");

  // With a real session, the request reaches the money lane — and the money lane is shut.
  const session = await sessionFor(`direct-${handle}`);
  const authed = await post({ "x-ever-now-session": session });
  expect(authed.status, "a bid that skipped the checkout must be refused, not booked").toBe(402);
  // 402 and not 401/403: nothing is wrong with the caller or the credential — the purchase simply
  // has to be paid for, and the refusal says where.
  expect((await authed.text()).toLowerCase()).toContain("checkout");

  // The CONTROL for that refusal: a route on the same server, under the same absence of a
  // credential, that is not a money lane. Without it, "402" is indistinguishable from a stack
  // that refuses everything.
  const market = await fetch(`${CHECKOUT_API}/v1/sellers/${handle}/market`);
  expect(market.status, "the same seller's market must still be readable").toBe(200);
});

test("the rail is Stripe in TEST mode, and every checkout row says so", async () => {
  const handle = uniqueHandle("ck-mode");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6000 });
  const { prepareCheckout, uniqueEmail, checkoutRow } = await import("./checkout");
  const prepared = await prepareCheckout({
    kind: "bid",
    seller: handle,
    amount_minor: 6000,
    currency: "USD",
    email: uniqueEmail("mode"),
    idempotency_key: `${handle}-mode`,
  });

  expect(prepared.mode, "TEST mode until D81's counsel gate is lifted").toBe("test");
  expect(prepared.publishable_key.startsWith("pk_test_")).toBe(true);
  // The client secret is a real Stripe one: `pi_…_secret_…`. A fake rail's is not shaped this way,
  // which is what makes this line able to tell the two stacks apart.
  expect(prepared.client_secret).toMatch(/^pi_[A-Za-z0-9]+_secret_/);

  // And the mode is on the ROW, not merely in the response — so a test-mode purchase can never be
  // read as real money in a report written later.
  const row = await checkoutRow(prepared.checkout_id);
  expect(row.rail_mode).toBe("test");
  expect(row.rail_ref?.startsWith("pi_")).toBe(true);
});

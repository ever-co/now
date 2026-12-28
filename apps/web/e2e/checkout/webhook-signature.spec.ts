// SPDX-License-Identifier: Apache-2.0
/**
 * The signature is load-bearing — the control every other spec in this folder rests on.
 *
 * Each of them ends with "and then the webhook booked it". That sentence is only interesting if the
 * endpoint would have refused a body that was not Stripe's; against an endpoint that accepts
 * anything, all of them would pass exactly as they do now while the product had a hole big enough
 * to place free bids through. So this file attacks the endpoint the four ways it can be attacked,
 * and then delivers the correctly-signed article to show the refusals are not simply "this route
 * refuses everything".
 *
 * The lying-delivery case — a correctly signed body that claims a payment was made when it was not
 * — lives in `crates/integration-tests/tests/checkout_flow.rs`, where the rail can be made to
 * disagree with the payload. Here the payload is built FROM the real object, so the two cannot
 * disagree.
 */

import { putListing, uniqueHandle } from "../helpers";
import { checkoutRow, paymentOf, prepareCheckout, uniqueEmail } from "./checkout";
import { SKIP_REASON } from "./skip-notice";
import {
  CHECKOUT_API,
  deliverEvent,
  eventId,
  expect,
  hasStripeCredentials,
  payIntentServerSide,
  readIntent,
  test,
  webhookSecret,
} from "./stack";

test.skip(!hasStripeCredentials(), SKIP_REASON);

test("the webhook refuses everything but a body Stripe signed for this endpoint", async () => {
  const handle = uniqueHandle("ck-sig");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6000 });

  // A real, paid PaymentIntent — so every refusal below is about the SIGNATURE and nothing else.
  // Refusing a forged body that names a payment nobody made would prove much less.
  const prepared = await prepareCheckout({
    kind: "bid",
    seller: handle,
    amount_minor: 6000,
    currency: "USD",
    email: uniqueEmail("signature"),
    idempotency_key: `${handle}-sig`,
  });
  const payment = await paymentOf(prepared.checkout_id);
  await payIntentServerSide(payment);
  const event = {
    id: eventId(),
    object: "event",
    api_version: "2024-06-20",
    created: Math.floor(Date.now() / 1000),
    type: "payment_intent.amount_capturable_updated",
    data: { object: await readIntent(payment) },
  };

  // 1. Signed with a secret this endpoint does not hold.
  const wrongSecret = await deliverEvent(event, { secret: "whsec_not_the_one_this_api_holds" });
  expect(wrongSecret.status).toBe(400);
  expect(wrongSecret.body.error ?? "").toContain("no Stripe-Signature `v1` matches");

  // 2. Correctly signed, then altered — the case a signature exists FOR. One character of the
  //    amount, which is the field an attacker would want to change.
  const tampered = await deliverEvent(event, {
    tamper: (body) => body.replace('"amount":6300', '"amount":1'),
  });
  expect(tampered.status).toBe(400);

  // 3. Correctly signed, but with a timestamp outside the tolerance — a captured delivery replayed
  //    later. Refused for being OLD, which is the more useful reason, and checked before the MAC.
  const stale = await deliverEvent(event, { at: Math.floor(Date.now() / 1000) - 400 });
  expect(stale.status).toBe(400);
  expect(stale.body.error ?? "").toContain("tolerance");

  // 4. No signature at all.
  const bare = await fetch(`${CHECKOUT_API}/v1/webhooks/stripe`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(event),
  });
  expect(bare.status).toBe(400);
  expect(await bare.text()).toContain("no Stripe-Signature header");

  // Nothing above touched the product: no delivery was recorded and the checkout never moved.
  expect((await checkoutRow(prepared.checkout_id)).state).toBe("pending");

  // ── the control ───────────────────────────────────────────────────────────
  // The SAME body, signed the way this endpoint's secret says. If this were refused too, the four
  // refusals above would be saying nothing about signatures.
  const genuine = await deliverEvent(event, { secret: webhookSecret() });
  expect(genuine.status, "a correctly signed delivery is accepted").toBe(200);
  expect(genuine.body.outcome ?? "").toMatch(/^booked:/);
  expect((await checkoutRow(prepared.checkout_id)).state).toBe("booked");
});

test("the payee stream is verified with its OWN secret, not the platform one", async () => {
  // Stripe signs platform events and connected-account events with different endpoint secrets, and
  // one route that tried both in turn would turn "wrong secret" into a silent success path. The
  // audience is part of the route for that reason, and this is what says so: a body signed for the
  // platform endpoint must be refused by the payee endpoint.
  const event = {
    id: eventId(),
    object: "event",
    created: Math.floor(Date.now() / 1000),
    type: "account.updated",
    data: { object: { id: "acct_never_existed", object: "account" } },
  };
  const crossed = await deliverEvent(event, {
    route: "/v1/webhooks/stripe/connect",
    secret: webhookSecret(),
  });
  expect(crossed.status, "the platform secret must not open the payee endpoint").toBe(400);

  // The control: the same body on the endpoint that secret DOES belong to is accepted, so the
  // refusal above is about the audience rather than about the body.
  const straight = await deliverEvent(event, { secret: webhookSecret() });
  expect(straight.status).toBe(200);
});

// SPDX-License-Identifier: Apache-2.0
/**
 * What happens to the money at STRIPE when an auction resolves.
 *
 * Every other spec here stops at our own books. This one does not, because our books are exactly
 * what a broken rail integration would still look right in: a `ReleaseHold` entry, a `succeeded`
 * rail call and a settled round can all be present while the buyer's card is still holding £73.50
 * that nobody ever released. The only thing that can say otherwise is Stripe, so every assertion
 * below reads the PaymentIntent at Stripe and not our record of it.
 *
 * Two movements, in one auction, because they are each other's control:
 *
 *  - the loser's intent goes `requires_capture` → **canceled**, and
 *  - the winner's goes `requires_capture` → **succeeded** with a charge,
 *
 * and at each step the OTHER one is asserted to be unchanged. A test that only watched one would
 * pass just as happily against a worker that cancelled both, or captured both.
 */

import { putListing, sql, uniqueHandle } from "../helpers";
import {
  buyWithoutABrowser,
  checkoutRow,
  openTheRound,
  railCallsFor,
  releaseCallsForPayer,
  uniqueEmail,
} from "./checkout";
import { SKIP_REASON } from "./skip-notice";
import { expect, hasStripeCredentials, readIntent, test } from "./stack";

test.skip(!hasStripeCredentials(), SKIP_REASON);

test("outbid releases the loser's card at Stripe; the close captures the winner's", async () => {
  const handle = uniqueHandle("ck-rel");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6000 });
  await openTheRound(handle, 6000);

  // ── two real payments into one open round ─────────────────────────────────
  const loser = await buyWithoutABrowser({
    kind: "bid",
    seller: handle,
    amount_minor: 7000,
    currency: "USD",
    email: uniqueEmail("loser"),
    idempotency_key: `${handle}-loser`,
  });
  expect(loser.outcome).toMatch(/^booked:/);
  expect(
    loser.intent.status,
    "a bid into an open round is a HOLD: the card is authorised, not charged",
  ).toBe("requires_capture");

  const winner = await buyWithoutABrowser({
    kind: "bid",
    seller: handle,
    amount_minor: 8000,
    currency: "USD",
    email: uniqueEmail("winner"),
    idempotency_key: `${handle}-winner`,
  });
  expect(winner.outcome).toMatch(/^booked:/);
  expect(winner.intent.status).toBe("requires_capture");

  // ── the release, at Stripe ────────────────────────────────────────────────
  // The worker's own record is checked too, but AFTER Stripe: if the two ever disagree, the one
  // that matters to the person whose card it is has already been read.
  await expect
    .poll(async () => (await readIntent(loser.payment)).status, { timeout: 90_000 })
    .toBe("canceled");
  expect(
    (await readIntent(winner.payment)).status,
    "and only the loser's — a worker that cancelled both would pass a one-sided assertion",
  ).toBe("requires_capture");

  // Our own record agrees. Asked by PAYER rather than by rail reference, because a release
  // records none: cancelling an authorisation creates no object at Stripe, so the row is
  // deliberately written with a NULL `rail_ref` and a lookup by reference finds nothing — which
  // is exactly how a working release first read as a missing one here.
  const loserAccount = (await checkoutRow(loser.prepared.checkout_id)).account_id ?? "";
  const releaseCalls = await releaseCallsForPayer(loserAccount);
  expect(releaseCalls.map((call) => `${call.op}:${call.state}`)).toEqual(["release:succeeded"]);
  // The control: the WINNER has no release. One `release:succeeded` row on the losing payer and
  // none on the winning one is a different claim from "a release happened somewhere".
  const winnerAccount = (await checkoutRow(winner.prepared.checkout_id)).account_id ?? "";
  expect(await releaseCallsForPayer(winnerAccount)).toEqual([]);

  // ── the close, and the capture ────────────────────────────────────────────
  // The clock is rewound rather than waited out: an hour is not a test. Scoped to this seller so
  // a parallel spec's future-dated round stays untouched.
  await sql(
    `UPDATE p_auction.round SET scheduled_close = now() - interval '1 second'
      WHERE seller = $1 AND status = 'open'`,
    [handle],
  );
  await sql(
    `UPDATE ever_now_job SET run_at = now()
      WHERE kind = 'auction.close' AND payload->>'seller' = $1 AND completed_at IS NULL`,
    [handle],
  );

  await expect
    .poll(async () => (await readIntent(winner.payment)).status, { timeout: 90_000 })
    .toBe("succeeded");
  const captured = await readIntent(winner.payment);
  expect(
    captured.latest_charge,
    "a capture produces a charge — the object a refund and a transfer are made against",
  ).toBeTruthy();
  expect(
    (await readIntent(loser.payment)).status,
    "the loser stays released; a close must not reach into a cancelled authorisation",
  ).toBe("canceled");

  // The capture is recorded against the CHARGE, not the PaymentIntent — deliberately, because the
  // charge is the object a refund and a `source_transaction` transfer are made against, and
  // returning the intent would force every later movement to resolve it again. Asking by intent
  // id finds only the authorize, which is how this assertion first read as a missing capture.
  const captureCalls = await railCallsFor(captured.latest_charge ?? "");
  expect(captureCalls.map((call) => `${call.op}:${call.state}`)).toEqual(["capture:succeeded"]);
  // The authorize that ADOPTED the browser's payment is still the only one on the intent: a
  // capture must not have quietly authorised a second payment to charge.
  expect((await railCallsFor(winner.payment)).map((call) => call.op)).toEqual(["authorize"]);

  // ── and the domain agrees: the winner owns the slot ───────────────────────
  const slots = await sql<{ buyer: string; amount_minor: string }>(
    "SELECT buyer, amount_minor FROM p_auction.slot WHERE seller = $1 ORDER BY created_at",
    [handle],
  );
  // Two: the buy-now that opened the round, then the auction this test settled.
  expect(slots).toHaveLength(2);
  expect(slots[1]?.buyer).toBe(winnerAccount);
  expect(Number(slots[1]?.amount_minor)).toBe(8000);
  // The loser's account exists and owns nothing — being outbid costs a person nothing at all.
  expect(loserAccount).not.toBe(winnerAccount);
  expect(slots.map((slot) => slot.buyer)).not.toContain(loserAccount);
});

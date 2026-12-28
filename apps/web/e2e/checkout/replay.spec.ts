// SPDX-License-Identifier: Apache-2.0
/**
 * The same notification, twice — and the three separate things that stop it booking twice.
 *
 * Stripe redelivers. It redelivers after a timeout, after a 500, and after an operator presses
 * "resend" in the dashboard, and it redelivers the SAME event as well as different events about
 * the same payment. A checkout that booked once per delivery would place a buyer's bid twice and
 * authorise their card twice, which is the failure the whole idempotency design exists for.
 *
 * Three guards stand between a redelivery and a second booking, and this spec takes them away one
 * at a time so that each is shown to be doing something rather than merely present:
 *
 *  1. **the delivery guard** — the same `evt_` id is recognised and answered `replay`, and the
 *     booking path is not entered at all;
 *  2. **the checkout state guard** — a DIFFERENT event about the same payment does enter, finds a
 *     row that is already `booked`, and does nothing;
 *  3. **the auction engine's bid key** — with both of the above removed by hand, the booking path
 *     runs a second time in full and re-places the bid under the checkout's own idempotency key.
 *     `place_bid` finds that key already spent in `p_auction.bid_claim`, for the same request, and
 *     answers with the response it recorded and no effects, so nothing reaches the host to apply.
 *
 * The third is the one that survives when a person with database access removes the other two. The
 * payment legs are COUNTED rather than read off a balance throughout, because a second balanced
 * entry would leave every balance check passing (repo rule 2.2: balance is not idempotency).
 *
 * `ledger_idempotency`, the ledger's own claim on `(kind, reference)`, stands behind all three, and
 * this file never reaches it: a replayed key stops in the engine before any money command exists.
 * Taking the bid key away as well would not isolate it either: the engine would then judge the
 * request as a NEW bid into a round this buyer already leads, which is a question about the engine,
 * not about whether the ledger dedupes a money command. It is proved alone in Rust, where
 * nothing stands in front of it: `crates/ledger/tests/integrity.rs` posts one entry twice
 * (`replaying_the_same_entry_returns_the_original_and_posts_nothing_new`, with its control), and
 * `crates/integration-tests/tests/rail_dispatch.rs` applies one money command twice through the
 * host, concurrently (`two_concurrent_applies_of_one_command_dispatch_it_only_once`).
 *
 * A fourth assertion closes it: a genuinely different purchase DOES move the counter. Every
 * "unchanged" before it is therefore a statement about a number that can change. It comes last
 * because that purchase outbids the first buyer, whose hold is then released at Stripe — see
 * guard 3 for why nothing about the first payment may be asked of the booking path after that.
 */

import { putListing, sql, uniqueHandle } from "../helpers";
import {
  checkoutRow,
  ledgerKinds,
  openTheRound,
  paymentOf,
  prepareCheckout,
  railCallsFor,
  uniqueEmail,
} from "./checkout";
import { SKIP_REASON } from "./skip-notice";
import {
  deliverEvent,
  deliverIntentEvent,
  eventId,
  expect,
  hasStripeCredentials,
  payIntentServerSide,
  readIntent,
  test,
} from "./stack";

test.skip(!hasStripeCredentials(), SKIP_REASON);

/**
 * How long one wait for the worker's adopt may take. The test waits for two, and both together
 * with the rest of the test must fit the suite's 120-second test timeout.
 */
const ADOPT_WAIT_MS = 45_000;

/** How many payment legs one checkout's key has produced. The number this whole file watches. */
async function legs(key: string): Promise<number> {
  const kinds = await ledgerKinds(key);
  return kinds.filter((kind) => kind === "money.hold" || kind === "money.captured").length;
}

/** How many bids the auction engine holds for one seller — the domain's own count. */
async function bidCount(seller: string): Promise<number> {
  const rows = await sql<{ n: string }>(
    `SELECT count(*)::text AS n FROM p_auction.bid b
       JOIN p_auction.round r ON r.id = b.round_id WHERE r.seller = $1`,
    [seller],
  );
  return Number(rows[0]?.n ?? 0);
}

test("one event delivered twice books once — and the guard that stops it is provable", async () => {
  const handle = uniqueHandle("ck-rep");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6000 });
  await openTheRound(handle, 6000);
  const bidsAfterOpening = await bidCount(handle);

  const key = `${handle}-replay`;
  const prepared = await prepareCheckout({
    kind: "bid",
    seller: handle,
    amount_minor: 7000,
    currency: "USD",
    email: uniqueEmail("replay"),
    idempotency_key: key,
  });
  const payment = await paymentOf(prepared.checkout_id);
  await payIntentServerSide(payment);
  const stored = await checkoutRow(prepared.checkout_id);

  // The event, built once and kept, because "the same event" means the same id and the same bytes.
  const intent = await readIntent(payment);
  const event = {
    id: eventId(),
    object: "event",
    api_version: "2024-06-20",
    created: Math.floor(Date.now() / 1000),
    type: "payment_intent.amount_capturable_updated",
    data: { object: intent },
  };

  const first = await deliverEvent(event);
  expect(first.status).toBe(200);
  expect(first.body.replay ?? false).toBe(false);
  expect(first.body.outcome ?? "").toMatch(/^booked:/);
  expect(await legs(stored.idempotency_key)).toBe(1);
  expect(await bidCount(handle)).toBe(bidsAfterOpening + 1);

  // ── guard 1: the same event id ────────────────────────────────────────────
  const second = await deliverEvent(event);
  expect(
    second.status,
    "a redelivery is answered, never refused — Stripe would keep retrying",
  ).toBe(200);
  expect(second.body.replay, "and it is answered AS a replay, so the caller can tell").toBe(true);
  expect(second.body.outcome, "with the outcome recorded the first time, not a fresh one").toBe(
    first.body.outcome,
  );
  expect(await legs(stored.idempotency_key)).toBe(1);
  expect(await bidCount(handle)).toBe(bidsAfterOpening + 1);

  // ── guard 2: a different event about the same payment ─────────────────────
  // This one gets past the delivery guard entirely — it is a new id — and is stopped by the state
  // of the checkout it names. Distinguishing the two is the point of asserting `replay` above.
  const third = await deliverIntentEvent(payment);
  expect(third.status).toBe(200);
  expect(third.body.replay ?? false).toBe(false);
  expect(
    third.body.outcome,
    "a second, genuinely new event finds a checkout that is already booked",
  ).not.toMatch(/^booked:/);
  expect(await legs(stored.idempotency_key)).toBe(1);
  expect(await bidCount(handle)).toBe(bidsAfterOpening + 1);

  // ── guard 3: with the first two removed by hand ───────────────────────────
  // Both guards above are taken away — the delivery record is deleted, and the checkout is put
  // back to `pending` — so the booking path runs a second time, in full, against a payment that
  // is already booked. This is the state a database restore, a manual repair, or a bug in either
  // guard would produce.
  //
  // What holds here is the auction engine. The booking path re-places the bid under the checkout's
  // idempotency key, which is the bid's; `place_bid` finds it spent in `p_auction.bid_claim` for
  // the same seller, bidder and amount, and returns the response it recorded with no effects. The
  // booking path reports that response as booked, and `apply` is handed nothing, so no money
  // command is written and `ledger_idempotency` is never consulted (see the header for where it is
  // proved on its own).
  //
  // It runs BEFORE the rival below, and has to. The handler decides from the payment as Stripe
  // reports it when asked, not from the delivery's copy, and a `pending` checkout whose payment
  // Stripe reports `canceled` is closed (`closed:canceled`) without the booking path running.
  // Once the rival outbids this buyer, the worker releases their hold at Stripe — correctly, and
  // asynchronously — so after the rival this step races the worker: booked if it reads the
  // payment first, closed if the release lands first. Here the payment is still the round's
  // only hold, nothing can have released it, and the booking path is guaranteed to run.
  await sql("DELETE FROM p_payments_stripe.event WHERE object_id = $1", [payment]);
  await sql("UPDATE checkout_intent SET state = 'pending' WHERE id = $1", [prepared.checkout_id]);
  expect(
    (await checkoutRow(prepared.checkout_id)).state,
    "the guards really are gone for the next delivery",
  ).toBe("pending");

  const unguarded = await deliverEvent({ ...event, id: eventId() });
  expect(unguarded.status).toBe(200);
  expect(unguarded.body.replay ?? false, "nothing recognised this as a repeat any more").toBe(
    false,
  );
  expect(
    unguarded.body.outcome ?? "",
    "the booking path ran again in full and reported success",
  ).toMatch(/^booked:/);

  // And the ledger is unmoved. This is the assertion the whole file is for. The bid count below is
  // what names the layer that held: a booked outcome with no new bid row is the engine answering a
  // spent key, since a bid it actually placed would have written one.
  expect(
    await legs(stored.idempotency_key),
    "with the delivery guard and the state guard both removed, the engine's bid-key replay is what " +
      "keeps one payment leg: it answered with no effects, so no money command reached the ledger — " +
      "legs counted, not a balance (repo rule 2.2)",
  ).toBe(1);
  expect(
    await bidCount(handle),
    "and the engine placed no second bid: the checkout's own key is what it deduped on",
  ).toBe(bidsAfterOpening + 1);

  // The worker adopts this payment rather than authorising a second one — asynchronously, from
  // the job the first booking enqueued, and the call's row names the payment only once Stripe has
  // answered. So it is waited for, as `element-bid.spec.ts` waits for it, and waited for HERE:
  // this payment is still the round's only hold, so the adopt cannot meet the release the rival
  // below causes. Read once without waiting, the count at the end races Stripe's answer and can
  // find no call at all.
  await expect
    .poll(async () => (await railCallsFor(payment)).map((call) => `${call.op}:${call.state}`), {
      timeout: ADOPT_WAIT_MS,
    })
    .toContain("authorize:succeeded");

  // ── the counter is not blind ──────────────────────────────────────────────
  // Every "1" above is only meaningful if this query CAN return two. A genuinely different
  // purchase, by a different buyer, moves it.
  const rival = await prepareCheckout({
    kind: "bid",
    seller: handle,
    amount_minor: 8000,
    currency: "USD",
    email: uniqueEmail("rival"),
    idempotency_key: `${handle}-rival`,
  });
  const rivalPayment = await paymentOf(rival.checkout_id);
  await payIntentServerSide(rivalPayment);
  expect((await deliverIntentEvent(rivalPayment)).body.outcome ?? "").toMatch(/^booked:/);
  expect(
    await bidCount(handle),
    "the counter moves for a real second purchase, so 'unchanged' above is a claim",
  ).toBe(bidsAfterOpening + 2);
  expect(await legs(stored.idempotency_key), "and it stayed on the first buyer's key").toBe(1);

  // The buyer's card is unchanged too. A double-book that only the ledger refused would still be
  // visible at Stripe as a second authorisation, so the count is asked at the rail's own records.
  //
  // NOT the intent's STATUS. The rival above outbids this buyer, and an outbid buyer's
  // authorisation is released — correctly, and asynchronously — so `requires_capture` here is a
  // race with the worker rather than an invariant. It passed in a quiet run and failed the first
  // time the suite ran under load, which is the shape of a flake that would later be blamed on
  // Stripe. What IS invariant is that this payment was authorised once and its amount never moved;
  // whether it is later released is `release-and-capture.spec.ts`'s subject, not this file's.
  //
  // "Exactly one" is an absence — no second authorisation — so it needs the worker to have got
  // past every job the deliveries above could have enqueued. The worker takes fresh jobs one at a
  // time, in the order they were enqueued, and the rival's adopt was enqueued after all of them:
  // once it has an answer, a second authorisation of this payment would already be on the books.
  await expect
    .poll(
      async () => (await railCallsFor(rivalPayment)).map((call) => `${call.op}:${call.state}`),
      { timeout: ADOPT_WAIT_MS },
    )
    .toContain("authorize:succeeded");
  expect(
    (await railCallsFor(payment)).filter((call) => call.op === "authorize"),
    "one authorisation against this payment, however many times the event was delivered",
  ).toHaveLength(1);
  expect((await readIntent(payment)).amount).toBe(7350);
});

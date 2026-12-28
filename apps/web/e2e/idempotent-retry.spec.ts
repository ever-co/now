// SPDX-License-Identifier: Apache-2.0
/**
 * FR-4 — the retry that must not double-charge. The first POST reaches the server (the hold is
 * placed) but the CLIENT never hears the answer — the exact failure the idempotency key exists
 * for. The page's retry re-sends the SAME key; the server replays the original outcome; exactly
 * one hold and one recorded bid exist afterwards.
 */

import { expect, test } from "@playwright/test";
import { accountBid, putListing, signInBrowser, sql, uniqueHandle } from "./helpers";

/**
 * `expect(x).toBeDefined()` reports an absence in words a human can read, but it tells the type
 * checker nothing: under `noUncheckedIndexedAccess` every `rows[0]` below stays `T | undefined`
 * and every property read off it stays an unchecked one. This does both halves — the suite fails
 * with the sentence it is handed, and the value is narrowed for everything after the call.
 *
 * It also closes the hole `toBeDefined()` leaves open on its own: a `null` (this file parses one
 * straight out of a request body) satisfies "defined", so it would sail past the matcher and only
 * blow up later as a property read on nothing. Throwing on the same sentence means an absent row
 * can never reach an assertion below and be quietly compared against a value that is not there —
 * the way a test passes by absence.
 */
function mustExist<T>(value: T, whatItsAbsenceMeans: string): asserts value is NonNullable<T> {
  expect(value, whatItsAbsenceMeans).toBeDefined();
  if (value === null || value === undefined) throw new Error(whatItsAbsenceMeans);
}

test("a lost answer retries with the same key; one hold, one bid", async ({ page, context }) => {
  const handle = uniqueHandle("e2e-idem");
  // Signed in for the same reason as elsewhere: the retry semantics are the subject, not the gate.
  await signInBrowser(context, `buyer-${handle}`);
  await putListing(handle, { blockMinutes: 60, floorMinor: 6000 });
  const opener = await accountBid(handle, {
    as: "opener",
    amountMinor: 6000,
    idempotencyKey: `${handle}-open`,
  });
  expect(opener.outcome).toBe("won"); // the auction for the next slot is now open

  await page.goto(`/@${handle}`);
  await expect(page.locator("[data-market]")).toHaveAttribute("data-mode", "auction");

  const bodies: { idempotency_key: string; amount_minor: number }[] = [];
  let dropTheAnswer = true;
  await page.route("**/v1/sellers/*/bids", async (route) => {
    bodies.push(JSON.parse(route.request().postData() ?? "null"));
    if (dropTheAnswer) {
      dropTheAnswer = false;
      // The server processes the bid for real — then the network "fails" before the client
      // hears the verdict. This is the case a same-key retry exists for; aborting BEFORE the
      // server saw anything would only prove the easy half.
      await route.fetch();
      await route.abort("failed");
    } else {
      await route.continue();
    }
  });

  await page.locator(".bid-amount").fill("70");
  await page.locator("[data-bid-submit]").click();
  // The page is honest about the unknown: it does not claim failure, it says "we don't know",
  // and it promises the retry is safe.
  await expect(page.locator("[data-bid-status]")).toContainText(
    "We don't know whether that bid went through",
  );

  // The page's retry affordance is the same submit button — the unresolved attempt keeps its key.
  await page.locator("[data-bid-submit]").click();
  await expect(page.locator("[data-bid-status]")).toContainText("You lead");

  // Both requests carried the SAME idempotency key.
  expect(bodies).toHaveLength(2);
  const firstAttempt = bodies[0];
  const retryAttempt = bodies[1];
  mustExist(
    firstAttempt,
    "the first POST's body was never captured, so the amount and the key read off it below would describe a request the route handler never saw",
  );
  mustExist(
    retryAttempt,
    "the retry's body was never captured — with no second request there is nothing for the key comparison below to compare against, and `the retry re-sent the same key` would hold without a retry having happened",
  );
  expect(firstAttempt.amount_minor).toBe(7000);
  expect(retryAttempt.idempotency_key).toBe(firstAttempt.idempotency_key);
  const key = firstAttempt.idempotency_key;

  // And the money moved ONCE. The hold's ledger entry derives its reference from the key, so a
  // duplicate would be countable right here. The reference is QUALIFIED — `{plugin}:{space}:
  // {key}:{purpose}` — because two plugins minting from one caller key would otherwise be one purchase to
  // the ledger, and a caller could mint a system reference; an exact-match on `{key}:hold` counts
  // zero of everything, which would read as "no money moved" and pass a broken product.
  const holds = await sql<{ n: number }>(
    "SELECT count(*)::int AS n FROM ledger_entry WHERE kind = 'money.hold' AND reference = $1",
    [`auction:bid:${key}:hold`],
  );
  const holdCount = holds[0];
  mustExist(
    holdCount,
    "the hold count came back with no row at all — `count(*)` always returns exactly one, so an empty result means this query never reached the ledger, and the 1 asserted below would be a statement about money nobody counted",
  );
  expect(holdCount.n).toBe(1);

  // One recorded bid at $70 on this seller's round — not two.
  const bids = await sql<{ n: number }>(
    `SELECT count(*)::int AS n
       FROM p_auction.bid b JOIN p_auction.round r ON r.id = b.round_id
      WHERE r.seller = $1 AND b.amount_minor = 7000`,
    [handle],
  );
  const bidCount = bids[0];
  mustExist(
    bidCount,
    "the recorded-bid count came back with no row at all — `count(*)` always returns exactly one, so an empty result means the round join never ran, which is not the same fact as `exactly one bid was recorded`",
  );
  expect(bidCount.n).toBe(1);

  // One idempotency claim, holding the verbatim replayed response.
  const claims = await sql<{ n: number }>(
    "SELECT count(*)::int AS n FROM p_auction.bid_claim WHERE idempotency_key = $1",
    [key],
  );
  const claimCount = claims[0];
  mustExist(
    claimCount,
    "the idempotency-claim count came back with no row at all — `count(*)` always returns exactly one, so an empty result means the claim table was never read, and the replay this whole test exists to prove would go unexamined",
  );
  expect(claimCount.n).toBe(1);
});

// SPDX-License-Identifier: Apache-2.0
/**
 * Matrix row 38 — the price floor: what a seller may change about it, when the change takes
 * effect, and the one thing it may never do.
 *
 * # Why this route needs a test more than most
 *
 * `PUT /v1/sellers/{seller}/floor` (`api/src/market.rs::reset_floor`) landed at consolidation and
 * has been carried in the matrix as *merged, unproven* ever since. It has no dashboard control —
 * `/docs/api` is the only place it is offered — so nothing in the product exercises it, and a
 * regression in it would be invisible until a seller used the documented API and found their own
 * auction re-priced under a buyer who had already committed money to it.
 *
 * # The rulings being held (D9, and D55 over it)
 *
 * A reset is **pending**: it is recorded against the listing and lands at the next auction
 * boundary, never inside a round that people are already bidding in. And at that boundary it is
 * clamped — `store::record_sale` takes `max(pending reset, the winning bid)`, so a reset can raise
 * a floor past a sale but can never drop it below one. Both halves matter and each is worthless
 * without the other:
 *
 *  - Without the clamp, a seller could sell an hour for $80 and re-open at $10, and the ratchet D9
 *    exists to create would be undone by the seller it protects.
 *  - Without the reset landing at all, the clamp would be trivially satisfied by an implementation
 *    that ignored resets entirely — which is why the second test here raises the floor and insists
 *    the raise DOES take. That test is the first one's control, and neither is honest alone.
 *
 * D55 then took back D9's "even $1": a reset under the $5 minimum sale is refused with the listing
 * route's own 422, and one already stored before that refusal existed never lands at a lapse
 * (`crates/api/tests/floor_reset_minimum.rs` holds the boundary half, where a stored row can be
 * written directly and the log line read).
 */

import { expect, test } from "@playwright/test";
import {
  API,
  accountBid,
  getMarket,
  putListing,
  sellerSession,
  sql,
  uniqueHandle,
} from "./helpers";

/** The documented reset, as the seller who owns the handle — the route checks ownership. */
async function resetFloorAnswer(
  handle: string,
  floorMinor: number,
  currency = "USD",
): Promise<{ status: number; text: string }> {
  const token = await sellerSession(handle);
  const response = await fetch(`${API}/v1/sellers/${encodeURIComponent(handle)}/floor`, {
    method: "PUT",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({ floor_minor: floorMinor, currency }),
  });
  return { status: response.status, text: await response.text() };
}

async function resetFloor(handle: string, floorMinor: number): Promise<number> {
  return (await resetFloorAnswer(handle, floorMinor)).status;
}

/** The reset waiting on the listing row, or null — what the next boundary will read. */
async function pendingReset(handle: string): Promise<string | null> {
  const rows = await sql<{ pending: string | null }>(
    "SELECT pending_floor_minor::text AS pending FROM p_auction.listing WHERE seller = $1",
    [handle],
  );
  const row = rows[0];
  // A missing row would read as "nothing pending" too, which is the very thing being asserted.
  if (!row) throw new Error(`no p_auction.listing row for ${handle}`);
  return row.pending;
}

/** Rewind the open round and its close job so the worker settles it now instead of in an hour. */
async function closeNow(handle: string): Promise<void> {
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
}

test("a reset cannot undercut a bid somebody has already committed", async ({ page }) => {
  const handle = uniqueHandle("floor-cut");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6_000 });
  // The first buy opens the rolling auction; the second is real money committed inside it.
  await accountBid(handle, {
    as: "opener",
    amountMinor: 6_000,
    idempotencyKey: `${handle}-open`,
  });
  const committed = await accountBid(handle, {
    as: "committed",
    amountMinor: 8_000,
    idempotencyKey: `${handle}-lead`,
  });
  expect(committed.outcome).toBe("leading");

  // The seller now tries to drop their floor to a tenth of the standing bid. The route ACCEPTS
  // it — this is a legitimate thing to ask for, and refusing it would stop a seller lowering a
  // price that nobody has bid on yet.
  expect(await resetFloor(handle, 1_000)).toBe(204);

  // ── Inside the round, nothing moved ───────────────────────────────────────
  //
  // The round carries its own floor, so a reset (or a listing edit) cannot re-price an auction
  // people are already in. The minimum a new bidder must beat is still driven by the $80 standing
  // bid, not by the $10 the seller just asked for.
  const during = await getMarket(handle);
  expect(during.mode).toBe("auction");
  expect(during.floor_minor).toBe(6_000);
  expect(during.leader_amount_minor).toBe(8_000);
  expect(Number(during.minimum_next_bid_minor)).toBeGreaterThan(8_000);

  // And the page a buyer reads says the same thing: the quote is the auction's, never the
  // seller's pending wish.
  await page.goto(`/@${handle}`);
  await expect(page.locator("[data-leader]")).toHaveAttribute("data-minor", "8000");
  await expect(page.locator("[data-min-bid]")).toHaveAttribute(
    "data-minor",
    String(during.minimum_next_bid_minor),
  );

  // ── At the boundary, the clamp ────────────────────────────────────────────
  await closeNow(handle);
  await expect
    .poll(async () => (await getMarket(handle)).floor_minor, { timeout: 15_000 })
    .toBe(8_000);

  // Exactly the committed bid. Not "at least" it: a lower bound would pass on a floor of $10, and
  // a floor of $10 after an $80 sale is the entire defect.
  const after = await getMarket(handle);
  expect(after.mode).toBe("auction");
  expect(after.floor_minor).toBe(8_000);
  expect(after.leader_amount_minor).toBeNull();
  // The pending reset was spent, not left lying in wait to fire at the next close.
  const listing = await sql<{ pending: string | null; floor: string }>(
    `SELECT pending_floor_minor::text AS pending, floor_minor::text AS floor
       FROM p_auction.listing WHERE seller = $1`,
    [handle],
  );
  // The row comes out of the result set before anything is read off it, because the two
  // assertions below are the shape a vanished listing would also wear: no row means no `pending`
  // to be null and no `floor` to compare, and `Number(undefined)` is NaN, not $80. Insisting the
  // row is here first is what keeps "the reset was spent" a statement about this seller's listing
  // rather than about an empty result set.
  const row = listing[0];
  expect(
    row,
    `no p_auction.listing row for ${handle}, so the spent-reset and clamped-floor checks below are reading columns off nothing`,
  ).toBeDefined();
  if (!row) throw new Error("the listing row asserted present above then vanished — impossible");
  expect(row.pending).toBeNull();
  expect(Number(row.floor)).toBe(8_000);

  // What a visitor now reads: the next hour starts at what the last one sold for.
  await page.reload();
  await expect(page.locator("[data-min-bid]")).toHaveAttribute("data-minor", "8000");
  await expect(page.locator("[data-min-bid]")).toHaveText("$80.00");
});

test("a reset ABOVE the sale price does land at the boundary — the control for the clamp", async ({
  page,
}) => {
  // The same shape as the test above with one number changed, and it exists to prove that test
  // asserts something. An implementation that dropped every reset on the floor would pass "the
  // floor did not fall to $10" perfectly; it fails here, where the seller's $200 must actually
  // arrive.
  const handle = uniqueHandle("floor-up");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6_000 });
  await accountBid(handle, { as: "opener", amountMinor: 6_000, idempotencyKey: `${handle}-open` });
  const committed = await accountBid(handle, {
    as: "committed",
    amountMinor: 8_000,
    idempotencyKey: `${handle}-lead`,
  });
  expect(committed.outcome).toBe("leading");

  expect(await resetFloor(handle, 20_000)).toBe(204);
  // Still pending, still invisible to the open round — a raise is no more immediate than a cut.
  expect((await getMarket(handle)).floor_minor).toBe(6_000);

  await closeNow(handle);
  await expect
    .poll(async () => (await getMarket(handle)).floor_minor, { timeout: 15_000 })
    .toBe(20_000);
  expect((await getMarket(handle)).leader_amount_minor).toBeNull();

  await page.goto(`/@${handle}`);
  await expect(page.locator("[data-min-bid]")).toHaveAttribute("data-minor", "20000");
  await expect(page.locator("[data-min-bid]")).toHaveText("$200.00");
});

test("with nothing committed, the reset lands whole and the seller is sellable at the new price", async ({
  page,
}) => {
  // The lapse boundary: a round that closes with no bidder in it. D9's clamp has nothing to clamp
  // against, so the seller's own number lands exactly — including downwards, which is the case a
  // seller who over-priced their first hour actually needs.
  const handle = uniqueHandle("floor-lapse");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6_000 });
  // One buy-now opens the next round; nobody bids in it.
  const first = await accountBid(handle, {
    as: "opener",
    amountMinor: 6_000,
    idempotencyKey: `${handle}-open`,
  });
  expect(first.outcome).toBe("won");
  expect((await getMarket(handle)).mode).toBe("auction");

  expect(await resetFloor(handle, 1_000)).toBe(204);
  await closeNow(handle);

  // The round lapsed, so the seller is back to a fixed price — and it is the price they asked for.
  await expect
    .poll(async () => (await getMarket(handle)).mode, { timeout: 15_000 })
    .toBe("buy_now");
  const market = await getMarket(handle);
  expect(market.floor_minor).toBe(1_000);

  // The page quotes it with the buyer fee on top: $10.00 + 5 % = $10.50. The floor and the charge
  // are different numbers and this is where a page that confused them would say $10.00.
  await page.goto(`/@${handle}`);
  await expect(page.locator("[data-market]")).toHaveAttribute("data-mode", "buy_now");
  await expect(page.locator("[data-charged]")).toHaveAttribute("data-minor", "1050");
});

test("a reset under the $5 minimum sale is refused as the listing form refuses it, and $5.00 is not", async () => {
  // D9 once let a seller reset "to ANY value — even $1". D55 replaced that with a $5 minimum on
  // every sale, and the listing route has refused a sub-minimum floor since. This route did not:
  // it answered 204 to $1 and the next lapse applied it. Behaviour only here — status, whether a
  // refusal is explained, and what the row holds — because the sentence and its rendering belong
  // to the listing form's own specs, and a layout assertion in a money spec is how an e2e goes red
  // on one operating system and green on another.
  const handle = uniqueHandle("floor-min");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6_000 });

  const dollar = await resetFloorAnswer(handle, 100);
  expect(dollar.status).toBe(422);
  expect(dollar.text).toContain("minimum sale");
  const cent = await resetFloorAnswer(handle, 499);
  expect(cent.status).toBe(422);
  // A refused reset stores nothing for a later boundary to apply.
  expect(await pendingReset(handle)).toBeNull();

  // Not a currency this listing is priced in: refused, never re-read as dollars.
  expect((await resetFloorAnswer(handle, 600, "EUR")).status).toBe(422);
  expect(await pendingReset(handle)).toBeNull();

  // The control. Exactly the minimum is a reset the seller may make, and it is recorded — so the
  // refusals above are about the amount and the currency, not a route that refuses every reset.
  const five = await resetFloorAnswer(handle, 500);
  expect(five.status, five.text).toBe(204);
  expect(await pendingReset(handle)).toBe("500");
  // Pending, not applied: the market still quotes the floor the listing set.
  expect((await getMarket(handle)).floor_minor).toBe(6_000);
});

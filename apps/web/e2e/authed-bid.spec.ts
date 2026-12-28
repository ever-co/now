// SPDX-License-Identifier: Apache-2.0
/**
 * Authed bidding: a signed-in buyer bids as their ACCOUNT, no matter what the page's script
 * puts in the body — the identity seam (`crates/api/src/my.rs`) enforced at the money endpoint.
 *
 * Three claims, each held end to end:
 *
 *  1. The browser's cookie reaches the API: serve.mjs forwards `ever_now_session` as
 *     `x-ever-now-session` on proxied `/v1` calls — the page's own bid POST, unmodified.
 *  2. The API overrides the body's bidder with the session's account id, so the purchase lands
 *     on the buyer's dashboard — the product-level proof that the whole chain held, because
 *     `/v1/my/overview` keys purchases on the account id and nothing else.
 *  3. A presented-but-DEAD session is a 401, never a quiet demotion to guest: money must not
 *     book under an identity the buyer does not know they have.
 */

import { expect, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import {
  API,
  apiSession,
  gotoDashboard,
  launchPosture,
  ledgerEntriesForKey,
  putListing,
  sql,
  uniqueHandle,
} from "./helpers";

/**
 * The first row of a `sql()` read, with an EMPTY result made loud instead of typed away.
 *
 * Both reads below are `count(*)` queries — a shape that always has exactly one row to give back —
 * so no rows at all does not mean "none of them were written", it means the read never reported on
 * the key it names. Indexed blind, those two answers are the same expression, and the difference is
 * the entire worth of the assertion underneath: `toBe(0)` against a row that was never there proves
 * nothing about the refused bid. So the absence gets named here, in the caller's own words, before
 * anything is read off it.
 */
function firstRow<Row>(rows: Row[], absence: string): Row {
  const row = rows[0];
  expect(row, absence).toBeDefined();
  // `expect` has already thrown by the time this runs; the throw keeps the empty result a failure
  // carrying the same sentence rather than a value the lines below would have to pretend about.
  if (row === undefined) throw new Error(absence);
  return row;
}

test("a signed-in buy-now lands on the buyer's dashboard purchases", async ({ page, context }) => {
  const seller = uniqueHandle("authbuy");
  await putListing(seller, { blockMinutes: 60, floorMinor: 6000 }); // $60 / hour

  const buyerEmail = `${uniqueHandle("buyer")}@example.test`;
  const token = await apiSession(buyerEmail);
  await context.addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);

  // The REAL page, the REAL form — market.js still submits its guest id in the body, which is
  // exactly the point: the session must beat it.
  await page.goto(`/@${seller}`);
  const submit = page.locator("[data-bid-submit]");
  await expect(submit).toHaveText("Take it now");
  await expect(submit).toBeEnabled();
  await submit.click();
  await expect(page.locator("[data-bid-status]")).toContainText("You won this slot");

  // The product-level proof: the purchase is on MY dashboard, keyed by MY account id.
  await gotoDashboard(page, "purchases");
  await expect(page.locator("[data-dash-purchases]")).toContainText(seller);
  await expect(page.locator("[data-dash-purchases]")).toContainText("$60.00");
});

test("a dead session is a 401 on the money path, not a quiet guest bid", async () => {
  const seller = uniqueHandle("deadbid");
  await putListing(seller, { blockMinutes: 60, floorMinor: 6000 });

  const response = await fetch(`${API}/v1/sellers/${encodeURIComponent(seller)}/bids`, {
    method: "POST",
    headers: {
      "content-type": "application/json",
      "x-ever-now-session": "not-a-live-session-token",
    },
    body: JSON.stringify({
      bidder: "guest-shadow",
      amount_minor: 6000,
      currency: "USD",
      idempotency_key: uniqueHandle("dead-key"),
    }),
  });
  expect(response.status).toBe(401);

  // The control from the guarded side: the SAME body with no credential at all.
  //
  // What that proves depends on the posture, and both readings matter. Where the guest lane is
  // open, this separates "your session is dead" from "you presented nothing" — without it, the
  // 401 above could just as well be the endpoint refusing everybody. Where a signed-out
  // visitor may not bid (ruled), so the same request is the NEGATIVE control: refused, and no money
  // moved.
  const guestKey = uniqueHandle("guest-key");
  const guest = await fetch(`${API}/v1/sellers/${encodeURIComponent(seller)}/bids`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      bidder: "guest-shadow",
      amount_minor: 6000,
      currency: "USD",
      idempotency_key: guestKey,
    }),
  });

  if (!launchPosture) {
    expect(guest.ok).toBe(true);
    return;
  }

  expect(guest.status).toBe(401);
  // A 401 that still wrote something would be the worst of both: refused to the caller and real in
  // the ledger. The ruling is 401 AND no domain write, so the absence is asserted where it would
  // have landed rather than inferred from the status.
  expect(await ledgerEntriesForKey(guestKey)).toBe(0);
  const claims = await sql<{ n: number }>(
    "SELECT count(*)::int AS n FROM p_auction.bid_claim WHERE idempotency_key = $1",
    [guestKey],
  );
  const claimCount = firstRow(
    claims,
    "the bid_claim count for the refused guest key came back with no row, so nothing below can say whether that 401 still minted a claim",
  );
  expect(claimCount.n).toBe(0);
  const slots = await sql<{ n: number }>(
    "SELECT count(*)::int AS n FROM p_auction.slot WHERE seller = $1",
    [seller],
  );
  const slotCount = firstRow(
    slots,
    "the slot count for this seller came back with no row, so the refused bid's absence from the auction is unread rather than proven",
  );
  expect(slotCount.n).toBe(0);
});

// SPDX-License-Identifier: Apache-2.0
/**
 * Rejection honesty — a refused bid renders its reason and moves NO money. Two layers:
 *
 *  1. API level, truly idle seller: below-floor is a clean `rejected` outcome with zero side
 *     effects — no ledger trail, no slot, no idempotency claim (a rejection must stay free to
 *     retry), and the market still in buy-now.
 *  2. Through the real page: a buyer whose page loaded while the seller was idle clicks Take it now
 *     after a rival's purchase ratcheted the floor above their price. The server refuses, the
 *     page renders the server's reason, and the buyer's money never moved.
 *
 * The money-absence assertions carry a known-good control: the RIVAL's key, whose purchase DID
 * move money, is counted with the identical query and must be non-zero — proving the query can
 * see ledger trails at all.
 */

import { expect, test } from "@playwright/test";
import {
  accountBid,
  getMarket,
  ledgerEntriesForKey,
  putListing,
  signInBrowser,
  sql,
  uniqueHandle,
} from "./helpers";

test("below the floor on an idle seller: rejected, and nothing happened", async () => {
  const handle = uniqueHandle("e2e-rej-api");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6000 });

  const key = `${handle}-low`;
  // An ACCOUNT bidder: this spec is about a bid being refused for its AMOUNT, and under the launch
  // posture a credential-free bid is refused for its credential instead — a different rejection
  // that would let this test pass while proving nothing about the floor.
  const rejected = await accountBid(handle, {
    as: "cheapskate",
    amountMinor: 500,
    idempotencyKey: key,
  });
  expect(rejected.outcome).toBe("rejected");
  expect(String(rejected.reason)).toContain("below the floor of 60");

  // NO side effects — each absence checked where it would have landed.
  expect(await ledgerEntriesForKey(key)).toBe(0); // no money moved
  const slots = await sql<{ n: number }>(
    "SELECT count(*)::int AS n FROM p_auction.slot WHERE seller = $1",
    [handle],
  );
  // A `count(*)` answers with exactly one row, so no row at all means the query never reached the
  // table — and a zero read off a row that is not there would report "no slot sold" just as loudly
  // for a sale that DID happen. Name the row and prove it arrived before reading the count out.
  const slotCount = slots[0];
  expect(
    slotCount,
    "the slot count query came back with no row, so it cannot testify that no slot was sold",
  ).toBeDefined();
  if (!slotCount) throw new Error("the slot count query returned no rows at all");
  expect(slotCount.n).toBe(0); // no slot sold
  const claims = await sql<{ n: number }>(
    "SELECT count(*)::int AS n FROM p_auction.bid_claim WHERE idempotency_key = $1",
    [key],
  );
  // Same shape as the slot count above: the absent row and the honest zero look identical once
  // read, and this is the one that decides whether a refused bidder may try again.
  const claimCount = claims[0];
  expect(
    claimCount,
    "the bid_claim count query came back with no row, so it cannot testify that the key is free",
  ).toBeDefined();
  if (!claimCount) throw new Error("the bid_claim count query returned no rows at all");
  expect(claimCount.n).toBe(0); // a rejection claims no key — it must stay free to retry
  const market = await getMarket(handle);
  expect(market.mode).toBe("buy_now"); // still idle, floor untouched
  expect(market.floor_minor).toBe(6000);
});

test("the page renders the server's rejection and no money moved", async ({ page, context }) => {
  const handle = uniqueHandle("e2e-rej-ui");
  // A signed-in buyer, so that under the launch posture the server rejects this bid for its AMOUNT
  // rather than for its credential. An anonymous browser is refused there — correctly — and this
  // spec is named for what the page shows when the FLOOR refuses a bid, which is a different
  // sentence the page has to be able to say.
  await signInBrowser(context, `buyer-${handle}`);
  await putListing(handle, { blockMinutes: 60, floorMinor: 6000 });

  // The buyer's page loads while the seller is idle: Take it now at $60.
  await page.goto(`/@${handle}`);
  await expect(page.locator("[data-market]")).toHaveAttribute("data-mode", "buy_now");
  await expect(page.locator("[data-bid-submit]")).toBeEnabled();

  // A rival buys ABOVE the floor before our buyer clicks; the ratchet (D9) moves the floor to
  // $80 and the next-slot auction opens there. Our buyer's page still offers $60.
  const rivalKey = `${handle}-rival`;
  // A rival ACCOUNT, for the same reason as above: the ratchet is what this sets up, not the
  // question of who may bid.
  const rival = await accountBid(handle, {
    as: "rival",
    amountMinor: 8000,
    idempotencyKey: rivalKey,
  });
  expect(rival.outcome).toBe("won");

  // Capture what the page actually sends, to trace the money by its key afterwards.
  const sent: { idempotency_key: string; amount_minor: number }[] = [];
  page.on("request", (request) => {
    if (request.method() === "POST" && request.url().includes("/bids")) {
      sent.push(JSON.parse(request.postData() ?? "null"));
    }
  });

  await page.locator("[data-bid-submit]").click();

  // The server's refusal, rendered verbatim by the page — an honest "no", not a silent failure
  // and not a fake success.
  await expect(page.locator("[data-bid-status]")).toContainText(
    "Bid not accepted: below the floor of 80",
  );

  // The bid really went to the server (this was not a client-side gate)…
  expect(sent).toHaveLength(1);
  // The captured POST body is what both of the next assertions are ABOUT: the amount the page
  // offered, and the key any money would have been referenced by. With nothing captured there is
  // no bid to trace, and the zero ledger count further down would be measuring this capture
  // rather than the server's refusal — so the body is named and proved to exist first. A request
  // that carried no body at all parses to `null`, which is defined; the throw catches that too.
  const submitted = sent[0];
  expect(
    submitted,
    "the page's bid POST was never captured, so the amount and money trail below measure nothing",
  ).toBeDefined();
  if (!submitted) throw new Error("no bid request body was captured from the page");
  expect(submitted.amount_minor).toBe(6000);

  // …and NO money moved for it. Control first: the rival's key shows a real ledger trail via
  // the identical query, so a zero below is a proven absence, not a broken query.
  expect(await ledgerEntriesForKey(rivalKey)).toBeGreaterThan(0);
  expect(await ledgerEntriesForKey(submitted.idempotency_key)).toBe(0);

  // No bid row exists at the refused amount on any of this seller's rounds.
  const bids = await sql<{ n: number }>(
    `SELECT count(*)::int AS n
       FROM p_auction.bid b JOIN p_auction.round r ON r.id = b.round_id
      WHERE r.seller = $1 AND b.amount_minor = 6000`,
    [handle],
  );
  // The last of the three counts, and the same trap: a missing row and a genuine zero both read
  // as "no bid at the refused amount", and only one of them is evidence.
  const refusedBidCount = bids[0];
  expect(
    refusedBidCount,
    "the bid count query came back with no row, so it cannot testify that the $60 bid never landed",
  ).toBeDefined();
  if (!refusedBidCount) throw new Error("the bid count query returned no rows at all");
  expect(refusedBidCount.n).toBe(0);
});

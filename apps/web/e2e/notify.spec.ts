// SPDX-License-Identifier: Apache-2.0
/**
 * The notification fan-out end to end (D13): real bids through the real API, the worker's
 * notify pass consuming the same committed outbox the SSE dispatcher reads, and the mails
 * arriving — read through the dev-mail door, which is the same `mail_outbox` a real provider
 * will drain.
 *
 * The three mails that exist today: the seller's "you sold", the buyer's "you won", and the
 * displaced bidder's rebid nudge (the one person an auction event is about who is by
 * definition no longer watching the page).
 */

import { expect, test } from "@playwright/test";
import {
  API,
  accountBid,
  apiSession,
  claimHandle,
  launchPosture,
  postBid,
  putListing,
  uniqueHandle,
} from "./helpers";

async function mailFor(email: string): Promise<{ subject: string; body: string }[]> {
  const response = await fetch(`${API}/v1/dev/mail?to=${encodeURIComponent(email)}`);
  if (!response.ok) return [];
  return ((await response.json()) as { mail: { subject: string; body: string }[] }).mail;
}

async function sessionBid(token: string, seller: string, amountMinor: number): Promise<Response> {
  return fetch(`${API}/v1/sellers/${encodeURIComponent(seller)}/bids`, {
    method: "POST",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({
      bidder: "ignored-by-the-session",
      amount_minor: amountMinor,
      currency: "USD",
      idempotency_key: uniqueHandle("nbid"),
    }),
  });
}

test("sold, won, and outbid all reach the people they name", async () => {
  test.setTimeout(60_000);

  // A seller with an ACCOUNT — the handle resolves to an address.
  const seller = uniqueHandle("mailer");
  const sellerEmail = `${seller}@example.test`;
  const sellerToken = await apiSession(sellerEmail);
  await claimHandle(sellerToken, seller);
  await putListing(seller, { blockMinutes: 60, floorMinor: 6000 }, sellerToken);

  // The opening buy-now, which also opens the next-slot auction the rest of this test needs.
  //
  // WHO buys depends on the posture, and only one half of the claim survives the change. Before
  // launch a guest may buy, and that is worth proving here: the seller gets their "you sold" while
  // the guest gets nothing, because no address exists to send to. At launch a signed-out visitor
  // may not bid at all (ruled), so the sale is made by an account and the guest half of the claim
  // is simply not a thing that can happen — `authed-bid.spec.ts` holds the refusal, with the
  // no-write assertions that go with it.
  //
  // The seller's mail is asserted in both, because that is what this test is named for.
  if (launchPosture) {
    await accountBid(seller, {
      as: "opening-buyer",
      amountMinor: 6000,
      idempotencyKey: uniqueHandle("gkey"),
    });
  } else {
    await postBid(seller, {
      bidder: `guest-${uniqueHandle("g")}`,
      amountMinor: 6000,
      idempotencyKey: uniqueHandle("gkey"),
    });
  }
  await expect
    .poll(async () => (await mailFor(sellerEmail)).some((m) => m.subject.includes("You sold")), {
      timeout: 20_000,
    })
    .toBe(true);

  // Two ACCOUNT bidders on the opened auction: the second displaces the first, and the
  // displaced one — who cannot see the page any more — gets the nudge.
  const outbidEmail = `${uniqueHandle("loser")}@example.test`;
  const outbidToken = await apiSession(outbidEmail);
  expect((await sessionBid(outbidToken, seller, 7000)).ok).toBe(true);
  const winnerToken = await apiSession(`${uniqueHandle("winner")}@example.test`);
  expect((await sessionBid(winnerToken, seller, 8000)).ok).toBe(true);

  // `.some`, never `.length`: every apiSession account already holds its magic-link mail, so a
  // count-based poll passes before the nudge exists (it did — that was this spec's first red).
  await expect
    .poll(async () => (await mailFor(outbidEmail)).some((m) => m.subject.includes("Outbid")), {
      timeout: 20_000,
    })
    .toBe(true);
  const nudge = (await mailFor(outbidEmail)).find((m) => m.subject.includes("Outbid"));
  if (!nudge) throw new Error("polled true then vanished — impossible");
  // The money-state line states what actually happened, and the deep link is the rebid door.
  expect(nudge.body).toContain("no longer the leading bidder");
  expect(nudge.body).toContain("to retake");
  expect(nudge.body).toContain(`/@${seller}`);
  // It does not say "your money was released back … nothing of yours is held": a test
  // requiring those words would enforce a sentence that is false in the capture lane (a displaced
  // leader is refunded, not released) and false in both lanes while no `MoneyCommand` reaches a
  // payment rail. The absence assertion is the part that stops it returning.
  expect(nudge.body).not.toContain("released back");
  expect(nudge.body).not.toContain("nothing of yours is held");

  // An authed buy-now on a fresh seller: the buyer's own "you won", exact slot included.
  const seller2 = uniqueHandle("mailer2");
  await putListing(seller2, { blockMinutes: 60, floorMinor: 5000 });
  const buyerEmail = `${uniqueHandle("buyer")}@example.test`;
  const buyerToken = await apiSession(buyerEmail);
  expect((await sessionBid(buyerToken, seller2, 5000)).ok).toBe(true);
  await expect
    .poll(async () => (await mailFor(buyerEmail)).some((m) => m.subject.includes("You won")), {
      timeout: 20_000,
    })
    .toBe(true);
  const won = (await mailFor(buyerEmail)).find((m) => m.subject.includes("You won"));
  expect(won?.body).toContain("/dashboard");
});

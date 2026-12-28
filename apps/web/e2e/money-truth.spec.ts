// SPDX-License-Identifier: Apache-2.0
/**
 * The three sentences a marketplace cannot get wrong, asserted in a browser against a real stack.
 *
 * Each one is a *shown* number checked against the number the API actually moves. Neither half is
 * enough on its own: a total nobody reads proves nothing, and a page that renders a plausible
 * figure proves less than nothing if the charge disagrees with it. So every assertion below pairs
 * the rendered string with the API's own answer for the same amount.
 *
 * 1. **A refusal freezes the seller's money and the wallet says so.** Buyer and seller were told
 *    opposite things about the same $58.50: the buyer's panel read *"The seller is not paid while
 *    this is open"* while the wallet read *"Held $58.50 — becomes payable 72 hours after it
 *    settles"*. Worse, the hold expires and the refusal does not, so the money moved into
 *    "Available now".
 * 2. **A number a seller is about to pay is the number that leaves their account.** The dashboard's
 *    claim form said *"You pay the full amount you enter, now"*; entering `8.00` charged `8.40`.
 * 3. **A buyer learns the total before the click.** The auction lane showed no figure until after
 *    Place bid opened the pay step, while the idle lane in the same component had always shown one.
 *
 * The arithmetic itself is proved in Rust (`plugins/auction/tests/engine.rs`) and in the unit
 * suite; what these specs add is that the page a person actually looks at carries it.
 */

import { expect, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import {
  API,
  accountBid,
  apiSession,
  claimHandle,
  gotoDashboard,
  putListing,
  sql,
  uniqueHandle,
} from "./helpers";

/**
 * A retry-safe key for one attempt.
 *
 * Deliberately not `uniqueHandle`: a key is not a handle, has none of a handle's length or slug
 * rules, and borrowing that helper for one spends its 14-character prefix budget on a string
 * nobody will ever read.
 */
function key(label: string): string {
  return `${label}-${Date.now()}-${Math.random().toString(36).slice(2, 10)}`;
}

/** The buyer session an `accountBid` books to — the only party who may refuse the sale. */
async function buyerSessionFor(as: string, handle: string): Promise<string> {
  return apiSession(`${as}-${handle}@e2e.test`);
}

test("a refusal freezes the seller's money, and the wallet names it beside the money it freezes", async ({
  page,
  context,
}) => {
  const handle = uniqueHandle("frozen");
  const token = await apiSession(`${handle}@example.test`);
  await claimHandle(token, handle);
  await context.addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);

  // A $65 hour, bought at the floor, escrow off — so the win settles now and the seller is
  // credited. That credit is the money everything below is about.
  await putListing(handle, { blockMinutes: 60, floorMinor: 6500 }, token);
  const buyer = uniqueHandle("frz-buyer");
  const won = await accountBid(handle, {
    as: buyer,
    amountMinor: 6500,
    idempotencyKey: key("frozen"),
  });
  expect(won.outcome).toBe("won");
  const slotId = String(won.slot_id);

  // ── The control, first ────────────────────────────────────────────────────
  //
  // Before any refusal the panel must NOT mention a freeze. Without this, the assertions after the
  // dispute would also pass against a wallet that showed a frozen line unconditionally.
  await gotoDashboard(page, "wallet");
  const panel = page.locator("[data-dash-wallet]");
  const earned = (await panel.locator("[data-wallet-earned]").textContent()) ?? "";
  expect(earned).not.toBe("$0.00");
  await expect(panel.locator("[data-wallet-frozen]")).toHaveCount(0);
  await expect(panel.locator("[data-wallet-reconciliation]")).toContainText("splits in two");

  // ── The refusal ───────────────────────────────────────────────────────────
  //
  // The window opens when the slot ENDS (D76 consequence 1) and the API enforces both ends, so the
  // sale is aged into the past rather than waited out. Two timestamps move; no money does.
  await sql(
    "UPDATE p_auction.slot SET start_at = now() - interval '90 minutes', end_at = now() - interval '30 minutes' WHERE id = $1",
    [slotId],
  );
  const buyerToken = await buyerSessionFor(buyer, handle);
  const refusal = await fetch(`${API}/v1/slots/${encodeURIComponent(slotId)}/dispute`, {
    method: "POST",
    headers: { "content-type": "application/json", "x-ever-now-session": buyerToken },
    body: JSON.stringify({ buyer: "", note: "the time was not given" }),
  });
  expect(refusal.status).toBe(200);
  expect((await refusal.json()).outcome).toBe("disputed");

  // ── What the seller now reads ─────────────────────────────────────────────
  await gotoDashboard(page, "wallet");
  const frozen = panel.locator("[data-wallet-frozen]");
  await expect(frozen).toBeVisible();
  // The SAME money the panel says was earned — not a figure of its own.
  await expect(frozen).toContainText(earned);
  // And no date, because nobody can put one on a dispute. `guardText`'s sentence must not appear
  // on this line: it would promise a payable moment that depends on a decision nobody has taken.
  await expect(frozen).not.toContainText("becomes payable");
  await expect(frozen).toContainText("not payable until that is decided");

  // The reconciliation names the freeze rather than claiming the balance splits in two while
  // three figures are on screen.
  const reconciliation = panel.locator("[data-wallet-reconciliation]");
  await expect(reconciliation).toContainText("is frozen while a buyer's refusal is open");
  await expect(reconciliation).not.toContainText("splits in two");

  // And the API agrees with the panel, field for field.
  const wallet = await (
    await fetch(`${API}/v1/my/wallet`, { headers: { "x-ever-now-session": token } })
  ).json();
  expect(wallet.frozen_slots).toBe(1);
  expect(wallet.frozen_minor).toBeGreaterThan(0);
  expect(wallet.frozen_minor).toBe(wallet.earned_minor);
  // The freeze is not payable, whatever the payout guard says.
  expect(wallet.available_minor).toBe(0);
  // 🛑 And the ledger did NOT move: a refusal freezes, it does not take (D76 is the auto-refund,
  // and it is ruled and not in force). A wallet that showed a freeze by reducing `earned` would
  // pass every assertion above and be describing a refund that never happened.
  expect(wallet.earned_minor).toBeGreaterThan(0);
  expect(wallet.balance_minor).toBe(wallet.earned_minor);
});

test("the claim form states the charge, and it is the charge the API takes", async ({
  page,
  context,
}) => {
  const handle = uniqueHandle("claimfee");
  const token = await apiSession(`${handle}@example.test`);
  await claimHandle(token, handle);
  await context.addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);

  await gotoDashboard(page, "tags");
  const panel = page.locator("[data-dash-tags]");

  // A sentence that is false against the route this form posts to.
  await expect(panel).not.toContainText("You pay the full amount you enter, now");
  await expect(panel).toContainText("The amount you enter is your rank");

  // Nothing typed yet: the line promises a figure rather than inventing one.
  await expect(panel.locator("[data-claim-charge]")).toHaveCount(0);
  await expect(panel.locator("[data-claim-charge-idle]")).toBeVisible();

  // The amount box is whichever lane this deployment renders; both feed the same total.
  const amount = panel.locator("#claim-amount, #claim-amount-checkout").first();
  await amount.fill("8.00");

  const charge = panel.locator("[data-claim-charge]");
  await expect(charge).toBeVisible();
  const shownMinor = await panel.locator("[data-claim-charged]").getAttribute("data-minor");
  const shownText = (await charge.textContent()) ?? "";
  expect(shownText).toContain("your card is charged");

  // ── The half that matters: is the shown number the one that leaves the account? ──
  const claimed = await (
    await fetch(`${API}/v1/tags/${uniqueHandle("cf-tag")}/claims`, {
      method: "POST",
      headers: { "content-type": "application/json", "x-ever-now-session": token },
      body: JSON.stringify({
        seller: "",
        amount_minor: 800,
        currency: "USD",
        market: "human",
        locale: "",
        idempotency_key: key("claimfee"),
      }),
    })
  ).json();
  expect(claimed.outcome).toBe("claimed");
  expect(claimed.amount_minor).toBe(800);
  // Exact, never an inequality: a lower bound would pass while the page quietly under-stated the
  // charge, which is the whole defect.
  expect(Number(shownMinor)).toBe(claimed.charged_minor);
  // And the payload carries all three numbers, so nothing downstream has to subtract two of them.
  expect(claimed.buyer_fee_minor).toBe(claimed.charged_minor - claimed.amount_minor);
});

test("the auction form quotes the total before the click, and it survives typing", async ({
  page,
}) => {
  const handle = uniqueHandle("quote");
  const token = await apiSession(`${handle}@example.test`);
  await claimHandle(token, handle);
  await putListing(handle, { blockMinutes: 60, floorMinor: 6500 }, token);

  // One bid opens the round, which is what puts this seller on the AUCTION lane — the lane that
  // showed a buyer no number at all until after they had committed.
  await accountBid(handle, {
    as: uniqueHandle("q-buyer"),
    amountMinor: 6500,
    idempotencyKey: key("quote-open"),
  });

  await page.goto(`${E2E_WEB}/@${handle}`);
  const preview = page.locator("[data-charge-preview]");
  await expect(preview).toBeVisible();
  await expect(preview).toContainText("You'll be charged");

  // The first paint is the SERVER's figure, and it must equal what the market payload says the
  // minimum next bid costs — asserted before any script has had a chance to touch it.
  const market = await (
    await fetch(`${API}/v1/sellers/${encodeURIComponent(handle)}/market`)
  ).json();
  expect(market.mode).toBe("auction");
  const shownAtRest = await preview.locator("[data-charged]").getAttribute("data-minor");
  expect(Number(shownAtRest)).toBe(market.charged_at_minimum_minor);

  // Now type a different amount, and check the shown total against what a real bid of that amount
  // is answered with: typing has to change the shown total, not only the input.
  const typedMinor = market.minimum_next_bid_minor + 1_500;
  const typedMajor = (typedMinor / 100).toFixed(2);
  const box = page.locator(".bid-amount");
  await box.fill("");
  await box.type(typedMajor);
  await expect
    .poll(async () => preview.locator("[data-charged]").getAttribute("data-minor"))
    .not.toBe(shownAtRest);
  const shownAfterTyping = await preview.locator("[data-charged]").getAttribute("data-minor");

  const placed = await accountBid(handle, {
    as: uniqueHandle("q-typist"),
    amountMinor: typedMinor,
    idempotencyKey: key("quote-typed"),
  });
  expect(placed.outcome).toBe("leading");
  expect(Number(shownAfterTyping)).toBe(placed.charged_minor);
});

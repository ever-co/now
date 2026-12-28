// SPDX-License-Identifier: Apache-2.0
/**
 * The wallet panel (D2/D3/D50): what a seller has earned, where it is, and why it is not in their
 * bank yet.
 *
 * The money here is made the only way it can be — a real listing, a real buy, the real settle that
 * credits `seller:{handle}` in the ledger. Nothing is seeded: a wallet asserted over a hand-written
 * ledger row would prove the renderer works and say nothing about whether selling time pays.
 *
 * Two rulings are held as assertions rather than as prose somebody could quietly reword:
 *
 *  - **D3/D50** — at tier 0 the earnings are HELD, not available, and the hold names its hours and
 *    attaches to the settlement batch. Held and available are asserted as a PAIR, each the other's
 *    control: zeros everywhere fails the first, "it's all spendable" fails the second.
 *  - **D2** — the withdraw control cannot pay anybody today, and says so. The absence assertion
 *    (no ENABLED withdraw button) carries its own control: the same locator finds exactly one
 *    disabled button first, so the zero is about the button's STATE, not about a name that matches
 *    nothing on the page.
 */

import { expect, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import {
  accountBid,
  apiSession,
  claimHandle,
  gotoDashboard,
  putListing,
  uniqueHandle,
} from "./helpers";

test("a completed sale lands in the wallet — earned is real, and at tier 0 it is held, not available", async ({
  page,
  context,
}) => {
  const handle = uniqueHandle("wallet");
  const token = await apiSession(`${handle}@example.test`);
  await claimHandle(token, handle);
  await context.addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);

  // A $60 hour, bought at the floor. Escrow is off, so the win settles now and the settle is what
  // credits the seller's ledger account — the one thing the wallet reads.
  await putListing(handle, { blockMinutes: 60, floorMinor: 6000 }, token);
  const won = await accountBid(handle, {
    as: uniqueHandle("wallet-buyer"),
    amountMinor: 6000,
    idempotencyKey: uniqueHandle("wallet-key"),
  });
  expect(won.outcome).toBe("won");

  await gotoDashboard(page, "wallet");
  const panel = page.locator("[data-dash-wallet]");
  await expect(panel).toBeVisible();

  // Earned is money, and it is not zero. Deliberately not pinned to an exact figure: the seller's
  // net is the bid minus the seller fee, and that RATE is policy the money path owns — hardcoding
  // it here would make a fee change fail as a wallet bug.
  const earned = (await panel.locator("[data-wallet-earned]").textContent()) ?? "";
  expect(earned).toMatch(/^\$\d[\d,]*\.\d{2}$/);
  expect(earned).not.toBe("$0.00");

  // The pair. A new seller is tier 0, so the whole balance sits inside the guard: HELD carries the
  // earned amount, AVAILABLE is nothing.
  await expect(panel.locator("[data-wallet-held]")).toContainText(earned);
  await expect(panel.locator("[data-wallet-available]")).toHaveText("$0.00");

  // The held line names the wait in hours, and names what the wait is measured against (D50) —
  // the batch, never the slot. The seller is told the reason, not just the number.
  const heldText = (await panel.locator("[data-wallet-held]").textContent()) ?? "";
  expect(heldText).toMatch(/becomes payable \d+ hours? after it settles/);
  await expect(panel).toContainText("rather than to any one slot");
  await expect(panel).toContainText("6-minute block would be absurd");
});

test("the withdraw control is honest: present, dead, and says why", async ({ page, context }) => {
  // No sale needed — the wallet exists as soon as a seller does, and an empty one is exactly where
  // a "Withdraw" button is most tempting to misread.
  const handle = uniqueHandle("wallet-dry");
  const token = await apiSession(`${handle}@example.test`);
  await claimHandle(token, handle);
  await context.addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);

  await gotoDashboard(page, "wallet");
  const panel = page.locator("[data-dash-wallet]");
  const withdraw = panel.locator("[data-wallet-withdraw]");
  await expect(withdraw).toBeVisible();
  await expect(withdraw).toBeDisabled();
  // The label must name the REAL blocker — withdrawing on demand is not built. "Needs KYC" would
  // be false for a seller already on a verified rung, and would imply that finishing KYC releases
  // money today (D2).
  await expect(withdraw).toContainText("not built yet");
  await expect(withdraw).not.toContainText("needs Stripe Express KYC");

  // The absence with its control: the role lookup below is proven to resolve — exactly one button
  // answers to "withdraw" — before its enabled-count of zero is allowed to mean anything.
  await expect(panel.getByRole("button", { name: /withdraw/i })).toHaveCount(1);
  await expect(panel.getByRole("button", { name: /withdraw/i, disabled: false })).toHaveCount(0);

  // …and the reason is on the page, in both halves it needs.
  //
  // Neither half says "payout rail is not built yet": the rail creates the receiving account and
  // `transfers::run_transfer` dispatches a settled sale. What a transfer needs from the seller is
  // a receiving position on file — without one it comes back `no receiving position on file` —
  // and asserting the rail absent would hold the product to an untrue claim about the reader's
  // own money.
  //
  // What must be said, and is asserted: withdrawing ON DEMAND is not built (the button above),
  // and there is no Ever Now-held pot behind any of it (D2).
  await expect(panel).toContainText("Withdrawing on demand is not built yet");
  await expect(panel).toContainText("Ever Now holds no money on your behalf");

  // And the door to payouts is reachable from the one page a seller looks at when they are
  // wondering where their money is. A wallet that explains the rule and offers no way to act
  // on it is the defect this link closes.
  const toPayouts = panel.locator("[data-wallet-payouts]");
  await expect(toPayouts).toBeVisible();
  await expect(toPayouts).toHaveAttribute("href", "/dashboard/payouts");

  // The ladder says where this seller stands and what the next rung asks for (D3)…
  const next = panel.locator("[data-wallet-next]");
  await expect(next).toContainText("New seller");
  await expect(next).toContainText("ID verified");

  // …and tier 2's short-block exclusion is stated as the rate-limit and cost fact it is, never as
  // a judgement about the seller (D50).
  await expect(panel.locator("[data-wallet-ladder]")).toContainText("rate limits");
  await expect(panel).toContainText("not a judgement about you");
});

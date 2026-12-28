// SPDX-License-Identifier: Apache-2.0
/**
 * Matrix row 48 — D3's payout ladder, read as the only thing a seller cares about: when does this
 * money become mine to draw?
 *
 * # What a rung actually buys
 *
 * The ladder is three rungs and one number each — a guard in hours, `wallet::store::guard_hours`:
 * 72 for a new seller, 24 once an identity check has been passed, and **no guard at all** for a
 * proven one. Everything else about the ladder is copy. So the assertions here are the money: what
 * is held, what is available, and whether the sentence beside the figure names the wait the guard
 * actually enforces.
 *
 * # Why the tier is written with SQL, and why that is honest here
 *
 * There is no seller-facing writer, by design: *"Nothing a seller can do reaches this — tier 1 is
 * the outcome of a Stripe Identity check and tier 2 the outcome of a history assessment, which is
 * what makes the ladder mean anything"* (`wallet/src/store.rs`). The one writer is a STAFF route,
 * `POST /v1/staff/accounts/{id}/payout-tier`, and the whole staff router is mounted only on a
 * deployment that can verify a second factor — this stack has no TOTP key, so every staff path is
 * a 404 here, deliberately.
 *
 * That leaves the documented SQL escape hatch (`helpers.ts`: facts a test cannot reach through the
 * product surface), used for exactly one column. Everything the assertions read is real: a real
 * listing, a real purchase, the real settle that credits `seller:{handle}`, and the real wallet
 * read that both the panel and `GET /v1/my/wallet` are built from.
 *
 * # What this spec does NOT claim
 *
 * The row also names public tier badges and payout idempotency. Neither exists yet: the
 * ladder renders inside the seller's own wallet and nowhere public, and this posture has no payout
 * rail at all (`GET /v1/my/payouts` answers 503 rather than guessing — `wallet.spec.ts` holds the
 * page's half of that honesty). Asserting their absence would freeze two features out; asserting
 * their presence would be red. They are named here because they are still owed.
 *
 * D92 is the other half that cannot be observed from here: *nothing pays ahead of the buyer's right
 * to refuse, at any tier* — the transfer's due date is re-based to the refusal window's close, and
 * a guard of zero does not jump that queue. `crates/checkout/src/transfers.rs` owns it and no
 * surface in this posture renders it.
 */

import { expect, type Page, test } from "@playwright/test";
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
 * Puts a seller on a rung of D3's ladder.
 *
 * `set_tier`'s own shape, including the cumulative stamps — the rungs are cumulative (tier 2 is
 * tier 1 plus a clean history), so a row that carried `tier = 2` with no `id_verified_at` would be
 * a state the writer cannot produce and the test would be asserting about a fiction.
 */
async function putOnRung(handle: string, tier: 0 | 1 | 2): Promise<void> {
  await sql(
    // Every use of `$2` is cast: without them Postgres deduces one type from the smallint column
    // and another from the `>=` comparisons and refuses the statement outright.
    `INSERT INTO p_wallet.seller (handle, tier, id_verified_at, proven_at, updated_at)
     VALUES ($1, $2::smallint,
             CASE WHEN $2::smallint >= 1 THEN now() END,
             CASE WHEN $2::smallint >= 2 THEN now() END,
             now())
     ON CONFLICT (handle) DO UPDATE SET
       tier = EXCLUDED.tier,
       id_verified_at = EXCLUDED.id_verified_at,
       proven_at = EXCLUDED.proven_at,
       updated_at = now()`,
    [handle, tier],
  );
}

/** A seller with one real, settled sale behind them — the money every assertion below is about. */
async function sellerWithASale(bid: number): Promise<{ handle: string; token: string }> {
  const handle = uniqueHandle("tier");
  const token = await apiSession(`${handle}@example.test`);
  await claimHandle(token, handle);
  await putListing(handle, { blockMinutes: 60, floorMinor: bid }, token);
  const won = await accountBid(handle, {
    as: "tier-buyer",
    amountMinor: bid,
    idempotencyKey: uniqueHandle("tier-key"),
  });
  expect(won.outcome).toBe("won");
  return { handle, token };
}

/** `GET /v1/my/wallet` as the seller — the same read the panel renders. */
async function walletOf(token: string): Promise<Record<string, number>> {
  const response = await fetch(`${API}/v1/my/wallet`, { headers: { "x-ever-now-session": token } });
  expect(response.status).toBe(200);
  return (await response.json()) as Record<string, number>;
}

async function openWallet(page: Page): Promise<void> {
  await gotoDashboard(page, "wallet");
  await expect(page.locator("[data-dash-wallet]")).toBeVisible();
}

test("the rung decides the wait, and the panel names the one that is actually enforced", async ({
  page,
  context,
}) => {
  const { handle, token } = await sellerWithASale(6_000);
  await context.addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);
  const panel = page.locator("[data-dash-wallet]");

  // ── Rung 0, where every seller starts ─────────────────────────────────────
  await openWallet(page);
  const earned = (await panel.locator("[data-wallet-earned]").textContent()) ?? "";
  expect(earned).toBe("$54.00"); // $60 less the 10 % seller fee — exact, not "some money"
  await expect(panel.locator("[data-wallet-held]")).toContainText(earned);
  await expect(panel.locator("[data-wallet-held]")).toContainText(
    "becomes payable 72 hours after it settles",
  );
  await expect(panel.locator("[data-wallet-available]")).toHaveText("$0.00");
  expect(await walletOf(token)).toMatchObject({ tier: 0, guard_hours: 72, available_minor: 0 });

  // The rung a seller is ON is said in words, not only in colour, and it is the first one.
  await expect(panel.locator('[data-wallet-tier="0"]')).toHaveAttribute("aria-current", "step");
  await expect(panel.locator('[data-wallet-tier="0"]')).toContainText("You are here");
  await expect(panel.locator("[data-wallet-next]")).toContainText("You are on New seller");

  // ── Rung 1 ────────────────────────────────────────────────────────────────
  //
  // The money does not move — this credit is minutes old and 24 hours is still ahead of it — but
  // the WAIT the seller is promised does, from 72 hours to 24. That promise is the whole of what
  // an identity check buys, and it is what a panel reading a hard-coded 72 would get wrong.
  await putOnRung(handle, 1);
  await openWallet(page);
  await expect(panel.locator("[data-wallet-held]")).toContainText(
    "becomes payable 24 hours after it settles",
  );
  await expect(panel.locator("[data-wallet-held]")).not.toContainText("72 hours");
  await expect(panel.locator("[data-wallet-available]")).toHaveText("$0.00");
  expect(await walletOf(token)).toMatchObject({ tier: 1, guard_hours: 24 });

  // The marker moved with it: exactly one rung is current, and it is the second.
  await expect(panel.locator('[data-wallet-tier="1"]')).toHaveAttribute("aria-current", "step");
  await expect(panel.locator("[aria-current='step']")).toHaveCount(1);
  await expect(panel.locator("[data-wallet-next]")).toContainText("You are on ID verified");
});

test("a promotion frees money that is already in the book, without a new sale", async ({
  page,
  context,
}) => {
  // The strongest form of the ladder's claim: nothing about this money changes except the rung the
  // seller stands on, and the same credit goes from held to payable. The before/after pair is each
  // other's control — a wallet that reported everything available would fail the first half, and
  // one that reported everything held would fail the second.
  const { handle, token } = await sellerWithASale(8_000);
  await context.addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);
  const panel = page.locator("[data-dash-wallet]");

  await openWallet(page);
  await expect(panel.locator("[data-wallet-earned]")).toHaveText("$72.00"); // $80 less 10 %
  await expect(panel.locator("[data-wallet-held]")).toContainText("$72.00");
  await expect(panel.locator("[data-wallet-available]")).toHaveText("$0.00");
  const before = await walletOf(token);
  expect(before).toMatchObject({
    tier: 0,
    guard_hours: 72,
    earned_minor: 7_200,
    held_minor: 7_200,
    available_minor: 0,
    paid_out_minor: 0,
  });

  await putOnRung(handle, 2);
  await openWallet(page);

  // The same $72.00, on the other side of the panel. Exact on both lines: an assertion that
  // available was merely "more than zero" would pass while a rounding bug paid the seller a cent.
  await expect(panel.locator("[data-wallet-available]")).toHaveText("$72.00");
  await expect(panel.locator("[data-wallet-held]")).toContainText("$0.00");
  // Zero is a sentence of its own here, never "0 hours": a seller on the top rung is not waiting a
  // duration of nothing, they are not waiting.
  await expect(panel.locator("[data-wallet-held]")).toContainText(
    "transfers at win, with no guard to wait out",
  );
  await expect(panel.locator("[data-wallet-held]")).not.toContainText("becomes payable");

  const after = await walletOf(token);
  expect(after).toMatchObject({
    tier: 2,
    guard_hours: 0,
    earned_minor: 7_200,
    held_minor: 0,
    available_minor: 7_200,
    paid_out_minor: 0,
  });
  // Nothing was earned or paid by the promotion — a rung moves a boundary, not money. `earned` is
  // a fact about sales and a payout would not reduce it either.
  expect(after.earned_minor).toBe(before.earned_minor);
  expect(after.balance_minor).toBe(before.balance_minor);

  // Top of the ladder, said as a terminus rather than as a next step that does not exist.
  await expect(panel.locator('[data-wallet-tier="2"]')).toHaveAttribute("aria-current", "step");
  await expect(panel.locator("[data-wallet-next]")).toContainText("the top rung");
  await expect(panel.locator("[data-wallet-next]")).not.toContainText("Next up is");

  // …and none of it means money can leave today. The rung moved; the rail still does not exist,
  // and the control that would move it is dead and says why (D2).
  await expect(panel.locator("[data-wallet-withdraw]")).toBeDisabled();
  await expect(panel.locator("[data-wallet-withdraw]")).toContainText("not built yet");
});

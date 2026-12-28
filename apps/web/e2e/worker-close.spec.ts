// SPDX-License-Identifier: Apache-2.0
/**
 * US3 — the worker settles a due auction, end to end: the close job runs, the winner's slot is
 * committed, `time.slot_won` reaches an open page live (as a refresh NOTICE — never an
 * auto-reload, which would eat a bid mid-typing), and the refreshed page shows the next round
 * at the ratcheted floor (D9).
 *
 * The auction's clock is rewound by SQL — the round's scheduled_close and the close job's
 * run_at — because waiting the real hour is not a test. Everything downstream of the rewind is
 * the real machinery: worker claim, engine decision, ledger settle, outbox, SSE, page.
 */

import { expect, test } from "@playwright/test";
import { accountBid, bidderAccountId, putListing, sql, uniqueHandle } from "./helpers";

test("worker close: slot_won arrives live; refresh shows the ratcheted floor", async ({ page }) => {
  const handle = uniqueHandle("e2e-close");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6000 });
  const opener = await accountBid(handle, {
    as: "opener",
    amountMinor: 6000,
    idempotencyKey: `${handle}-open`,
  });
  expect(opener.outcome).toBe("won");
  const sniper = await accountBid(handle, {
    as: "sniper",
    amountMinor: 7000,
    idempotencyKey: `${handle}-lead`,
  });
  expect(sniper.outcome).toBe("leading");

  // The buy-now above published its OWN time.slot_won, and the notice text cannot tell the two
  // sales apart. Under suite load the dispatcher lags: connect first and that old event arrives
  // AFTER the page starts listening, satisfies the notice assertion pre-close, and the DB read
  // races the worker (the flake this wait ended). So: let the dispatcher finish with history
  // BEFORE the page connects — a fresh EventSource never receives already-dispatched events.
  await expect
    .poll(
      async () => {
        const rows = await sql<{ n: string }>(
          `SELECT COUNT(*)::text AS n FROM ever_now_outbox
            WHERE topic = $1 AND event_type = 'time.slot_won' AND dispatched_at IS NOT NULL`,
          [`seller/${handle}`],
        );
        return Number(rows[0]?.n ?? 0);
      },
      { timeout: 15_000 },
    )
    .toBeGreaterThanOrEqual(1);

  await page.goto(`/@${handle}`);
  await expect(page.locator("[data-market]")).toHaveAttribute("data-mode", "auction");
  await expect(page.locator("[data-leader]")).toHaveAttribute("data-minor", "7000");
  // The stream must be LISTENING before the clock rewinds: under a busy suite the worker can
  // close within a second of the rewind, and an event published before the EventSource
  // connected is an event this page never hears — the flake this line ended.
  await expect(page.locator("[data-market]")).toHaveAttribute("data-live-connected", "", {
    timeout: 15_000,
  });

  // Rewind: the round is now past due, and its close job is due NOW. Scoped to this seller so
  // parallel tests' future-dated jobs stay untouched.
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

  // The worker (500 ms poll) settles; the event crosses outbox → dispatcher → SSE → page. The
  // page's design is a notice with a button: no automatic reload.
  const notice = page.locator(".refresh-notice");
  await expect(notice).toContainText("This slot was just sold", { timeout: 15_000 });

  // The settle really happened before we refresh: won slot recorded for the leader.
  const slots = await sql<{ buyer: string; amount_minor: string }>(
    "SELECT buyer, amount_minor FROM p_auction.slot WHERE seller = $1 ORDER BY created_at",
    [handle],
  );
  expect(slots).toHaveLength(2); // the buy-now slot, then the settled auction's slot
  // The auction's own slot — the second one — gets named before either column is read off it. The
  // length check above does fail when the close job never settled, but it fails by counting:
  // "expected length 2, received 1" does not say WHICH of the two sales is missing, and the two
  // assertions below would then read their columns off an index into nothing. Naming the row here
  // is what makes an unsettled auction arrive as that sentence, and it is what lets the winner and
  // the price underneath speak about a row that is actually there.
  const wonSlot = slots[1];
  expect(
    wonSlot,
    `the close job left no second p_auction.slot row for ${handle}: the auction never settled, so the winning ACCOUNT and the $70 clearing price below have nothing to testify about`,
  ).toBeDefined();
  // `expect` has already thrown by the time this runs; the throw keeps a missing settlement a
  // failure carrying the same sentence rather than a row the lines below would have to pretend
  // about.
  if (!wonSlot) throw new Error(`no settled auction slot for ${handle} after the close job ran`);
  // The ACCOUNT the winning bid booked to. The session decides the bidder and the server ignores
  // the free-text field, so comparing against "sniper" would be asserting on a value the product
  // discards.
  expect(wonSlot.buyer).toBe(await bidderAccountId("sniper", handle));
  expect(Number(wonSlot.amount_minor)).toBe(7000);

  // The buyer chooses when to refresh; clicking the notice reloads into the NEXT round.
  await notice.click();
  await expect(page.locator("[data-market]")).toHaveAttribute("data-mode", "auction");
  await expect(page.locator("[data-leader]")).toHaveText("No bids yet");
  // The ratchet (D9): the new auction's floor is the winning bid, and with no leader yet the
  // minimum next bid IS that floor.
  await expect(page.locator("[data-min-bid]")).toHaveAttribute("data-minor", "7000");
  await expect(page.locator("[data-min-bid]")).toHaveText("$70.00");

  // And the closed round is settled in the book, not merely gone from the page.
  const rounds = await sql<{ status: string }>(
    "SELECT status FROM p_auction.round WHERE seller = $1 ORDER BY opened_at",
    [handle],
  );
  expect(rounds.map((r) => r.status)).toEqual(["settled", "open"]);
});

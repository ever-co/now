// SPDX-License-Identifier: Apache-2.0
/**
 * Matrix row 40 — the refusal window has two edges, and both of them are money.
 *
 * # Why the edges are the interesting part
 *
 * A buyer's right to say *"the time was not given"* freezes a seller's payout. For a long time the
 * gate took `now` and never read it against the slot, which meant the window was disclosed to the
 * buyer at checkout and enforced nowhere: time that had not happened yet could be refused, and it
 * could be refused for as long as the silence-release job had not run. Combined, that is a buyer
 * freezing a seller's money on demand, indefinitely — the abuse D78's counter-pressure exists to
 * answer.
 *
 * So this spec walks one sale across both edges and asserts the same answer twice at each: what the
 * API does, and what the buyer's own page offers. A gate rendered where the API would refuse is a
 * dead end a buyer will find at the worst possible moment; a gate withheld while the right is live
 * is the right itself, quietly deleted.
 *
 * # The window in force, and the ruling that is not built
 *
 * `engine::release_window` is **2 hours under an eight-hour block, 24 hours at or above it** — D79
 * as implemented, and what `refusal_closes_at` states to every surface. 🛑 **D98 rules a different
 * formula** — `min(24 h, 2 × block)` — which agrees below eight hours and disagrees above it (an
 * eight-hour block is 16 hours under D98 and 24 here). This spec asserts the behaviour that
 * SHIPS, deliberately, and names the divergence rather than encoding a rule the product does not
 * have: the D98 formula is absent, and this is the spec that will go red the day somebody
 * builds it, which is the correct way round.
 *
 * # What it does not cover
 *
 * The escrow lane's confirm-releases-early path is `dashboard.spec.ts`'s ("the buyer's release
 * gate"), and the seller-side money freeze is `money-truth.spec.ts`'s.
 *
 * Buyer cancellation before a slot starts — D74 §2.10's *"free before slot start, none after"* —
 * exists, and the three tests at the foot of this file hold it: the control while the block is
 * still ahead, the refusal once it has started, and the settle-at-sale lane that cannot support one.
 */

import { expect, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import {
  API,
  accountBid,
  apiSession,
  claimHandle,
  gotoDashboard,
  mailTo,
  putListing,
  sql,
  uniqueHandle,
} from "./helpers";

/** Answer the gate as the buyer who holds it. Returns the status and the server's own words. */
async function refuse(token: string, slotId: string): Promise<{ status: number; body: string }> {
  const response = await fetch(`${API}/v1/slots/${encodeURIComponent(slotId)}/dispute`, {
    method: "POST",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({ buyer: "", note: "the time was not given" }),
  });
  return { status: response.status, body: await response.text() };
}

/** Move a sold slot's window. The only fact this spec fakes; everything else is the product. */
async function ageSlot(slotId: string, startsIn: string, endsIn: string): Promise<void> {
  await sql(
    `UPDATE p_auction.slot SET start_at = now() + $2::interval, end_at = now() + $3::interval
      WHERE id = $1`,
    [slotId, startsIn, endsIn],
  );
}

/** A seller with one sale, and the buyer who made it. */
async function aSale(blockMinutes: number) {
  const handle = uniqueHandle("gate");
  const sellerToken = await apiSession(`${handle}@example.test`);
  await claimHandle(sellerToken, handle);
  await putListing(handle, { blockMinutes, floorMinor: 6_000 }, sellerToken);
  const buyerIdentity = `gate-buyer-${handle}`;
  const won = await accountBid(handle, {
    as: "gate-buyer",
    amountMinor: 6_000,
    idempotencyKey: uniqueHandle("gate-key"),
  });
  expect(won.outcome).toBe("won");
  // `accountBid` scopes its identity by handle; the same string mints a session for the same
  // account, which is the one the gate will accept.
  const buyerToken = await apiSession(`gate-buyer-${handle}@e2e.test`);
  return { handle, slotId: String(won.slot_id), buyerToken, buyerIdentity };
}

test("time that has not happened cannot be refused — and the same slot can be, once it has", async ({
  page,
  context,
}) => {
  const sale = await aSale(60);
  await context.addCookies([{ name: "ever_now_session", value: sale.buyerToken, url: E2E_WEB }]);

  // ── The near edge ─────────────────────────────────────────────────────────
  //
  // The slot is running: it started five minutes ago and has fifty-five to go.
  await ageSlot(sale.slotId, "-5 minutes", "55 minutes");

  const early = await refuse(sale.buyerToken, sale.slotId);
  expect(early.status).toBe(409);
  // The refusal says WHY and names the moment the right opens, so a buyer who tried too soon knows
  // when to come back. A bare 409 would read as a broken button.
  expect(early.body).toContain("the slot has not ended yet");
  expect(early.body).toContain("cannot be refused");

  // …and the page does not offer what the API would refuse.
  await gotoDashboard(page, "purchases");
  const row = page.locator(`[data-purchase="${sale.slotId}"]`);
  await expect(row).toBeVisible();
  await expect(row.locator("[data-booking-state]")).toHaveAttribute(
    "data-booking-state",
    "running",
  );
  await expect(row.locator("[data-gate]")).toHaveCount(0);
  // Nothing moved: the refusal that was refused left the sale exactly as it was.
  const stillOpen = await sql<{ release_state: string }>(
    "SELECT release_state FROM p_auction.slot WHERE id = $1",
    [sale.slotId],
  );
  const unmovedSale = stillOpen[0];
  expect(
    unmovedSale,
    "the sold slot is not in p_auction.slot at all after the refusal was refused — a row that is gone cannot say the sale was left alone, and the release_state below would be reading nothing",
  ).toBeDefined();
  if (!unmovedSale) throw new Error(`no slot row for the refused sale ${sale.slotId}`);
  expect(unmovedSale.release_state).toBe("none");

  // ── The same slot, inside the window ──────────────────────────────────────
  //
  // This is the control for everything above: the refusal was refused because of WHEN it was made,
  // not because the buyer, the slot or the credential were wrong. Nothing changes but the clock.
  await ageSlot(sale.slotId, "-90 minutes", "-30 minutes");

  await gotoDashboard(page, "purchases");
  const gate = row.locator("[data-gate]");
  await expect(gate).toHaveAttribute("data-gate", "open");
  await expect(gate).toContainText(`Did ${sale.handle} give you the time you bought?`);

  const inWindow = await refuse(sale.buyerToken, sale.slotId);
  expect(inWindow.status).toBe(200);
  expect(JSON.parse(inWindow.body).outcome).toBe("disputed");

  // The buyer's own row now says what they did, in words that promise nothing the code cannot do:
  // the seller is not paid while this is open, and the refund is a separate step nobody has built.
  await gotoDashboard(page, "purchases");
  await expect(row.locator("[data-booking-state]")).toHaveText("Refused");
  await expect(row.locator("[data-purchase-detail]")).toContainText(
    "The seller is not paid while this is open",
  );

  // And it can be answered exactly once. A second refusal is refused BY STATE rather than by the
  // clock — the message must not blame the window, which is still open.
  const again = await refuse(sale.buyerToken, sale.slotId);
  expect(again.status).toBe(409);
  expect(again.body).toContain("already been answered");
});

test("once the window closes the answer is no — with a live one beside it as the control", async ({
  page,
  context,
}) => {
  // TWO sales, one buyer, one seller, read on ONE page. The expired row must offer no control and
  // the live row must offer one, in the same render — so a missing gate cannot be explained away
  // by a panel that failed to draw its gates at all.
  const expired = await aSale(60);
  const buyerToken = expired.buyerToken;

  // The buy-now above opened the next round. Winning that round is how the same buyer comes to
  // hold a second slot from the same seller — through the auction, settled by the worker, exactly
  // as a real second purchase would be.
  await accountBid(expired.handle, {
    as: "gate-buyer",
    amountMinor: 9_000,
    idempotencyKey: uniqueHandle("gate-key2"),
  });
  await sql(
    `UPDATE p_auction.round SET scheduled_close = now() - interval '1 second'
      WHERE seller = $1 AND status = 'open'`,
    [expired.handle],
  );
  await sql(
    `UPDATE ever_now_job SET run_at = now()
      WHERE kind = 'auction.close' AND payload->>'seller' = $1 AND completed_at IS NULL`,
    [expired.handle],
  );
  await expect
    .poll(
      async () =>
        (
          await sql<{ id: string }>("SELECT id FROM p_auction.slot WHERE seller = $1", [
            expired.handle,
          ])
        ).length,
      { timeout: 20_000 },
    )
    .toBe(2);
  const slots = await sql<{ id: string }>(
    "SELECT id FROM p_auction.slot WHERE seller = $1 ORDER BY created_at",
    [expired.handle],
  );
  // The poll above waited for the worker to settle the second round, so the second row in creation
  // order IS that sale. If it is not here, the control further down would be a gate this buyer
  // never held — a missing gate on the expired row would then prove nothing at all.
  const liveSlot = slots[1];
  expect(
    liveSlot,
    "the second sale polled for above is not in p_auction.slot, so this test has no live-window control to read the expired row against",
  ).toBeDefined();
  if (!liveSlot) throw new Error(`only ${slots.length} slot(s) for ${expired.handle}, expected 2`);
  const liveSlotId = liveSlot.id;
  expect(liveSlotId).not.toBe(expired.slotId);

  await context.addCookies([{ name: "ever_now_session", value: buyerToken, url: E2E_WEB }]);

  // Past the far edge: a 60-minute block carries a 2-hour window, so a slot that ended three hours
  // ago is shut.
  await ageSlot(expired.slotId, "-4 hours", "-3 hours");

  const late = await refuse(buyerToken, expired.slotId);
  expect(late.status).toBe(409);
  expect(late.body).toContain("the window to tell us the time was not given closed at");

  await gotoDashboard(page, "purchases");
  const row = page.locator(`[data-purchase="${expired.slotId}"]`);
  await expect(row).toBeVisible();
  await expect(row.locator("[data-booking-state]")).toHaveText("Sale stands");
  await expect(row.locator("[data-gate]")).toHaveCount(0);
  // The sentence names the moment the right ended rather than leaving a buyer to wonder whether it
  // ever existed — a state that must read differently from "not started yet".
  await expect(row.locator("[data-purchase-detail]")).toContainText("closed");
  await expect(row.locator("[data-purchase-detail]")).toContainText("the seller is paid");

  // The control, on the same page and in the same render: a sale of this buyer's that is still
  // inside its window DOES carry the gate.
  await ageSlot(liveSlotId, "-90 minutes", "-30 minutes");
  await gotoDashboard(page, "purchases");
  await expect(page.locator("[data-gate]")).toHaveCount(1);
  expect(await sql("SELECT 1 FROM p_auction.slot WHERE id = $1", [expired.slotId])).toHaveLength(1);
});

test("the window a buyer is promised is the block's own, and the page and the API state one instant", async ({
  page,
  context,
}) => {
  // The window is not a constant: 2 hours under an eight-hour block, 24 at or above it. The API
  // computes it (`my.rs::refusal_closes_at`) precisely so no page re-derives a ruled number, and
  // this checks that the number the page prints IS the one the API stated, on both sides of the
  // threshold.
  const short = await aSale(60);
  const long = await aSale(24 * 60);

  for (const [sale, hours] of [
    [short, 2],
    [long, 24],
  ] as const) {
    // Rendered as RFC3339 in UTC by the database itself. Two earlier shapes were wrong in ways
    // worth remembering: a bare `::text` carries Postgres' own zone offset, so stitching a "Z"
    // onto it produces `NaN`; and `extract(epoch)` is a double, which loses the last millisecond
    // and fails by exactly 1 ms against the API's microsecond stamp.
    const window = await sql<{ closes_at: string }>(
      `SELECT to_char((end_at + make_interval(hours => $2)) AT TIME ZONE 'UTC',
                     'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS closes_at
         FROM p_auction.slot WHERE id = $1`,
      [sale.slotId, hours],
    );
    expect(window).toHaveLength(1);
    const closes = window[0];
    expect(
      closes,
      `the database returned no close instant for slot ${sale.slotId}, so the API's stamp below would be compared against nothing and the ${hours}-hour window would go unchecked`,
    ).toBeDefined();
    if (!closes) throw new Error(`no slot row to compute the window from for ${sale.slotId}`);

    const overview = await (
      await fetch(`${API}/v1/my/overview`, { headers: { "x-ever-now-session": sale.buyerToken } })
    ).json();
    const purchase = (overview.purchases as { id: string; refusal_closes_at: string }[]).find(
      (row) => row.id === sale.slotId,
    );
    if (!purchase) throw new Error(`the buyer's overview does not carry slot ${sale.slotId}`);
    // Exact instants, to the millisecond. Not "within a minute": the window's close is the moment
    // a seller's money stops being freezable, and a test that tolerated drift would tolerate the
    // one direction that matters.
    expect(Date.parse(purchase.refusal_closes_at)).toBe(Date.parse(closes.closes_at));
  }

  // And the page prints the API's instant, to the minute, in the sentence beside the control.
  await context.addCookies([{ name: "ever_now_session", value: long.buyerToken, url: E2E_WEB }]);
  await ageSlot(long.slotId, "-25 hours", "-1 hour");
  await gotoDashboard(page, "purchases");
  const overview = await (
    await fetch(`${API}/v1/my/overview`, { headers: { "x-ever-now-session": long.buyerToken } })
  ).json();
  const purchase = (overview.purchases as { id: string; refusal_closes_at: string }[]).find(
    (row) => row.id === long.slotId,
  );
  if (!purchase) throw new Error("the buyer's overview lost the long slot");
  const stamp = `${purchase.refusal_closes_at.slice(0, 10)} ${purchase.refusal_closes_at.slice(11, 16)} UTC`;
  const gate = page.locator(`[data-purchase="${long.slotId}"] [data-gate]`);
  await expect(gate).toHaveAttribute("data-gate", "open");
  await expect(gate).toContainText(`You have until ${stamp} to tell us`);
});

/** A sale on the ESCROW lane — the one where the settle is deferred, and the only one that cancels. */
async function anEscrowSale(blockMinutes: number) {
  const handle = uniqueHandle("canc");
  const sellerToken = await apiSession(`${handle}@example.test`);
  await claimHandle(sellerToken, handle);
  await putListing(handle, { blockMinutes, floorMinor: 6_000, escrow: true }, sellerToken);
  const won = await accountBid(handle, {
    as: "canc-buyer",
    amountMinor: 6_000,
    idempotencyKey: uniqueHandle("canc-key"),
  });
  expect(won.outcome).toBe("won");
  const buyerToken = await apiSession(`canc-buyer-${handle}@e2e.test`);
  return { handle, slotId: String(won.slot_id), buyerToken };
}

/** POST the cancellation the way the control does — no body at all. */
async function cancelSale(
  token: string,
  slotId: string,
): Promise<{ status: number; body: string }> {
  const response = await fetch(`${API}/v1/slots/${encodeURIComponent(slotId)}/cancel`, {
    method: "POST",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: "{}",
  });
  return { status: response.status, body: await response.text() };
}

/**
 * D74 §2.10 through a real browser: the buyer sees the control while the block is ahead, presses
 * it, and the booking is called off.
 *
 * Buyer cancellation before a slot starts exists: there is a route and a control, and these
 * tests assert both.
 */
test("a buyer calls off a block before it starts, and the control is gone once it has", async ({
  page,
  context,
}) => {
  const sale = await anEscrowSale(60);
  await context.addCookies([{ name: "ever_now_session", value: sale.buyerToken, url: E2E_WEB }]);

  // The block is half an hour away — inside the window the ruling is about.
  await ageSlot(sale.slotId, "30 minutes", "90 minutes");

  await gotoDashboard(page, "purchases");
  const row = page.locator(`[data-purchase="${sale.slotId}"]`);
  await expect(row).toBeVisible();

  const control = row.locator("[data-purchase-cancel]");
  await expect(
    control,
    "a block that has not started must offer its free cancellation",
  ).toBeVisible();
  // The promise is on the control's own line, because the reason somebody hesitates here is not
  // knowing whether calling off a booking costs them.
  await expect(control).toContainText("Free until the block starts");

  await control.getByRole("button", { name: /cancel this booking/i }).click();

  // The row comes back answered. `refunded` is the gate the cancellation moves it to — the same
  // state an upheld refusal reaches, because the buyer's money came back either way.
  await expect
    .poll(
      async () => {
        const rows = await sql<{ release_state: string }>(
          "SELECT release_state FROM p_auction.slot WHERE id = $1",
          [sale.slotId],
        );
        return rows[0]?.release_state ?? "";
      },
      { message: "the cancellation must move the gate" },
    )
    .toBe("refunded");

  // …and the control is not offered twice.
  await gotoDashboard(page, "purchases");
  await expect(page.locator(`[data-purchase="${sale.slotId}"] [data-purchase-cancel]`)).toHaveCount(
    0,
  );

  // Both sides are told by mail: the seller was keeping the hour for somebody.
  const toBuyer = `You cancelled your time with ${sale.handle}`;
  expect((await mailTo(`canc-buyer-${sale.handle}@e2e.test`, toBuyer)).join(" | ")).toContain(
    toBuyer,
  );
  const toSeller = "Your sold slot is cancelled";
  expect((await mailTo(`${sale.handle}@example.test`, toSeller)).join(" | ")).toContain(toSeller);
});

/**
 * The far edge, and the control that must not be offered past it.
 *
 * The API is the authority — it reads the database's clock after locking the row (spec 015
 * FR-007) — and the page must agree, or a buyer presses a button that answers 409.
 */
test("a block that has started offers no cancellation, and the API refuses one anyway", async ({
  page,
  context,
}) => {
  const sale = await anEscrowSale(60);
  await context.addCookies([{ name: "ever_now_session", value: sale.buyerToken, url: E2E_WEB }]);

  // The control first: while it is ahead, both the page and the API say yes. Without this the
  // refusals below could be about the fixture rather than about the boundary.
  await ageSlot(sale.slotId, "30 minutes", "90 minutes");
  await gotoDashboard(page, "purchases");
  await expect(
    page.locator(`[data-purchase="${sale.slotId}"] [data-purchase-cancel]`),
    "the control must be offered while the block is ahead, or this test proves nothing",
  ).toBeVisible();

  // Now it is running: started five minutes ago.
  await ageSlot(sale.slotId, "-5 minutes", "55 minutes");

  const refused = await cancelSale(sale.buyerToken, sale.slotId);
  expect(refused.status).toBe(409);
  expect(refused.body).toContain("started");
  // It names the exit that DOES exist, so a buyer whose seller no-shows is not told only what
  // they cannot do.
  expect(refused.body).toContain("refuse");

  // And the page does not offer what the API would refuse.
  await gotoDashboard(page, "purchases");
  await expect(page.locator(`[data-purchase="${sale.slotId}"] [data-purchase-cancel]`)).toHaveCount(
    0,
  );
});

/**
 * The settle-at-sale lane refuses, and the control is never offered on it.
 *
 * That lane credits the seller the moment the sale is made, so cancelling would have to reverse
 * the credit as well as refund the buyer — a mechanism that is not built. Refusing is the honest
 * outcome; offering a control that refuses would only move where the buyer hears it.
 */
test("a sale that already paid its seller offers no cancellation", async ({ page, context }) => {
  const handle = uniqueHandle("cancp");
  const sellerToken = await apiSession(`${handle}@example.test`);
  await claimHandle(sellerToken, handle);
  // escrow omitted — the ordinary lane, which settles at the sale.
  await putListing(handle, { blockMinutes: 60, floorMinor: 6_000 }, sellerToken);
  const won = await accountBid(handle, {
    as: "cancp-buyer",
    amountMinor: 6_000,
    idempotencyKey: uniqueHandle("cancp-key"),
  });
  expect(won.outcome).toBe("won");
  const slotId = String(won.slot_id);
  const buyerToken = await apiSession(`cancp-buyer-${handle}@e2e.test`);
  await context.addCookies([{ name: "ever_now_session", value: buyerToken, url: E2E_WEB }]);

  await ageSlot(slotId, "30 minutes", "90 minutes");

  const refused = await cancelSale(buyerToken, slotId);
  expect(refused.status).toBe(409);
  expect(
    refused.body,
    "the refusal must name the missing mechanism rather than being vague",
  ).toContain("that reversal is not built");

  await gotoDashboard(page, "purchases");
  await expect(page.locator(`[data-purchase="${slotId}"]`)).toBeVisible();
  await expect(page.locator(`[data-purchase="${slotId}"] [data-purchase-cancel]`)).toHaveCount(0);
});

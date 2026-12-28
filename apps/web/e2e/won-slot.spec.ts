// SPDX-License-Identifier: Apache-2.0
/**
 * Matrix row 22 — what a won slot IS, from the moment it is bought to the moment nobody can
 * refuse it any more, read from BOTH sides of the trade.
 *
 * # The failure this row is about
 *
 * A buyer who has paid for an hour of somebody's time must not read `scheduled · none` — two
 * database tokens joined by a dot, one of which is a constant with a state's name and the other of
 * which says "none" on the ordinary sale. Neither says the thing the reader came for: what happens
 * next, and by when. `src/dashboard/lifecycle.ts` now computes a phase and a deadline from the same
 * stored fields, and this spec is what stops it from silently reverting to a single sentence that
 * fits every state.
 *
 * So the assertions here are deliberately about the WORDS a person reads, not the tokens under
 * them. The stored `status` and `release_state` ride along as `data-` attributes and are asserted
 * too — but as the second half of a pair, never alone, because a row that carries the right tokens
 * and prints the wrong sentence is exactly the defect to catch.
 *
 * # One clock, moved; everything else real
 *
 * A slot cannot be waited through — a booked hour becomes a running one an hour later, and an
 * ended one an hour after that. So the slot's window is moved by SQL and the page is re-read, the
 * same escape hatch `money-truth.spec.ts` uses for the refusal window. Nothing else is faked: the
 * sale is a real purchase through the real page, the settlement is the worker's own pass, and the
 * contact exchange is the one the seller would actually receive.
 *
 * # The two windows that are not the same window
 *
 * D86 records this as a naming constraint and it is worth restating where a test could confuse
 * them: the **refusal window** (D79) is the buyer's right to say the time was not given, and it
 * runs for 2 hours after a 60-minute block ends. The **contact exchange** (D25/D86) is when the
 * seller learns who bought from them, and it happens when the payment settles — before the slot
 * has even started. A spec that asserted one and named the other would pass for a while and then
 * mislead whoever read it next.
 */

import { expect, type Page, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import {
  apiSession,
  claimHandle,
  getMarket,
  gotoDashboard,
  putListing,
  signInBrowser,
  sql,
  uniqueHandle,
} from "./helpers";

/** Move the slot's window so the page reads it in a given phase. Nothing else moves. */
async function moveSlotWindow(slotId: string, startsIn: string, endsIn: string): Promise<void> {
  await sql(
    `UPDATE p_auction.slot SET start_at = now() + $2::interval, end_at = now() + $3::interval
      WHERE id = $1`,
    [slotId, startsIn, endsIn],
  );
}

/** The one sale/purchase row on a panel, with its state chip and its sentence. */
async function readRow(page: Page, view: "sales" | "purchases", slotId: string) {
  await gotoDashboard(page, view);
  const row = page.locator(
    view === "sales" ? `[data-sale="${slotId}"]` : `[data-purchase="${slotId}"]`,
  );
  await expect(row).toBeVisible();
  return {
    row,
    chip: row.locator("[data-booking-state]"),
    detail: row.locator(view === "sales" ? "[data-sale-detail]" : "[data-purchase-detail]"),
  };
}

test("a won slot walks Booked → Happening now → the buyer's window → Stands, and each side is told its own half", async ({
  browser,
}) => {
  const handle = uniqueHandle("won");
  const sellerToken = await apiSession(`${handle}@example.test`);
  await claimHandle(sellerToken, handle);
  // An hour of lead, so the slot is genuinely in the FUTURE when it is bought. With the default
  // zero lead it would already be running by the time the dashboard rendered, and "Booked" — the
  // state a buyer sees for most of a booking's life — would never be observed at all. The lead
  // cannot exceed the block (a database check enforces it), so 60 on a 60-minute listing is the
  // largest honest one.
  await putListing(handle, { blockMinutes: 60, floorMinor: 6_000, leadMinutes: 60 }, sellerToken);

  const buyerContext = await browser.newContext();
  const sellerContext = await browser.newContext();
  try {
    await signInBrowser(buyerContext, `won-buyer-${handle}`);
    await sellerContext.addCookies([
      { name: "ever_now_session", value: sellerToken, url: E2E_WEB },
    ]);
    const buyer = await buyerContext.newPage();
    const seller = await sellerContext.newPage();

    // The purchase, through the page a buyer actually uses.
    await buyer.goto(`/@${handle}`);
    await expect(buyer.locator("[data-market]")).toHaveAttribute("data-mode", "buy_now");
    await buyer.locator("[data-bid-submit]").click();
    await expect(buyer.locator("[data-bid-status]")).toContainText("You won this slot");

    const slots = await sql<{ id: string }>(
      "SELECT id FROM p_auction.slot WHERE seller = $1 ORDER BY created_at",
      [handle],
    );
    expect(slots).toHaveLength(1);
    // The length above is about how MANY rows came back; this names the row itself before its id is
    // read out. Every phase below is a locator built from that id, so an empty read would not fail
    // here — it would fail four assertions later as "the row is not visible", which reads like a
    // dashboard that broke rather than a purchase that never wrote a slot.
    const soldSlot = slots[0];
    expect(
      soldSlot,
      "the buy-now reported a win but p_auction.slot has no row for this seller — the whole walk below would be looking up a slot id that was never written",
    ).toBeDefined();
    if (!soldSlot) throw new Error(`no slot row for the won purchase on ${handle}`);
    const slotId = soldSlot.id;

    // ── Booked ────────────────────────────────────────────────────────────────
    //
    // Both sides say "Booked", and both sentences name the START — but only the seller's mentions
    // the payout waiting, and only the buyer's says the time is theirs and paid for. One shared
    // component, two readings; a regression that collapsed them into one sentence would pass a
    // test that only checked the chip.
    {
      const b = await readRow(buyer, "purchases", slotId);
      await expect(b.chip).toHaveAttribute("data-booking-state", "booked");
      await expect(b.chip).toHaveText("Booked");
      await expect(b.detail).toContainText("This time is yours and it is paid for");
      await expect(b.detail).toContainText("It starts");

      const s = await readRow(seller, "sales", slotId);
      await expect(s.chip).toHaveAttribute("data-booking-state", "booked");
      await expect(s.detail).toContainText("Sold. It starts");
      await expect(s.detail).toContainText("the payout waits for that window to close");
      // The stored tokens are still on the row for a machine to read — the panel stopped PRINTING
      // them at a person, it did not stop carrying them.
      await expect(s.chip).toHaveAttribute("data-slot-status", "scheduled");
      await expect(s.chip).toHaveAttribute("data-release-state", "none");

      // The buyer's refusal control is NOT on the page yet, and the row above is its control: the
      // row rendered, the chip read "Booked", and there is no gate box on it. Without that pair a
      // zero here would also be satisfied by a dashboard that failed to render at all.
      await expect(buyer.locator(`[data-purchase="${slotId}"] [data-gate]`)).toHaveCount(0);
    }

    // ── Happening now ─────────────────────────────────────────────────────────
    await moveSlotWindow(slotId, "-5 minutes", "55 minutes");
    {
      const b = await readRow(buyer, "purchases", slotId);
      await expect(b.chip).toHaveAttribute("data-booking-state", "running");
      await expect(b.chip).toHaveText("Happening now");
      await expect(b.detail).toContainText("This slot is running");

      const s = await readRow(seller, "sales", slotId);
      await expect(s.chip).toHaveAttribute("data-booking-state", "running");
      await expect(s.detail).toContainText("This slot is running");
      // Still nothing to answer: the right to refuse opens when the slot ENDS, and offering it
      // mid-slot is the misreading D79 names.
      await expect(buyer.locator(`[data-purchase="${slotId}"] [data-gate]`)).toHaveCount(0);
    }

    // ── Ended, inside the buyer's window ──────────────────────────────────────
    //
    // The window is 2 hours after a 60-minute block (D79/D98: min(24 h, 2 × block)), so a slot
    // that ended 30 minutes ago is squarely inside it.
    await moveSlotWindow(slotId, "-90 minutes", "-30 minutes");
    {
      const b = await readRow(buyer, "purchases", slotId);
      await expect(b.chip).toHaveAttribute("data-booking-state", "refusable");
      await expect(b.chip).toHaveText("Waiting on you");
      await expect(b.detail).toContainText("The slot has ended and the answer is yours to give");
      // Now the gate is there, and it asks the server's question — never "were you satisfied?"
      const gate = buyer.locator(`[data-purchase="${slotId}"] [data-gate]`);
      await expect(gate).toHaveAttribute("data-gate", "open");
      await expect(gate).toContainText(`Did ${handle} give you the time you bought?`);
      await expect(gate).toContainText("After that the sale stands and the seller is paid");

      // The seller reads the same fact from the other end: not "waiting on you", but waiting on
      // the buyer, with the payout held behind it.
      const s = await readRow(seller, "sales", slotId);
      await expect(s.chip).toHaveAttribute("data-booking-state", "refusable");
      await expect(s.chip).toHaveText("With the buyer");
      await expect(s.detail).toContainText("the buyer can still tell us the time was not given");
      await expect(s.detail).toContainText("The payout waits for that");
    }

    // ── Ended, window closed ──────────────────────────────────────────────────
    await moveSlotWindow(slotId, "-4 hours", "-3 hours");
    {
      const b = await readRow(buyer, "purchases", slotId);
      await expect(b.chip).toHaveAttribute("data-booking-state", "stands");
      await expect(b.chip).toHaveText("Sale stands");
      await expect(b.detail).toContainText("closed");
      await expect(b.detail).toContainText("The sale stands and the seller is paid");
      // The control disappears with the right it bounded — and the row is again its own control:
      // it is visible, its chip says "Sale stands", and only then does the absent gate mean the
      // window closed rather than that the page broke.
      await expect(buyer.locator(`[data-purchase="${slotId}"] [data-gate]`)).toHaveCount(0);

      const s = await readRow(seller, "sales", slotId);
      await expect(s.chip).toHaveAttribute("data-booking-state", "stands");
      await expect(s.chip).toHaveText("Stands");
      await expect(s.detail).toContainText("without a refusal");
    }
  } finally {
    await buyerContext.close();
    await sellerContext.close();
  }
});

test("settlement hands the seller their buyer's address — on the seller's own row, and nowhere else", async ({
  browser,
}) => {
  const handle = uniqueHandle("contact");
  const sellerToken = await apiSession(`${handle}@example.test`);
  await claimHandle(sellerToken, handle);
  await putListing(handle, { blockMinutes: 60, floorMinor: 6_000, leadMinutes: 60 }, sellerToken);

  const buyerIdentity = `contact-buyer-${handle}`;
  // The address the buyer's account was minted with — `sessionFor` logs in as `{identity}@e2e.test`
  // — which is the exact string D86 says the seller is entitled to see once the payment settles.
  const buyerEmail = `${buyerIdentity}@e2e.test`;

  const buyerContext = await browser.newContext();
  const sellerContext = await browser.newContext();
  try {
    await signInBrowser(buyerContext, buyerIdentity);
    await sellerContext.addCookies([
      { name: "ever_now_session", value: sellerToken, url: E2E_WEB },
    ]);
    const buyer = await buyerContext.newPage();
    const seller = await sellerContext.newPage();

    await buyer.goto(`/@${handle}`);
    await buyer.locator("[data-bid-submit]").click();
    await expect(buyer.locator("[data-bid-status]")).toContainText("You won this slot");
    const sold = await sql<{ id: string }>("SELECT id FROM p_auction.slot WHERE seller = $1", [
      handle,
    ]);
    // Named and proven present before the id is taken off it: the poll below waits 20 seconds for a
    // locator built from this id, and an id read off a missing row would spend that whole timeout
    // finding nothing — an empty purchase reported as a settlement pass that never stamped.
    const soldSlot = sold[0];
    expect(
      soldSlot,
      "the buy-now reported a win but p_auction.slot has no row for this seller — the contact exchange below would then be polling a sale that does not exist",
    ).toBeDefined();
    if (!soldSlot) throw new Error(`no slot row for the settled purchase on ${handle}`);
    const slotId = soldSlot.id;

    // The worker's settlement pass is what stamps the exchange, so this waits for the product
    // rather than for a clock: poll the seller's own panel until the address is on it.
    const contact = seller.locator(`[data-sale="${slotId}"] [data-buyer-contact]`);
    await expect
      .poll(
        async () => {
          await gotoDashboard(seller, "sales");
          return contact.count();
        },
        { timeout: 20_000 },
      )
      .toBe(1);
    await expect(contact).toContainText(buyerEmail);
    // The pending sentence and the address are the two halves of one switch: exactly one is on the
    // row. Asserting the absence alone would pass on a row that rendered neither.
    await expect(seller.locator(`[data-sale="${slotId}"] [data-buyer-pending]`)).toHaveCount(0);

    // And the relay opens at the same moment, on the same stored fact — the channel the settlement
    // mail tells both sides to use.
    await expect(seller.locator(`[data-relay="${slotId}"]`)).toBeVisible();

    // ── Where the address must NOT be ─────────────────────────────────────────
    //
    // D86 keeps the buyer's identity off the pages that do not need it. Each absence below is
    // paired with proof that the page it is absent FROM actually rendered and is about this sale.
    await gotoDashboard(buyer, "purchases");
    await expect(buyer.locator(`[data-purchase="${slotId}"]`)).toBeVisible();
    expect(await buyer.locator("[data-dash-purchases]").textContent()).not.toContain(buyerEmail);

    await seller.goto(`/@${handle}`);
    // The control: this really is the seller's public page, and it is serving a market.
    await expect(seller.locator("[data-market]")).toBeVisible();
    expect(await seller.locator("body").textContent()).not.toContain(buyerEmail);
  } finally {
    await buyerContext.close();
    await sellerContext.close();
  }
});

test("the won slot keeps the price it was sold at while the next auction opens above it", async ({
  page,
  context,
}) => {
  // D9's ratchet, read as the two facts a seller and a buyer each care about: what this sale was
  // worth, and what the next one starts at. They are different numbers about the same listing and
  // a page that reused one for the other would look right on the first sale and wrong on every
  // one after it.
  const handle = uniqueHandle("ratchet");
  const sellerToken = await apiSession(`${handle}@example.test`);
  await claimHandle(sellerToken, handle);
  await putListing(handle, { blockMinutes: 60, floorMinor: 6_000, leadMinutes: 60 }, sellerToken);

  await signInBrowser(context, `ratchet-buyer-${handle}`);
  await page.goto(`/@${handle}`);
  await page.locator("[data-bid-submit]").click();
  await expect(page.locator("[data-bid-status]")).toContainText("You won this slot");

  // The sale price is what the buyer bid, exactly — not the charge, which carries their fee.
  const sold = await sql<{ amount_minor: string; charged_minor: string }>(
    "SELECT amount_minor::text, charged_minor::text FROM p_auction.slot WHERE seller = $1",
    [handle],
  );
  // `Number(undefined)` is `NaN`, which fails both comparisons below — but it fails them as "the
  // sale was worth NaN", which sends the reader looking for a money bug in the ratchet. The row is
  // named and proven present first so an absent sale says so in its own words.
  const soldSlot = sold[0];
  expect(
    soldSlot,
    "the buy-now reported a win but p_auction.slot has no row for this seller — neither the sale price nor the charge below is being read off this sale",
  ).toBeDefined();
  if (!soldSlot) throw new Error(`no slot row for the ratcheted sale on ${handle}`);
  expect(Number(soldSlot.amount_minor)).toBe(6_000);
  expect(Number(soldSlot.charged_minor)).toBe(6_300);

  // And the market that opened behind it starts at the sale price, with no leader yet.
  const market = await getMarket(handle);
  expect(market.mode).toBe("auction");
  expect(market.floor_minor).toBe(6_000);
  expect(market.leader_amount_minor).toBeNull();

  await page.reload();
  await expect(page.locator("[data-market]")).toHaveAttribute("data-mode", "auction");
  await expect(page.locator("[data-min-bid]")).toHaveAttribute("data-minor", "6000");
  // The seller's own row still shows what THIS slot sold for, unmoved by the auction above it.
  await gotoDashboard(page, "purchases");
  await expect(page.locator(`[data-purchase] .dash-amount`).first()).toHaveText("$60.00");
});

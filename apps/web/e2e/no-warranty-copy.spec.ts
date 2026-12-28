// SPDX-License-Identifier: Apache-2.0
/**
 * Matrix row 75 — D35's no-warranty disclosure: the sentence that has to be in front of a buyer
 * every time they are about to spend, and the shorter one that is on the page whether they are
 * buying or not.
 *
 * # Two disclosures, two jobs, and the reason they are not one
 *
 * **§C, the one-liner**, sits directly under the rate — *"Ever Now doesn't vet sellers or guarantee
 * their work."* — because the rate is what a reader turns into a quality signal. A high price on
 * Ever Now means somebody was willing to pay it; it does not mean the person is good. It is on the
 * page in every mode, including the modes where nothing can be bought.
 *
 * **§B, the full warning**, sits above the control that takes the money. The ruling is *"shown
 * every time, not once"* — every time meaning every purchase, above whichever button commits. It
 * names the real duration and the real seller, because a disclosure that says "this seller" reads
 * like boilerplate and gets scrolled past.
 *
 * So the two are asserted differently and that difference is the point: §C is asserted PRESENT on a
 * page with no purchase control at all, and §B is asserted present on every lane that has one and
 * absent from the lane that does not. A test that only looked at a sellable page would pass while
 * the always-visible half had quietly become conditional.
 *
 * # What this cannot reach, and why the row still is not done
 *
 * The row names five surfaces. Two are here. The `/guarantee` page does not exist, the
 * first-purchase email does not carry the sentence, and the MCP response is not asserted anywhere —
 * so the "one sourced constant across five surfaces" gate the row really wants cannot be built yet.
 * In **element** mode §B is authored by the API (`checkout/src/disclosures.rs::no_quality_warranty`)
 * and deliberately NOT rendered by the page — two identical paragraphs two hundred pixels apart
 * read as a bug — and that lane needs a real rail, so `e2e/checkout/element-bid.spec.ts` owns it.
 */

import { expect, type Page, test } from "@playwright/test";
import { accountBid, apiSession, claimHandle, putListing, sql, uniqueHandle } from "./helpers";

/** D35 §C, verbatim. */
const ONE_LINER = "Ever Now doesn't vet sellers or guarantee their work.";

/** The clauses §B must carry, each a promise a buyer acts on. */
const WARNING_CLAUSES = [
  "not a\n        result",
  "Ever Now doesn't vet sellers or guarantee the quality of their work",
  "If they don't\n        show up, you get your money back",
  "if you're disappointed, that's between you and them",
  "Only buy time from people you've checked out",
];

/** The whitespace a browser collapses, collapsed — so a clause can be written as it reads. */
function flat(text: string): string {
  return text.replace(/\s+/g, " ").trim();
}

async function textOf(page: Page, selector: string): Promise<string> {
  return flat((await page.locator(selector).textContent()) ?? "");
}

test("every purchase control has the full warning above it, on both lanes", async ({ page }) => {
  const handle = uniqueHandle("warn");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6_000 });

  // ── The buy-now lane ──────────────────────────────────────────────────────
  await page.goto(`/@${handle}`);
  await expect(page.locator("[data-market]")).toHaveAttribute("data-mode", "buy_now");

  const warning = page.locator("[data-bid-quality]");
  await expect(warning).toBeVisible();
  const said = await textOf(page, "[data-bid-quality]");
  for (const clause of WARNING_CLAUSES) {
    expect(said, `§B must say "${flat(clause)}"`).toContain(flat(clause));
  }
  // Named, never boilerplate: the real block and the real seller are in the sentence.
  expect(said).toContain(`You're buying 1 hour of ${handle}'s time`);

  // ABOVE the button, in document order. Below it, it is a footnote to a decision already made.
  const warningPrecedesButton = await page.evaluate(() => {
    const note = document.querySelector("[data-bid-quality]");
    const button = document.querySelector("[data-bid-submit]");
    if (!note || !button) return false;
    return Boolean(note.compareDocumentPosition(button) & Node.DOCUMENT_POSITION_FOLLOWING);
  });
  expect(warningPrecedesButton).toBe(true);

  // ── The auction lane ──────────────────────────────────────────────────────
  //
  // A second button, a different renderer branch, and the same ruling: every purchase, not every
  // page. A suite that only ever loaded an idle seller would miss a lane that had lost it.
  await accountBid(handle, {
    as: "opener",
    amountMinor: 6_000,
    idempotencyKey: `${handle}-open`,
  });
  await page.reload();
  await expect(page.locator("[data-market]")).toHaveAttribute("data-mode", "auction");
  await expect(page.locator("[data-bid-submit]")).toBeVisible();
  const auctionSaid = await textOf(page, "[data-bid-quality]");
  for (const clause of WARNING_CLAUSES) {
    expect(auctionSaid, `the auction lane's §B must say "${flat(clause)}"`).toContain(flat(clause));
  }
  // One sentence, two lanes: identical except for the duration and the handle it names, which are
  // the only two things the copy is allowed to vary.
  expect(auctionSaid).toBe(said);
});

test("the one-liner is under the rate even where nothing can be bought", async ({ page }) => {
  // A paused seller (D43): a real page, a real rate, and no purchase control at all. §C belongs to
  // the RATE and must survive here; §B belongs to the purchase and must not appear, because there
  // is no purchase to warn about.
  const handle = uniqueHandle("warn-off");
  const token = await apiSession(`${handle}@example.test`);
  await claimHandle(token, handle);
  await putListing(handle, { blockMinutes: 60, floorMinor: 6_000 }, token);
  // No API route sets this flag; `helpers.ts` documents the SQL escape hatch for exactly it.
  await sql("UPDATE p_auction.listing SET paused = true WHERE seller = $1", [handle]);

  await page.goto(`/@${handle}`);
  // The control, before either assertion: this is a working page about this seller.
  await expect(page.locator("[data-market]")).toBeVisible();
  await expect(page.locator("[data-profile-name], .market-handle").first()).toBeVisible();

  const oneLiner = page.locator("[data-quality-note]");
  await expect(oneLiner).toBeVisible();
  expect(await textOf(page, "[data-quality-note]")).toContain(ONE_LINER);
  // It carries the door to the longer answer rather than ending the subject.
  await expect(oneLiner.locator("a")).toHaveAttribute("href", "/docs/how-it-works#paid-after-work");

  // No purchase control, and therefore no §B. Both counts asserted, so the zero is about this
  // seller's state rather than about a selector that matches nothing anywhere.
  await expect(page.locator("[data-bid-submit]")).toHaveCount(0);
  await expect(page.locator("[data-bid-quality]")).toHaveCount(0);
});

test("CONTROL: a sellable page carries both disclosures, so neither zero above was vacuous", async ({
  page,
}) => {
  // The pair the two tests above are split across, on one page: §C under the rate AND §B above the
  // button. Without it, "the paused page has no §B" would be equally satisfied by a build in which
  // §B had been deleted everywhere.
  const handle = uniqueHandle("warn-both");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6_000 });
  await page.goto(`/@${handle}`);

  await expect(page.locator("[data-quality-note]")).toHaveCount(1);
  await expect(page.locator("[data-bid-quality]")).toHaveCount(1);
  await expect(page.locator("[data-bid-submit]")).toHaveCount(1);
  expect(await textOf(page, "[data-quality-note]")).toContain(ONE_LINER);

  // Both are fine print (less bold, smaller, and moved toward the
  // bottom): the words are the ruling's and unchanged, only their volume moved. §B stays above
  // the button (asserted in the first test); §C is the Buy block's last line, under the button.
  await expect(page.locator("[data-quality-note]")).toHaveClass(/\bfineprint\b/);
  await expect(page.locator("[data-bid-quality]")).toHaveClass(/\bfineprint\b/);
  const oneLinerFollowsButton = await page.evaluate(() => {
    const button = document.querySelector("[data-bid-submit]");
    const note = document.querySelector("[data-quality-note]");
    if (!button || !note) return false;
    return Boolean(button.compareDocumentPosition(note) & Node.DOCUMENT_POSITION_FOLLOWING);
  });
  expect(oneLinerFollowsButton).toBe(true);
  // Smaller than the price it sits under, which is the whole of "less bold".
  const sizes = await page.evaluate(() => {
    const size = (selector: string) => {
      const node = document.querySelector(selector);
      return node ? Number.parseFloat(getComputedStyle(node).fontSize) : 0;
    };
    return { note: size("[data-quality-note]"), price: size("[data-floor]") };
  });
  expect(sizes.note).toBeGreaterThan(0);
  expect(sizes.note).toBeLessThan(sizes.price);
});

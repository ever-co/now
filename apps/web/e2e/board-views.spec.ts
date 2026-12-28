// SPDX-License-Identifier: Apache-2.0
/**
 * The board's THREE views, and the two markers a row carries — in a real browser, on real rows.
 *
 * The API-level suite (`crates/api/tests/board_views.rs`) proves the payload. What it cannot prove
 * is the half these gaps were actually about: whether a reader can GET to the other orderings, and
 * whether what the rows say beside a seller's name is legible. Without the controls below the answer to the
 * first is no — the tag board's API had served `?sort=` since the claims lane landed and no page
 * in the product linked to it, so D56's *"should be possible to switch view to sort by … hours
 * sold or by $ earned"* was true of an endpoint and false of the market.
 *
 * The four things pinned here, each with the control that stops it passing by accident:
 *
 *  1. The ordering control exists on `/` and on `/tag/{slug}`, and following it reorders the rows.
 *  2. The `#` stays the PAID rank on the reordered views (D48) — asserted as "not 1, 2, 3", which
 *     is exactly what a renumbered column would show.
 *  3. A paused seller keeps their row and wears D43 rule 4's own indicator.
 *  4. A seller's row states how many distinct buyers their time went to (D10) — and the number is
 *     buyers, not sales.
 *
 * Since the shared row (`src/board/rows.tsx`) the rank is a badge whose tooltip
 * — "Paid $50 for rank on … today · claimed … · ranked since …" — is part of its text, so a rank is
 * read from `[data-rank]`, the one node that holds `#N` and nothing else (the live patcher's
 * contract), never from `.rank`'s whole text. The pause and the buyer count are icons now, with
 * their words in `title` / the accessible name rather than printed on the row.
 */
import { expect, test } from "@playwright/test";

import { API, postClaim, putListing, sql, uniqueHandle } from "./helpers";

/**
 * A tag nobody else is claiming on, so the board under test is one this spec built.
 *
 * The suite shares a database with a seeded corpus and with every other spec, and a board is a
 * shared population — asserting on ordering means asserting on WHICH rows come first, which is
 * only meaningful over rows this test owns.
 */
function uniqueTag(): string {
  return uniqueHandle("views").replace(/[^a-z0-9-]/g, "");
}

/**
 * One SOLD, SETTLED hour to a named buyer — the fact both board totals and D10 count.
 *
 * Written the way `record_sale` writes an immediate sale: `'scheduled'` with
 * `release_state = 'none'` and a `settled_at` stamp. Writing `status = 'done'` alone
 * would be a row the product cannot produce — no production writer sets that status — so
 * the board's query counts it as nothing. `status` stays; it simply decides nothing.
 */
async function deliveredHour(seller: string, buyer: string): Promise<void> {
  await sql(
    `INSERT INTO p_auction.slot
       (id, seller, buyer, amount_minor, currency, start_at, end_at, status, release_state, settled_at)
     VALUES ($1, $2, $3, 9000, 'USD', now() - interval '2 hours', now() - interval '1 hour',
             'done', 'none', now() - interval '1 hour')`,
    [`slot-${Math.random().toString(36).slice(2)}-${Date.now().toString(36)}`, seller, buyer],
  );
}

test("a tag board can be re-ordered, and the # stays the rank that was paid for", async ({
  page,
}) => {
  const tag = uniqueTag();
  const rich = uniqueHandle("paidmost");
  const poor = uniqueHandle("paidleast");
  await putListing(rich);
  await putListing(poor);
  // The two signals point OPPOSITE ways on purpose: the seller who paid most has delivered
  // nothing, the seller who paid least has delivered three hours. An ordering that quietly did
  // nothing would still put them in paid order, and the test would pass.
  await postClaim({ seller: rich, tag, amountMinor: 5_000 });
  await postClaim({ seller: poor, tag, amountMinor: 500 });
  for (const buyer of ["one", "two", "three"]) {
    await deliveredHour(poor, `${poor}-buyer-${buyer}`);
  }

  // The control first: the default view is paid rank (D48), highest first.
  await page.goto(`/tag/${tag}`);
  const handles = () =>
    page
      .locator(".board-row")
      .evaluateAll((rows) => rows.map((row) => row.getAttribute("data-handle")));
  // `[data-rank]`, not `.rank`: the badge also carries its tooltip's sentence as text.
  const ranks = () =>
    page
      .locator(".board-row [data-rank]")
      .evaluateAll((cells) => cells.map((cell) => (cell.textContent ?? "").trim()));
  expect(await handles()).toEqual([rich, poor]);
  expect(await ranks()).toEqual(["#1", "#2"]);

  // The control is three links, not a script — so following one is ordinary navigation.
  const ordering = page.getByRole("navigation", { name: "Choose an ordering" });
  await expect(ordering).toBeVisible();
  await ordering.getByRole("link", { name: "Time sold" }).click();
  await page.waitForURL(/sort=hours/);

  // The rows reorder…
  expect(await handles()).toEqual([poor, rich]);
  // …and the rank column does NOT. A column the API renumbered by whatever ordering it had just
  // applied would read #1, #2 — printing a position nobody bought on the board whose whole
  // disclosure is that positions are bought.
  expect(await ranks()).toEqual(["#2", "#1"]);

  // And the page says so, rather than leaving a reader to work out why the list starts at #2.
  await expect(page.locator(".board-basis").filter({ hasText: "still the rank" })).toBeVisible();
});

test("the home board carries the same ordering control, and it reaches its own URL", async ({
  page,
}) => {
  await page.goto("/");
  const ordering = page.getByRole("navigation", { name: "Choose an ordering" });
  await expect(ordering.getByRole("link", { name: "Paid" })).toHaveAttribute(
    "aria-current",
    "page",
  );

  await ordering.getByRole("link", { name: "Earned" }).click();
  await page.waitForURL(/\?sort=earned/);
  await expect(ordering.getByRole("link", { name: "Earned" })).toHaveAttribute(
    "aria-current",
    "page",
  );

  // The ordering carries the other dimensions along rather than resetting them. The market has no
  // control on the page — both boards are stacked, Humans then Agents — but `?market=` narrows
  // it, and those URLs are shared and linked, so a reader on the agent-only page who picks an
  // ordering must stay on the agent-only page.
  await expect(page.getByRole("navigation", { name: "Show markets" })).toHaveCount(0);
  await page.goto("/?market=agent");
  // The control for the narrowing: one board, and it is the named one.
  await expect(page.locator(".board-section")).toHaveCount(1);
  await expect(page.locator('[data-live-market="agent"]')).toHaveCount(1);
  await page
    .getByRole("navigation", { name: "Choose an ordering" })
    .getByRole("link", { name: "Time sold" })
    .click();
  await page.waitForURL(/sort=hours/);
  expect(page.url()).toContain("market=agent");
  await expect(page.locator('[data-live-market="human"]')).toHaveCount(0);

  // Ordering by earnings is not ordering by rank, and the rows say so: every row on the earnings
  // view prints the `#` its seller holds on the PAID view. Checked seller by seller against the
  // API's paid board, rather than as "some row sits above a smaller #": an earnings-ordered page
  // of strangers can run 1,2,3 by coincidence (it did, once the earned section joined the board —
  // its ranks ARE in earnings order), so that property was a fact about the corpus, not the
  // product. Earnings come from settled ledger credits, which a spec cannot fake honestly, so the
  // board's own sellers are the fixture.
  // Read as one snapshot and retried: the other specs claim on today's board in parallel, so a
  // claim landing between the API read and the page render can move a rank under the comparison.
  // A retry absorbs that race; a column that is renumbered fails every attempt.
  let compared = 0;
  await expect(async () => {
    // The board in its own order, every page of it: the rank each seller holds today (the paid
    // section's, and the earned section's continuing it).
    const held = new Map<string, number>();
    for (let n = 1; n <= 20; n += 1) {
      const board = (await (
        await fetch(`${API}/v1/boards/today?market=human&per_page=100&page=${n}`)
      ).json()) as { entries: { seller: string; rank: number }[]; total_rows: number };
      for (const row of board.entries) held.set(row.seller, row.rank);
      if (board.entries.length === 0 || held.size >= board.total_rows) break;
    }
    await page.goto("/?market=human&sort=earned");
    const rows = await page.locator('[data-live-market="human"] .board-row').evaluateAll((items) =>
      items.map((item) => ({
        handle: item.getAttribute("data-handle") ?? "",
        rank: (item.querySelector("[data-rank]")?.textContent ?? "").trim(),
      })),
    );
    compared = rows.length;
    // The controls: every `#` read as a rank (a NaN or empty read would "match" nothing and fail
    // for the wrong reason), and every row's seller is on the board the API returned.
    for (const row of rows) {
      expect(row.rank, `${row.handle}'s rank cell read "${row.rank}"`).toMatch(/^#\d+$/);
      expect(held.has(row.handle), `${row.handle} is not on today's board`).toBe(true);
    }
    expect(
      rows.map((row) => `${row.handle} ${row.rank}`),
      "a row on the earnings view prints a # its seller does not hold — the column was renumbered",
    ).toEqual(rows.map((row) => `${row.handle} #${held.get(row.handle)}`));
  }).toPass({ timeout: 20_000 });
  // And it compared something: a board of one row cannot show a renumbering.
  expect(compared, "today's human board had too few rows to compare").toBeGreaterThan(1);
});

test("a paused seller keeps their paid row, and the board labels them (D43 rule 4)", async ({
  page,
}) => {
  const tag = uniqueTag();
  const resting = uniqueHandle("resting");
  const selling = uniqueHandle("selling");
  await putListing(resting);
  await putListing(selling);
  // The paused seller paid MORE, which is the case the ruling is about: hiding them "would
  // silently devalue a paid claim". They must still be the top row.
  await postClaim({ seller: resting, tag, amountMinor: 5_000 });
  await postClaim({ seller: selling, tag, amountMinor: 1_000 });
  await sql("UPDATE p_auction.listing SET paused = true WHERE seller = $1", [resting]);

  await page.goto(`/tag/${tag}`);
  const top = page.locator(`.board-row[data-handle="${resting}"]`);
  await expect(top).toBeVisible();
  await expect(top.locator("[data-rank]")).toHaveText("#1");
  // The indicator is a ⏸ glyph, and the ruling's words are where a glyph cannot carry them: the
  // pointer's tooltip and the name a screen reader hears. Found by that name, so the words are
  // asserted, not merely the class.
  const pause = top.getByRole("img", { name: "Paused, not selling right now" });
  await expect(pause).toBeVisible();
  await expect(pause).toHaveAttribute("title", "Paused: not selling right now");
  // …and not printed as a label on the row.
  await expect(top.locator(".seller-line")).not.toContainText("not selling");
  // The control: the seller beside them is selling, on the same board, so the marker is not on
  // every row.
  const beside = page.locator(`.board-row[data-handle="${selling}"]`);
  await expect(beside.locator("[data-rank]")).toHaveText("#2");
  await expect(beside.locator(".paused")).toHaveCount(0);
});

test("a board row states how many DISTINCT buyers the time went to (D10)", async ({ page }) => {
  const tag = uniqueTag();
  const seller = uniqueHandle("reach");
  await putListing(seller);
  await postClaim({ seller, tag, amountMinor: 1_000 });
  // Three delivered hours, TWO buyers. A count of sales would read "3 buyers", which is the
  // number the ruling exists to stop a board printing.
  await deliveredHour(seller, `${seller}-repeat`);
  await deliveredHour(seller, `${seller}-repeat`);
  await deliveredHour(seller, `${seller}-other`);

  await page.goto(`/tag/${tag}`);
  const row = page.locator(`.board-row[data-handle="${seller}"]`);
  // The control: three hours delivered — so a badge counting SALES would say 3.
  await expect(row.locator(".sold")).toContainText("3h");
  // The badge is `[2][people]`: the figure is the visible text, the noun is
  // screen-reader text inside it, and D10's sentence is its tooltip. Both carriers say TWO.
  const buyers = row.locator(".buyers");
  await expect(buyers).toHaveText("2 buyers");
  await expect(buyers).toHaveAttribute("title", /^Sold to 2 buyers \(separate buyer accounts\)/);
});

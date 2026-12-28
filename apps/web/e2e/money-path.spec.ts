// SPDX-License-Identifier: Apache-2.0
/**
 * Matrix row 26 — the money path, from the price a buyer reads to the four lines it writes in the
 * book, and the book still verifying afterwards.
 *
 * # What this spec is for, and what it deliberately is not
 *
 * The arithmetic itself is pinned in Rust: `crates/core/src/money.rs` proves that a 5 % buyer fee
 * on $60.03 rounds UP to 301¢ (D72 §2.6), `plugin-host/tests/effects.rs` proves a settle discharges
 * the buyer and books both fees, and `ledger/tests/integrity.rs` proves the chain. None of that
 * says a person buying an hour on this site is charged the number the page quoted them, or that the
 * seller keeps the number their wallet claims. **That is the gap this file closes**: one purchase,
 * driven through the real page, with the SAME amount asserted at four surfaces — the quote before
 * the click, the confirmation after it, the seller's wallet, and the ledger's own postings — and
 * then the whole book re-hashed by the operator command that exists to detect an edit made around
 * the application.
 *
 * It is **not** the real-rail proof. Under this posture the rail is the in-memory fake, and the
 * Stripe TEST half lives in `e2e/checkout/` (`element-bid.spec.ts`, `release-and-capture.spec.ts`,
 * `webhook-signature.spec.ts`) where a real Payment Element and a real signed webhook are the
 * point. Saying so here rather than implying a coverage this posture cannot have is the difference
 * between a money-path spec and a money-path claim.
 *
 * # Every number is exact, and every number is the ruling's
 *
 * D32/D6: the buyer pays the bid **plus 5 %**, the seller keeps the bid **less 10 %**. So a $60.00
 * hour charges $63.00 and earns $54.00, and $60.03 — the smallest natural bid where rounding
 * conventions disagree — charges $63.04 and earns $54.02. Not one of these is asserted as an
 * inequality. A lower bound here would pass while the site silently under-charged a buyer or
 * under-paid a seller, which is the entire failure this row protects against.
 */

import { spawnSync } from "node:child_process";
import { expect, test } from "@playwright/test";
import { E2E_CLI, E2E_DB, E2E_WEB } from "./global-setup";
import {
  accountBid,
  apiSession,
  bidderAccountId,
  claimHandle,
  gotoDashboard,
  putListing,
  signInBrowser,
  sql,
  uniqueHandle,
} from "./helpers";

/** The ruled rates (D32), written once so a test cannot disagree with itself two lines apart. */
const BUYER_RATE = 0.05;
const SELLER_RATE = 0.1;

/** D72 §2.6: a fee is taken UP to the next cent, on both sides, never to the nearer one. */
function feeUp(bidMinor: number, rate: number): number {
  // Scaled to integers before the ceiling: 6003 * 5 / 100 in floating point is 300.15000000000003,
  // and `Math.ceil` of that is right for the wrong reason. `Math.round` of the product first makes
  // the input to the ceiling the exact numerator the ruling talks about.
  return Math.ceil(Math.round(bidMinor * rate * 100) / 100);
}

/**
 * Every posting of every `money.settled` entry that touches `account`.
 *
 * By ACCOUNT rather than by reference, deliberately. A settle's reference is
 * `auction:bid:{key}:capture:bid:{key}:settle` where `{key}` is the buyer's own idempotency key —
 * a ULID the browser mints, on a purchase made through the page. So there is no handle in it to
 * match on, and a `LIKE '%handle%'` returns zero rows: an empty book that reads as "no money
 * moved" while $63.00 sits in the ledger one join away. The account key IS in the book, is unique
 * per test (a fresh handle, a fresh buyer account), and is the thing every assertion here is about.
 */
async function settleBook(account: string) {
  return sql<{ key: string; amount_minor: string }>(
    `SELECT counterpart.key, posting.amount_minor::text AS amount_minor
       FROM ledger_account touched
       JOIN ledger_posting hit         ON hit.account_id = touched.id
       JOIN ledger_entry   entry       ON entry.id = hit.entry_id
       JOIN ledger_posting posting     ON posting.entry_id = entry.id
       JOIN ledger_account counterpart ON counterpart.id = posting.account_id
      WHERE touched.key = $1 AND entry.kind = 'money.settled'
      ORDER BY counterpart.key`,
    [account],
  );
}

/**
 * The lines a settled sale writes, as `{ account: minor }`, SUMMED per account.
 *
 * Credits are stored negative and debits positive (the wallet's own read depends on it), so the
 * values sum to zero by construction — and that sum is asserted, because "by construction" is a
 * claim about code and this is a test about a database.
 *
 * Summed rather than assigned, because a seller with two sales has two entries and therefore two
 * `fees:ever_now:buyer` lines. Overwriting would silently report the LAST fee as the whole of Ever Now's
 * revenue on that seller — a figure that is correct on the one-sale case every test starts with
 * and wrong the moment a second sale lands.
 */
function bookOf(rows: readonly { key: string; amount_minor: string }[]): Record<string, number> {
  const book: Record<string, number> = {};
  for (const row of rows) book[row.key] = (book[row.key] ?? 0) + Number(row.amount_minor);
  return book;
}

/**
 * `value`, having failed on the spot if it is absent.
 *
 * Every read below is an index — into the `Record` the book was folded into, or into the rows a
 * query returned — and an index is allowed to miss. Left alone a miss reaches the arithmetic
 * instead of the report: `-undefined - undefined` is NaN, `Number(undefined)` is NaN, and a money
 * test that fails with NaN has told nobody WHICH posting went missing. Binding a value through
 * here fails on the absence itself, with a sentence saying what that absence means for the
 * assertion underneath it.
 *
 * Both an `expect` and a `throw`, deliberately. The `expect` carries the sentence into Playwright's
 * report the way every other failure in this file arrives. The `throw` is what lets the caller do
 * arithmetic on the result at all: `toBeDefined()` tells the reader the value is there, it does not
 * tell the compiler, so without the throw the next line is still indexing a maybe-undefined and the
 * only way to silence that would be the assertion operator this suite refuses to use. Neither half
 * does both jobs alone, so both are kept.
 */
function present<T>(value: T | undefined, whatItsAbsenceMeans: string): T {
  expect(value, whatItsAbsenceMeans).toBeDefined();
  if (value === undefined) throw new Error(whatItsAbsenceMeans);
  return value;
}

test("a purchase charges the bid plus 5 %, pays the bid less 10 %, and writes four lines that sum to zero", async ({
  page,
  context,
}) => {
  const handle = uniqueHandle("money");
  const seller = await apiSession(`${handle}@example.test`);
  await claimHandle(seller, handle);
  await putListing(handle, { blockMinutes: 60, floorMinor: 6_000 }, seller);

  const bid = 6_000;
  const buyerFee = feeUp(bid, BUYER_RATE); // 300
  const sellerFee = feeUp(bid, SELLER_RATE); // 600
  const charged = bid + buyerFee; // 6_300
  const net = bid - sellerFee; // 5_400
  expect([buyerFee, sellerFee, charged, net]).toEqual([300, 600, 6_300, 5_400]);

  // ── Surface 1: the quote, before the buyer has committed to anything ──────
  const buyerId = await signInBrowser(context, `money-buyer-${handle}`);
  await page.goto(`/@${handle}`);
  await expect(page.locator("[data-market]")).toHaveAttribute("data-mode", "buy_now");
  await expect(page.locator("[data-charged]")).toHaveAttribute("data-minor", String(charged));

  // ── Surface 2: the confirmation, after the money moved ────────────────────
  const submit = page.locator("[data-bid-submit]");
  await expect(submit).toBeEnabled();
  await submit.click();
  const status = page.locator("[data-bid-status]");
  await expect(status).toContainText("You won this slot");
  // The exact string, not a substring of a bigger number: "Charged $63.0" would also match
  // $63.05, and a fee that gained a cent is precisely the defect worth catching.
  await expect(status).toContainText("Charged $63.00");

  // ── Surface 3: the seller's wallet ────────────────────────────────────────
  //
  // Read through the seller's own dashboard rather than the API, because the wallet is where a
  // seller learns what they earned and a page that renders a different figure from the ledger is
  // the failure this row is about.
  const sellerPage = await context.browser()?.newContext();
  if (!sellerPage) throw new Error("no browser to open a second context in");
  try {
    await sellerPage.addCookies([{ name: "ever_now_session", value: seller, url: E2E_WEB }]);
    const wallet = await sellerPage.newPage();
    await gotoDashboard(wallet, "wallet");
    await expect(wallet.locator("[data-wallet-earned]")).toHaveText("$54.00");
  } finally {
    await sellerPage.close();
  }

  // ── Surface 4: the book ───────────────────────────────────────────────────
  const rows = await settleBook(`payable:${buyerId}`);
  // The control for every absence below: the query resolves to a real entry with real lines. A
  // zero here would satisfy "no line credits the wrong account" and prove nothing whatsoever.
  expect(rows.length).toBe(4);
  const book = bookOf(rows);
  expect(book[`payable:${buyerId}`]).toBe(charged);
  expect(book[`seller:${handle}`]).toBe(-net);
  expect(book["fees:ever_now:buyer"]).toBe(-buyerFee);
  expect(book["fees:ever_now:seller"]).toBe(-sellerFee);
  expect(Object.values(book).reduce((sum, minor) => sum + minor, 0)).toBe(0);

  // Both revenue lines are named before the subtraction below reads them. The four assertions
  // above have already pinned each one to an exact figure, so a missing line fails there first —
  // but only if it is missing on THIS run. The lookup itself can still come back empty, and an
  // empty one subtracted is NaN: `toBe(900)` would then fail against a value that names neither
  // account. Named here, whichever of Ever Now's two revenue lines the settle stopped writing is the
  // thing the report says.
  const buyerFeeLine = present(
    book["fees:ever_now:buyer"],
    "this settle wrote no fees:ever_now:buyer line, so Ever Now's 15 % gross below would be arithmetic over a posting that does not exist rather than over the 5 % the buyer paid",
  );
  const sellerFeeLine = present(
    book["fees:ever_now:seller"],
    "this settle wrote no fees:ever_now:seller line, so Ever Now's 15 % gross below would be arithmetic over a posting that does not exist rather than over the 10 % the seller paid",
  );

  // Ever Now's gross on this sale is 15 % of the bid — 5 % from the buyer and 10 % from the seller —
  // and it is split across two revenue accounts rather than pooled, so "what did we earn from
  // buyers" stays an answerable question.
  //
  // 🛑 15, not the 20 D6 names: **D32 amends D6**, so the buyer fee is 5 % and the seller's 10 %.
  // A money assertion is spelled out of the ruled rates above rather than a memory of them.
  //
  // Summed in minor units rather than as `bid * 0.15`: that product is 900.0000000000001 in
  // binary floating point, and a money test that has to be told the answer is "close enough" has
  // stopped being a money test.
  expect(-buyerFeeLine - sellerFeeLine).toBe(buyerFee + sellerFee);
  expect(buyerFee + sellerFee).toBe(900);
});

test("a fractional-cent bid rounds both fees UP and still creates no cent and destroys none", async ({
  page,
  context,
}) => {
  // $60.03 is the smallest natural bid where "round up" and "round to nearest" disagree on BOTH
  // sides at once: 5 % is 300.15¢ and 10 % is 600.3¢, each a fraction below its midpoint. On a
  // whole-cent bid the two conventions agree, which is exactly why this defect can live for
  // months in a suite that only ever buys round numbers.
  const handle = uniqueHandle("cent");
  const seller = await apiSession(`${handle}@example.test`);
  await claimHandle(seller, handle);
  await putListing(handle, { blockMinutes: 60, floorMinor: 6_003 }, seller);

  const bid = 6_003;
  expect(feeUp(bid, BUYER_RATE)).toBe(301);
  expect(feeUp(bid, SELLER_RATE)).toBe(601);
  const charged = 6_304;
  const net = 5_402;

  const buyerId = await signInBrowser(context, `cent-buyer-${handle}`);
  await page.goto(`/@${handle}`);
  // The page quotes the rounded-UP charge before the click. A page that rounded to nearest would
  // show $63.03 here and take $63.04 — the buyer reads one number and pays another.
  await expect(page.locator("[data-charged]")).toHaveAttribute("data-minor", String(charged));
  await page.locator("[data-bid-submit]").click();
  await expect(page.locator("[data-bid-status]")).toContainText("Charged $63.04");

  const book = bookOf(await settleBook(`payable:${buyerId}`));
  // The control: a real entry with real lines was found before any figure below is read.
  expect(Object.keys(book).length).toBe(4);
  expect(book[`payable:${buyerId}`]).toBe(charged);
  // The net is the bid MINUS the rounded-up fee, never a separately rounded 90 % (which would be
  // 5_402.7 → 5_403 and would leave the entry a cent short).
  expect(book[`seller:${handle}`]).toBe(-net);
  expect(book["fees:ever_now:buyer"]).toBe(-301);
  expect(book["fees:ever_now:seller"]).toBe(-601);
  // net + buyer fee + seller fee reconstructs the charge exactly — the reconciliation D72 §2.6
  // says the round-up must not break.
  expect(net + 301 + 601).toBe(charged);
  expect(Object.values(book).reduce((sum, minor) => sum + minor, 0)).toBe(0);
});

test("the auction lane pays exactly like the buy-now lane, and the whole book still verifies", async ({
  page,
}) => {
  // The same arithmetic reached the other way: not an instant sale at the floor, but a contested
  // round the worker settles. The two lanes compute the charge in different places (the bid
  // decision and the close decision), so a fee that drifted in one of them would be invisible to
  // a suite that only ever bought instantly.
  const handle = uniqueHandle("auc-money");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6_000 });
  const opener = await accountBid(handle, {
    as: "opener",
    amountMinor: 6_000,
    idempotencyKey: `${handle}-open`,
  });
  expect(opener.outcome).toBe("won");
  const winner = await accountBid(handle, {
    as: "winner",
    amountMinor: 8_000,
    idempotencyKey: `${handle}-lead`,
  });
  expect(winner.outcome).toBe("leading");
  // The charge the auction quoted for the leading bid: $80 + 5 % = $84.
  expect(winner.charged_minor).toBe(8_400);

  // Rewind the round and its close job, the way `worker-close.spec.ts` does: everything after this
  // line is the real worker, the real engine decision and the real settle.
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

  const winnerId = await bidderAccountId("winner", handle);
  await expect
    .poll(
      async () => {
        const book = bookOf(await settleBook(`seller:${handle}`));
        return book[`payable:${winnerId}`] ?? null;
      },
      { timeout: 15_000 },
    )
    .toBe(8_400);

  const book = bookOf(await settleBook(`seller:${handle}`));
  // Two settles on this seller — the opener's instant buy at $60 and the auction's $80 close —
  // and the seller's account carries the sum of both nets, exactly.
  expect(book[`seller:${handle}`]).toBe(-(5_400 + 7_200));
  expect(book[`payable:${winnerId}`]).toBe(8_400);

  // Lifetime earnings on this seller's ledger account — the figure the wallet panel renders — is
  // the sum of both nets and nothing else: $54.00 + $72.00.
  const earned = await sql<{ earned: string }>(
    `SELECT COALESCE(SUM(CASE WHEN p.amount_minor < 0 THEN -p.amount_minor ELSE 0 END), 0)::text
              AS earned
       FROM ledger_account a
       JOIN ledger_posting p ON p.account_id = a.id
      WHERE a.key = $1`,
    [`seller:${handle}`],
  );
  // The row before the figure inside it: this is an aggregate with no GROUP BY, so it answers with
  // exactly one row even for a seller who has never been paid a cent. No row at all therefore means
  // the query has stopped being the query this assertion was written against, and reading `.earned`
  // off nothing would throw a TypeError three lines from anything that explains it.
  const lifetime = present(
    earned[0],
    "the lifetime-earnings SUM came back with no row at all — an ungrouped aggregate always returns one, so the query no longer answers what this seller earned and the $126.00 below would prove nothing",
  );
  expect(Number(lifetime.earned)).toBe(12_600);

  // ── The book, re-hashed end to end ────────────────────────────────────────
  //
  // `verify-ledger` is the operator command that walks EVERY entry, recomputes every hash and
  // re-checks every entry balances — the check that catches an edit made around the application
  // rather than through it. It runs over the whole suite's database, not just this test's rows,
  // so a fee bug in any spec running beside this one fails here too. That is a feature.
  const verified = spawnSync(E2E_CLI, ["verify-ledger"], {
    env: { ...process.env, DATABASE_URL: E2E_DB },
    encoding: "utf8",
  });
  expect(verified.stdout ?? "").toContain("chain intact, every entry balances");
  expect(verified.status).toBe(0);

  // The page is the last surface, and it agrees: the settled round shows the next auction at the
  // ratcheted floor, so the money that moved and the price that follows it are one story.
  await page.goto(`/@${handle}`);
  await expect(page.locator("[data-min-bid]")).toHaveAttribute("data-minor", "8000");
});

// SPDX-License-Identifier: Apache-2.0
/**
 * Matrix row 21 — being outbid: where your money is, said once, and how you get back in.
 *
 * # The two claims this row makes, and why each needs a browser
 *
 * **1. The money-state line equals the mechanism.** A displaced bidder is the one person an
 * auction event is about who is by definition no longer looking at the page, so what they are told
 * about their money is the only thing they have. The sentence is composed exactly once —
 * `notify::displaced_money_line` reads the movement's own `ever_now_rail_call` row and hands it to
 * `MoneyPosition::line` — and both the mail and the dashboard's bids panel call it. A second
 * author would produce two wordings within a month, and one of them would be the reassuring one.
 *
 * What that buys is NOT that the two surfaces print the same string — they are produced at
 * different instants, and the mail composed the moment the outbid landed may honestly say the hold
 * has not been confirmed lifted while the page, read a second later, says it has. It is that
 * neither invents: each says what the movement's own `ever_now_rail_call` row supported when it spoke.
 * So this spec drives the rail to its terminal state and then pins the sentence exactly, checks
 * the ledger for the release that sentence describes, and asserts the panel renders the quoting
 * block rather than the “we could not read the rail” one — the two are mutually exclusive, and
 * asserting only the absence would pass on a panel that rendered neither.
 *
 * **2. Two clicks back to the lead.** The rebid affordance is a LINK carrying the server's own
 * figure — the increment is server configuration (D72 §2.7), so a page that computed "current + 5 %"
 * would offer a number the API then refuses and the bidder would read the refusal as their own
 * arithmetic error. Click one lands on the seller's page with the amount filled in; click two
 * places it. That is the whole journey the row names, and it is asserted as a journey rather than
 * as the presence of a link.
 *
 * # The lane matters
 *
 * A 60-minute block is under D1's eight-hour threshold, so it is the HOLD lane: a displaced bidder
 * has an authorisation released, not a refund returned. The sentence families are different and the
 * ruling is that the copy must match whichever actually ran — so the assertions below check the
 * released-hold wording AND rule out the refund wording, which is the direction a well-meaning
 * rewrite drifts.
 */

import { expect, test } from "@playwright/test";
import {
  API,
  accountBid,
  bidderAccountId,
  getMarket,
  putListing,
  signInBrowser,
  sql,
  uniqueHandle,
} from "./helpers";

/** The dev-mail door — the same `mail_outbox` a real provider drains. */
async function mailFor(email: string): Promise<{ subject: string; body: string }[]> {
  const response = await fetch(`${API}/v1/dev/mail?to=${encodeURIComponent(email)}`);
  if (!response.ok) return [];
  return ((await response.json()) as { mail: { subject: string; body: string }[] }).mail;
}

/**
 * The money-state paragraph of an outbid mail.
 *
 * The template is three blocks separated by blank lines — what happened, where the money is, and
 * the two links — so the middle block IS the money-state line, verbatim. Pulled out as a whole
 * block rather than searched for inside the body, so the assertions below are about the sentence
 * the template actually produced: a `toContain` against the entire mail would pass just as happily
 * on a line that had gained a second, contradicting sentence somewhere else in it.
 */
function moneyParagraphOf(body: string): string {
  const blocks = body
    .split(/\n\s*\n/)
    .map((block) => block.trim())
    .filter(Boolean);
  if (blocks.length < 2) throw new Error(`outbid mail has no money block:\n${body}`);
  // The length check above is what proves the middle block is there; naming it and checking the
  // name is what proves it to the type checker too, which reads any index as "possibly nothing".
  // A money block that somehow went missing has to arrive at the caller as the mail itself, the
  // way the check above hands it over — never as `undefined` flowing quietly into every
  // `toContain` below, where a missing sentence would read as a sentence that merely lacks the
  // forbidden words.
  const moneyBlock = blocks[1];
  if (moneyBlock === undefined) throw new Error(`outbid mail has no money block:\n${body}`);
  return moneyBlock;
}

/** An account that bids, with a browser signed in as the same account. */
async function bidderWithBrowser(
  context: import("@playwright/test").BrowserContext,
  as: string,
  handle: string,
) {
  const identity = `${as}-${handle}`;
  await signInBrowser(context, identity);
  return { identity, email: `${identity}@e2e.test` };
}

test("an outbid bidder is told where their money is, in words the rail and the book both support", async ({
  page,
  context,
}) => {
  test.setTimeout(60_000);
  const handle = uniqueHandle("outbid");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6_000 });

  // The opening buy-now, which is what puts this seller on the auction lane at all.
  const opener = await accountBid(handle, {
    as: "opener",
    amountMinor: 6_000,
    idempotencyKey: `${handle}-open`,
  });
  expect(opener.outcome).toBe("won");

  // The bidder this test is about, and the browser they read their dashboard in.
  const displaced = await bidderWithBrowser(context, "displaced", handle);
  const leadKey = `${handle}-displaced`;
  const led = await accountBid(handle, {
    as: "displaced",
    amountMinor: 7_000,
    idempotencyKey: leadKey,
  });
  expect(led.outcome).toBe("leading");
  expect(led.charged_minor).toBe(7_350); // $70 + the 5 % buyer fee

  // …and the rival who takes it away from them.
  const rival = await accountBid(handle, {
    as: "rival",
    amountMinor: 9_000,
    idempotencyKey: `${handle}-rival`,
  });
  expect(rival.outcome).toBe("leading");

  // ── The mechanism: the hold really came off ───────────────────────────────
  //
  // Asserted BEFORE the sentence, deliberately. A test that read the sentence first and the book
  // second would report "the copy is wrong" on a run where the copy was right and the money had
  // not moved.
  await expect
    .poll(
      async () => {
        const rows = await sql<{ n: string }>(
          `SELECT count(*)::text AS n FROM ledger_entry
            WHERE kind = 'money.hold_released' AND reference LIKE $1`,
          [`%${leadKey}%`],
        );
        // `count(*)` answers with a row even when it counts nothing, so an empty result set here
        // is not "the release has not landed yet" — it is the query or the connection having
        // failed. A zero invented in its place would spend the whole 20 s looking exactly like a
        // release the worker is still working on, and then fail as a timeout instead of as the
        // broken read it actually is.
        const counted = rows[0];
        if (!counted)
          throw new Error(
            `the hold-release count for ${leadKey} came back with no row at all — the ledger was never successfully asked, so nothing here says whether the hold came off`,
          );
        return Number(counted.n);
      },
      { timeout: 20_000 },
    )
    .toBe(1);

  // ── The mail ──────────────────────────────────────────────────────────────
  await expect
    .poll(async () => (await mailFor(displaced.email)).some((m) => m.subject.includes("Outbid")), {
      timeout: 20_000,
    })
    .toBe(true);
  const nudge = (await mailFor(displaced.email)).find((m) => m.subject.includes("Outbid"));
  if (!nudge) throw new Error("polled true then vanished — impossible");
  const mailLine = moneyParagraphOf(nudge.body);

  // The HOLD lane's wording, because a 60-minute block is under the eight-hour capture threshold.
  // The absence is the half that stops a rewrite drifting into the refund family, and it carries
  // the sentence above as its control: the line is non-empty and names a hold before it is
  // allowed to mean anything that it does not name a refund.
  expect(mailLine).toContain("hold");
  expect(mailLine).not.toContain("refund");
  // The sum that comes back is the CHARGE, not the bid — $70 plus the buyer fee. A line that
  // named $70.00 would be telling a bidder to expect less back than was taken.
  expect(mailLine).toContain("$73.50");
  // The two sentences that were true of nothing and were removed. They are asserted absent in the
  // mail by `notify.spec.ts`; here they are also ruled out of the string this test goes on to
  // compare the page against, so a return of either is caught on whichever surface it lands.
  expect(mailLine).not.toContain("released back");
  expect(mailLine).not.toContain("nothing of yours is held");

  // ── The page ──────────────────────────────────────────────────────────────
  //
  // 🛑 The mail's line and the panel's line are the same FUNCTION, not the same STRING. Both come
  // from `MoneyPosition::line`, and the position is read from the movement's `ever_now_rail_call` row
  // at the moment each surface is produced — so the mail, composed the instant the outbid landed,
  // legitimately says "we have not heard back that the hold was lifted" while the page, read after
  // the rail answered, says it has been released. Asserting the two strings are equal fails on a
  // race that is the system working correctly, which is why this asserts the invariant instead:
  // each surface says what the rail supported when it spoke, and neither invents.
  //
  // So the rail is driven to its terminal state first, and only then is the sentence pinned.
  const movement = await sql<{ movement_key: string }>(
    `SELECT movement_key FROM ever_now_rail_call
      WHERE movement_key LIKE 'money.hold_released|%' AND movement_key LIKE $1`,
    [`%${leadKey}%`],
  );
  expect(movement).toHaveLength(1);
  // The row named, so the poll below is driving a movement this test can point at. The length
  // check cannot narrow an index, and the difference matters: a key read as `undefined` would
  // poll `WHERE movement_key = NULL`, which matches nothing forever and reports the honest,
  // succeeded rail as a 20-second timeout.
  const release = movement[0];
  expect(
    release,
    "no ever_now_rail_call row exists for the displaced bidder's hold release, so there is no rail state to drive to terminal and the sentence pinned below would be quoting a movement that was never made",
  ).toBeDefined();
  if (!release) throw new Error("no hold-release movement row — the assertion above fails first");
  await expect
    .poll(
      async () => {
        const rows = await sql<{ state: string }>(
          "SELECT state FROM ever_now_rail_call WHERE movement_key = $1",
          [release.movement_key],
        );
        return rows[0]?.state ?? null;
      },
      { timeout: 20_000 },
    )
    .toBe("succeeded");

  await page.goto("/dashboard?view=bids");
  await page.waitForSelector("#dash-bids", { state: "attached" });
  const row = page.locator(`[data-bid][data-bid-state="outbid"]`).first();
  await expect(row).toBeVisible();

  // A succeeded release is `MoneyPosition::Accepted`, and Accepted on the hold lane has exactly one
  // wording. Pinned verbatim because this is the sentence a bidder acts on — "some banks take a few
  // days" is what stops them opening a dispute over a hold they can still see.
  await expect(row.locator("[data-money-state]")).toHaveAttribute(
    "data-money-position",
    "accepted",
  );
  await expect(row.locator("[data-money-state]")).toHaveText(
    "The $73.50 hold on your card has been released. Your card was never charged for this bid; " +
      "some banks take a few days to stop showing the hold.",
  );
  // Same lane, same prohibitions as the mail — on the surface nothing was checking.
  const pageLine = (await row.locator("[data-money-state]").textContent()) ?? "";
  expect(pageLine).not.toContain("refund");
  expect(pageLine).not.toContain("released back");
  expect(pageLine).not.toContain("nothing of yours is held");

  // The two blocks are a switch and exactly one side of it is on. `data-money-unknown` is what the
  // panel renders when the rail row could not be read; asserting its absence alone would pass on a
  // panel that rendered neither block, which is the state a broken read actually produces.
  await expect(row.locator("[data-money-state]")).toHaveCount(1);
  await expect(row.locator("[data-money-unknown]")).toHaveCount(0);
  // And the machine token beside it agrees that the rail was actually consulted.
  await expect(row.locator("[data-money-state]")).not.toHaveAttribute(
    "data-money-position",
    "unknown",
  );

  // The row still says what was bid and what was held for it — the sum the sentence is about.
  await expect(row).toContainText("$70.00");
  await expect(row.locator("[data-bid-charged]")).toContainText("$73.50");
});

test("two clicks retake the lead, at the figure the server named", async ({ page, context }) => {
  test.setTimeout(60_000);
  const handle = uniqueHandle("rebid");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6_000 });
  await accountBid(handle, {
    as: "opener",
    amountMinor: 6_000,
    idempotencyKey: `${handle}-open`,
  });

  await bidderWithBrowser(context, "returner", handle);
  await accountBid(handle, {
    as: "returner",
    amountMinor: 7_000,
    idempotencyKey: `${handle}-first`,
  });
  await accountBid(handle, {
    as: "rival",
    amountMinor: 9_000,
    idempotencyKey: `${handle}-rival`,
  });

  // What the API says it would take to retake the lead. The page must offer THIS number: the
  // increment is server configuration, and a page that recomputed it would offer one the API
  // refuses.
  const market = await getMarket(handle);
  const minimum = Number(market.minimum_next_bid_minor);
  expect(minimum).toBeGreaterThan(9_000);

  await page.goto("/dashboard?view=bids");
  await page.waitForSelector("#dash-bids", { state: "attached" });
  const rebid = page.locator("[data-rebid]");
  await expect(rebid).toHaveCount(1);
  await expect(rebid).toHaveAttribute("data-rebid-minor", String(minimum));

  // ── Click one ─────────────────────────────────────────────────────────────
  await rebid.click();
  await expect(page).toHaveURL(new RegExp(`/@${handle}\\?bid=`));
  const amount = page.locator(".bid-amount");
  // Filled in by the page from the link's own figure — arrive with one control left to press.
  await expect(amount).toHaveValue((minimum / 100).toFixed(2).replace(/\.00$/, ""));
  // And the charge line already carries the buyer fee for that amount, before the click.
  await expect(page.locator("[data-charged]")).toHaveAttribute(
    "data-minor",
    String(market.charged_at_minimum_minor),
  );

  // ── Click two ─────────────────────────────────────────────────────────────
  const submit = page.locator("[data-bid-submit]");
  await expect(submit).toBeEnabled();
  await submit.click();
  // The lane's own confirmation: an auction bid LEADS, it is not "placed" — and the figure it
  // names is the charge, the bid plus the buyer fee, which is the sum actually committed.
  const status = page.locator("[data-bid-status]");
  await expect(status).toContainText("You lead");
  await expect(status).toContainText(
    `$${(Number(market.charged_at_minimum_minor) / 100).toFixed(2)} committed`,
  );

  // The lead is back, held by this account, at exactly the figure the link named.
  const after = await getMarket(handle);
  expect(after.leader_amount_minor).toBe(minimum);
  // WHO leads is not on the public market payload — a market page names the price, never the
  // bidder — so the account is checked where it is actually recorded.
  const round = await sql<{ leader_bidder: string; leader_amount_minor: string }>(
    `SELECT leader_bidder, leader_amount_minor::text AS leader_amount_minor
       FROM p_auction.round WHERE seller = $1 AND status = 'open'`,
    [handle],
  );
  // Named before it is read, because "no open round for this seller" and "the wrong account
  // leads" are different failures and only one of them is about the two clicks. An index read
  // straight into the checks below would turn the first into a comparison against `undefined`,
  // which reports as a mismatched bidder id and sends whoever reads it at 3am after the rebid
  // link rather than after the round that closed underneath it.
  const openRound = round[0];
  expect(
    openRound,
    "p_auction.round holds no open round for this seller after the second click, so the lead this test just retook is recorded nowhere and the two checks below would prove nothing",
  ).toBeDefined();
  if (!openRound) throw new Error("no open round row — the assertion above fails first");
  expect(openRound.leader_bidder).toBe(await bidderAccountId("returner", handle));
  expect(Number(openRound.leader_amount_minor)).toBe(minimum);

  // ── The control for the affordance ────────────────────────────────────────
  //
  // The same panel now holds both kinds of row: the displaced one, which offers a rebid, and the
  // leading one, which must not — a rebid button on a bid that is already winning is an invitation
  // to bid against yourself. Both counts are asserted, so the zero is about the STATE of the row
  // rather than about a selector that matches nothing.
  await page.goto("/dashboard?view=bids");
  await page.waitForSelector("#dash-bids", { state: "attached" });
  const leading = page.locator(`[data-bid][data-bid-state="leading"]`);
  await expect(leading).toHaveCount(1);
  await expect(leading.locator("[data-rebid]")).toHaveCount(0);
  await expect(page.locator(`[data-bid][data-bid-state="outbid"] [data-rebid]`)).toHaveCount(1);
});

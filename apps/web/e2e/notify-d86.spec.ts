// SPDX-License-Identifier: Apache-2.0
/**
 * The notification lane and D86's contact exchange, end to end against the real stack.
 *
 * These are the assertions that only a running product can make. The Rust suites prove the
 * fan-out's logic and the API's projection; the vitest suites prove the view model. What is left,
 * and what is asserted here, is that the whole chain actually runs: a bid placed over HTTP
 * reaches the auction engine, whose event reaches the outbox, which the WORKER's notify pass
 * turns into `mail_outbox` rows, while the same facts reach the seller's and the bidder's
 * dashboards through SSR.
 *
 * # How the unsettled half is made deterministic, and why it is not a stamp this test writes
 *
 * The obvious shape — read the page, then set `contact_exchanged_at`, then read it again — is a
 * RACE that fails about one run in three. The worker's settlement pass claims any sold slot whose
 * capture has succeeded at the rail, and under the fake rail that is a second or two after the
 * bid; by the time the browser has rendered, the product has often already exchanged contact on
 * its own. Such a test is not wrong about the product. It competes with it.
 *
 * So neither half is stamped by this file. Both are real states of real rows, on one page:
 *
 * - the **settled** row is the sale from the bid, waited for until the WORKER exchanges its
 *   contact — which asserts the pass itself, not a column this test set;
 * - the **unsettled** row is a second slot with `capture_ref` NULL. The pass's own query requires
 *   a capture that succeeded (`settlement.rs`), so that row can never be claimed, and "before
 *   settlement" stays true for as long as the assertion needs it to.
 */

import { expect, test } from "@playwright/test";

import {
  accountBid,
  bidderAccountId,
  gotoDashboard,
  putListing,
  signInBrowser,
  sql,
  uniqueHandle,
} from "./helpers";

/**
 * Waits for a mail whose subject contains `wanted` to reach `address`, and returns every subject
 * that mailbox holds.
 *
 * Keyed on the SUBJECT rather than on a row count, because the mailbox is not empty to begin
 * with: signing the account in mails it a link, so "at least one row" is already true before the
 * sale happens and a count-based wait returns instantly with the wrong mail. That is exactly how
 * this helper first failed, and the count version would have gone on passing if the notification
 * lane had written nothing at all.
 */
async function mailTo(address: string, wanted: string): Promise<string[]> {
  // Polled rather than slept: the pass runs on the worker's own loop, and a fixed sleep either
  // flakes under load or wastes the difference on every run.
  const deadline = Date.now() + 30_000;
  let subjects: string[] = [];
  while (Date.now() < deadline) {
    const rows = await sql<{ subject: string }>(
      "SELECT subject FROM mail_outbox WHERE to_email = $1 ORDER BY id",
      [address],
    );
    subjects = rows.map((row) => row.subject);
    if (subjects.some((subject) => subject.includes(wanted))) return subjects;
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
  return subjects;
}

/**
 * **The buy-now sale mails the seller too.**
 *
 * A fan-out that keyed its dedupe tuple on an `auction` field only the auction-CLOSE emit site
 * sets would return an empty mail list for every buy-now sale, mark it handled, and tell neither
 * party — silently. This is the end-to-end control: a real bid over HTTP, through the real
 * engine, to rows the real worker wrote.
 */
test("a buy-now sale mails the buyer and the seller", async () => {
  const handle = uniqueHandle("e2e-mail");
  await putListing(handle, { floorMinor: 6_000 });

  await accountBid(handle, {
    as: "buyer",
    amountMinor: 6_000,
    idempotencyKey: `e2e-mail-${handle}`,
  });

  const buyerId = await bidderAccountId("buyer", handle);
  const buyerRows = await sql<{ email: string }>("SELECT email FROM account WHERE id = $1", [
    buyerId,
  ]);
  const sellerRows = await sql<{ email: string }>("SELECT email FROM account WHERE handle = $1", [
    handle,
  ]);
  const buyerEmail = buyerRows[0]?.email ?? "";
  const sellerEmail = sellerRows[0]?.email ?? "";
  // The identity seam is real, so it is asserted rather than assumed: two different mailboxes.
  expect(buyerEmail).not.toBe("");
  expect(buyerEmail).not.toBe(sellerEmail);

  expect(
    (await mailTo(buyerEmail, "You won")).join(" | "),
    "the buyer is told they won — the half of this lane that mailed nobody",
  ).toContain("You won");

  expect(
    (await mailTo(sellerEmail, "You sold")).join(" | "),
    "and the seller is told they sold",
  ).toContain("You sold");
});

/**
 * **D86 on the rendered page**: the seller's dashboard before and after settlement.
 *
 * One row, read twice, with only `contact_exchanged_at` changed between — the same shape the API
 * test uses, here against real markup, because the leak this replaces lived in an ATTRIBUTE and a
 * payload-only assertion would not have seen it.
 */
test("a seller sees the buyer's contact only after settlement, and never their id", async ({
  page,
  context,
}) => {
  const handle = uniqueHandle("e2e-d86");
  await putListing(handle, { floorMinor: 6_000 });
  await accountBid(handle, {
    as: "buyer",
    amountMinor: 6_000,
    idempotencyKey: `e2e-d86-${handle}`,
  });

  const buyerId = await bidderAccountId("buyer", handle);
  const buyerAccounts = await sql<{ email: string }>("SELECT email FROM account WHERE id = $1", [
    buyerId,
  ]);
  // The row comes out of the result set before the address is read off it, because the whole
  // settled half of this test compares rendered markup against that one string. An empty read
  // gives `undefined`, and `toContainText(undefined)` fails naming a LOCATOR — which reads as
  // "the dashboard did not render the buyer's contact" when what actually happened is that the
  // account the bid above created was never found. Those are opposite bugs, so the absence is
  // named here in its own words rather than surfacing thirty lines down wearing the other one's
  // clothes.
  const buyerAccount = buyerAccounts[0];
  expect(
    buyerAccount,
    `no account row for buyer ${buyerId}, so the contact the seller must see after settlement has no expected value to be compared against`,
  ).toBeDefined();
  // `expect` has already thrown by the time this runs; the throw narrows the row so the lines
  // below read a real address rather than one the types had to pretend about.
  if (!buyerAccount)
    throw new Error("the buyer's account row asserted present above then vanished — impossible");
  const buyerEmail = buyerAccount.email;
  const [slot] = await sql<{ id: string }>("SELECT id FROM p_auction.slot WHERE seller = $1", [
    handle,
  ]);

  // A second sale that can never settle: no `capture_ref`, so the settlement pass's own query
  // (`crates/plugins/auction/src/settlement.rs`) can never claim it. This is the "before
  // settlement" half, and it holds still.
  const unsettled = `${slot?.id ?? "x"}-unsettled`;
  await sql(
    `INSERT INTO p_auction.slot
         (id, seller, buyer, amount_minor, currency, start_at, end_at, status)
     VALUES ($1, $2, $3, 6000, 'USD', now() + interval '3 hours', now() + interval '4 hours',
             'scheduled')`,
    [unsettled, handle, buyerId],
  );

  // Wait for the WORKER to exchange contact on the real sale. Asserting the pass rather than a
  // stamp this test wrote is the whole point: it is the product doing it.
  const deadline = Date.now() + 30_000;
  let exchanged = false;
  while (Date.now() < deadline && !exchanged) {
    const rows = await sql<{ at: string | null }>(
      "SELECT contact_exchanged_at AS at FROM p_auction.slot WHERE id = $1",
      [slot?.id],
    );
    exchanged = rows[0]?.at !== null && rows[0]?.at !== undefined;
    if (!exchanged) await new Promise((resolve) => setTimeout(resolve, 250));
  }
  expect(exchanged, "the worker's settlement pass must exchange contact on a captured sale").toBe(
    true,
  );

  // Sign in AS THE SELLER — the dashboard derives whose data it shows from the session alone.
  // The seller's identity is the handle itself (`sellerSession`), which `putListing` above has
  // already claimed the name with.
  await signInBrowser(context, handle);
  await gotoDashboard(page, "sales");
  const sales = page.locator("[data-dash-sales]");
  await expect(sales).toBeVisible();

  // ---- The settled sale: the address, and the relay it opens.
  const settledRow = sales.locator(`[data-sale="${slot?.id}"]`);
  await expect(settledRow.locator("[data-buyer-contact]")).toContainText(buyerEmail);
  await expect(settledRow.locator("[data-relay-form]")).toBeVisible();

  // ---- The unsettled sale, on the same page: a stated absence, and no channel.
  const pendingRow = sales.locator(`[data-sale="${unsettled}"]`);
  await expect(pendingRow.locator("[data-buyer-pending]")).toBeVisible();
  await expect(pendingRow.locator("[data-buyer-contact]")).toHaveCount(0);
  // The relay is absent rather than present-and-refusing.
  await expect(pendingRow.locator("[data-relay-form]")).toHaveCount(0);

  // ---- A REFUSAL IS A SENTENCE, not a problem document.
  //
  // An axum layer over the whole router wraps every 4xx/5xx body in RFC 9457, so a client that
  // does not unwrap it renders the envelope itself into the red box:
  // `{"code":"invalid","detail":"invalid: …","status":409,"title":"Conflict", …}` — under the
  // button the reader had just pressed. Every dashboard action shares this renderer
  // (`ActionError` → `p.dash-error[role=alert]`), so one live refusal covers all of them.
  //
  // The relay box is the one refusal here reachable with no race: the textarea carries no
  // `required`, so an empty submit posts "" and the API answers 422. Confirm and Dispute reach
  // the same renderer only through the clock or the silence-release worker, which would make
  // this a timing test wearing a copy test's clothes.
  await settledRow.locator("[data-relay-form] button[type=submit]").click();
  const refusal = settledRow.locator("p.dash-error[role=alert]");
  await expect(refusal).toBeVisible();

  // **The control comes first**, because every assertion below is a `not` and all of them are
  // true of a box that rendered nothing at all.
  await expect(refusal, "the API's own sentence reaches the reader").toContainText(
    "an empty message is not sent",
  );

  // …and none of the envelope does. Field by field rather than one "looks like JSON" check:
  // each is a separate way for the wrapper to leak, and a substring assertion on the sentence
  // alone stays GREEN on a blob that happens to contain it.
  const shown = (await refusal.textContent()) ?? "";
  expect(shown, "no problem-document envelope in visitor copy").not.toContain('"code"');
  expect(shown).not.toContain('"status"');
  expect(shown).not.toContain('"title"');
  expect(shown).not.toContain("about:blank");
  expect(shown).not.toContain("x-ever-now-problem-types");
  expect(shown, "and no braces at all").not.toMatch(/[{}]/);
  // The EverNowError Display prefix is an enum variant and belongs to no reader.
  expect(shown.trim()).not.toMatch(/^(invalid|not found|forbidden|money): /);

  // D86.1, over the whole rendered page — the leak this replaces lived in an ATTRIBUTE, so the
  // assertion is on the markup rather than on a field.
  const markup = (await page.content()) ?? "";
  expect(markup, "the buyer's ULID must not be in the markup, settled or not").not.toContain(
    buyerId,
  );
  // **The control.** `not.toContain` is true of a page that failed to render the sales at all.
  // Both slots the seller IS entitled to see must be in the same markup.
  expect(markup).toContain(slot?.id ?? "MISSING-SLOT");
  expect(markup).toContain(unsettled);
});

/**
 * **Matrix row 11**: the bids panel's OUTBID state, its money-state line, and the one-tap rebid.
 *
 * The displacement is real: two account bids into the rolling auction a buy-now sale opens, the
 * second high enough to displace the first. That is what books the release/refund movement whose
 * `ever_now_rail_call` row the money sentence is derived from.
 */
test("an outbid bidder is told where the money stands and offered a one-tap rebid", async ({
  page,
  context,
}) => {
  const handle = uniqueHandle("e2e-bids");
  await putListing(handle, { floorMinor: 6_000 });

  // The buy-now sale opens the rolling auction for the next slot.
  await accountBid(handle, {
    as: "opener",
    amountMinor: 6_000,
    idempotencyKey: `e2e-bids-open-${handle}`,
  });
  // Into the auction: the first bidder leads, the second displaces them.
  await accountBid(handle, {
    as: "displaced",
    amountMinor: 7_000,
    idempotencyKey: `e2e-bids-first-${handle}`,
  });
  await accountBid(handle, {
    as: "winner",
    amountMinor: 9_000,
    idempotencyKey: `e2e-bids-second-${handle}`,
  });

  await signInBrowser(context, `displaced-${handle}`);
  await gotoDashboard(page, "bids");

  const bids = page.locator("[data-dash-bids]");
  await expect(bids).toBeVisible();
  const outbid = bids.locator('[data-bid-state="outbid"]').first();
  await expect(outbid).toBeVisible();

  // The money-state line is present and comes from the rail: whichever position the movement is
  // in, the element carries the token, and the sentence is the server's own words.
  const line = outbid.locator("[data-money-state]");
  await expect(line).toBeVisible();
  const position = await line.getAttribute("data-money-position");
  expect(
    ["unknown", "in_flight", "accepted", "settled", "failed"],
    `a money position the page invented: ${position}`,
  ).toContain(position);

  // Whatever the position, an unconfirmed movement never claims the money arrived. This is the
  // rule the whole lane exists for, asserted on rendered markup.
  const text = (await line.textContent()) ?? "";
  if (position !== "settled" && position !== "accepted") {
    expect(text, `${position} must not claim an arrival: ${text}`).not.toContain("has reached");
  }
  // The sentence quotes the CHARGE (bid 70.00 + buyer fee), never the bare bid.
  expect(text).toMatch(/\$\d/);

  // The draft-review banner D81 once put under this panel — the one the legal pages and every
  // money mail carried — was lifted (`meta-pages.spec.ts` carries the
  // ruling). Everything above is the control: this panel demonstrably rendered a money line, so
  // the absence is a fact about the panel and not about an empty page.
  await expect(bids.locator("[data-legal-banner]")).toHaveCount(0);
  await expect(bids).not.toContainText("not yet legal advice");

  // The one-tap rebid: a link to the seller's page carrying the server's own increment.
  const rebid = outbid.locator("[data-rebid]");
  await expect(rebid).toBeVisible();
  const href = (await rebid.getAttribute("href")) ?? "";
  expect(href).toContain(`/@${handle}`);
  expect(href, "the rebid carries the amount, which is what makes it one tap").toMatch(/\?bid=\d/);

  // Following it lands on the seller's page with the amount already in the bid field — the
  // "previous bid context" the rebid exists to carry.
  //
  // Asserted against the figure in the LINK rather than a re-derived one: the point is that the
  // number the dashboard offered is the number the buyer is about to bid, and a test that
  // formatted its own expectation would pass while the two drifted apart.
  const minor = Number(await rebid.getAttribute("data-rebid-minor"));
  expect(minor).toBeGreaterThan(9_000);
  const offered = new URL(href, "http://127.0.0.1").searchParams.get("bid") ?? "";
  expect(offered).not.toBe("");

  await rebid.click();
  await expect(page.locator("[data-bid-form] [name=amount]")).toHaveValue(offered);
  // And it is the same money the panel displayed, not merely some number.
  expect(Math.round(Number(offered) * 100)).toBe(minor);
});

/**
 * **D86 §2 on both sides**: the relay is a thread, and the buyer has one too.
 *
 * Two defects in one test, because they are the same defect seen from either end.
 *
 * The relay was mounted only from the seller's sale rows, while the settlement mail told the BUYER
 * *"you can message them through Ever Now"* and pointed at `#dash-purchases`, and the relay mail told
 * them to reply. D86 §2 gives the channel to "either side that prefers to use it" — so two mails
 * named a control that was not on the page.
 *
 * And it was send-only. `GET /v1/my/slots/{id}/relay` had no web caller at all, so neither party
 * could read what the other wrote or what they had already sent — while the seller's contact mail
 * told them to *"keep the conversation on Ever Now"* for anything that might end up disputed. D86
 * consequence 5 makes the thread the record a dispute is reviewed against; a record neither party
 * can see is not one.
 *
 * The message is posted through the rendered form and then read back **as the other party**, which
 * is the assertion that matters: one thread, two readers, not an echo of a local submit.
 */
test("both parties get the relay, and each can read what the other wrote", async ({
  page,
  context,
}) => {
  const handle = uniqueHandle("e2e-relay");
  await putListing(handle, { floorMinor: 6_000 });
  await accountBid(handle, {
    as: "buyer",
    amountMinor: 6_000,
    idempotencyKey: `e2e-relay-${handle}`,
  });

  const buyerId = await bidderAccountId("buyer", handle);
  const [slot] = await sql<{ id: string }>("SELECT id FROM p_auction.slot WHERE seller = $1", [
    handle,
  ]);
  const slotId = slot?.id ?? "MISSING-SLOT";

  // A second booking for the same buyer that can never settle — no `capture_ref`, so the
  // settlement pass's own query can never claim it. This is the control for "the form is absent
  // before settlement" on the BUYER's side, and it is a real row rather than a stamp.
  const unsettled = `${slotId}-relay-unsettled`;
  await sql(
    `INSERT INTO p_auction.slot
         (id, seller, buyer, amount_minor, currency, start_at, end_at, status)
     VALUES ($1, $2, $3, 6000, 'USD', now() + interval '5 hours', now() + interval '6 hours',
             'scheduled')`,
    [unsettled, handle, buyerId],
  );

  // The WORKER opens the thread by exchanging contact. Waited for rather than written, so this
  // asserts the product's own gate.
  const deadline = Date.now() + 30_000;
  let exchanged = false;
  while (Date.now() < deadline && !exchanged) {
    const rows = await sql<{ at: string | null }>(
      "SELECT contact_exchanged_at AS at FROM p_auction.slot WHERE id = $1",
      [slotId],
    );
    exchanged = rows[0]?.at !== null && rows[0]?.at !== undefined;
    if (!exchanged) await new Promise((resolve) => setTimeout(resolve, 250));
  }
  expect(exchanged, "the worker's settlement pass must exchange contact on a captured sale").toBe(
    true,
  );

  // ---- The buyer's side.
  await signInBrowser(context, `buyer-${handle}`);
  await gotoDashboard(page, "purchases");
  const purchases = page.locator("[data-dash-purchases]");
  await expect(purchases).toBeVisible();

  const settledPurchase = purchases.locator(`[data-purchase="${slotId}"]`);
  const relay = settledPurchase.locator("[data-relay-form]");
  await expect(relay, "D86 §2: either side that prefers it — including the buyer").toBeVisible();

  // **The control on the same page**: before settlement there is no thread and no box, because a
  // box that always refuses is a promise the product does not keep.
  await expect(purchases.locator(`[data-purchase="${unsettled}"] [data-relay-form]`)).toHaveCount(
    0,
  );

  const said = `the call dropped at ${Date.now()}`;
  await settledPurchase.locator("[data-relay-form] [name=body]").fill(said);
  await settledPurchase.locator("[data-relay-form] button[type=submit]").click();
  // Read back on the buyer's own page: the thread is history, not a write-only box.
  await expect(settledPurchase.locator("[data-relay-messages]")).toContainText(said, {
    timeout: 15_000,
  });

  // ---- The seller's side: the SAME thread, attributed to the other party.
  await signInBrowser(context, handle);
  await gotoDashboard(page, "sales");
  const saleRow = page.locator(`[data-dash-sales] [data-sale="${slotId}"]`);
  await expect(saleRow.locator("[data-relay-messages]")).toContainText(said, { timeout: 15_000 });
  await expect(
    saleRow.locator('[data-relay-message][data-relay-from="buyer"]'),
    "the thread names the SIDE, never an account id (D86 consequence 1)",
  ).toContainText("The buyer");

  // D86 consequence 1 again, over the whole rendered thread: a side, never a ULID.
  const markup = (await page.content()) ?? "";
  expect(markup, "the buyer's ULID must not reach the seller's thread").not.toContain(buyerId);
  // **The control.** `not.toContain` holds on a page that rendered nothing — the message and the
  // booking it belongs to must both be in the same markup.
  expect(markup).toContain(said);
  expect(markup).toContain(slotId);
});

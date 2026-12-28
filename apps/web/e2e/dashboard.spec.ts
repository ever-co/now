// SPDX-License-Identifier: Apache-2.0
/**
 * The dashboard end to end — WITHOUT the login pages.
 *
 * The session is minted straight through the API's dev door (`EVER_NOW_DEV_MAIL=1` on the e2e
 * stack): login issues a `dev_token`, verify trades it for a `session_token`, and the spec pins
 * that token into the browser as the `ever_now_session` cookie — the exact pinned contract the login
 * flow implements. That keeps this suite green independent of the login UI landing, while still
 * exercising the contract's consuming half for real: cookie in, `x-ever-now-session` forwarded,
 * overview rendered.
 *
 * Session minting lives in `helpers.ts` (`apiSession`) — three specs share it now. The escrow
 * listing variant stays local: this is the one spec that exercises it.
 */

import { expect, type Page, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import {
  API,
  accountBid,
  apiSession,
  bidderAccountId,
  claimHandle,
  gotoDashboard,
  putListing,
  sellerSession,
  sessionBid,
  sql,
  uniqueHandle,
} from "./helpers";

/** A listing with the escrow flag — `helpers.putListing` predates the flag and omits it. */
async function putEscrowListing(handle: string, floorMinor: number, token: string): Promise<void> {
  const response = await fetch(`${API}/v1/sellers/${encodeURIComponent(handle)}/listing`, {
    method: "PUT",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({
      block_minutes: 60,
      floor_minor: floorMinor,
      currency: "USD",
      lead_minutes: 0,
      escrow: true,
    }),
  });
  if (response.status !== 204) {
    throw new Error(
      `escrow listing (${handle}) answered ${response.status}: ${await response.text()}`,
    );
  }
}

/**
 * Every view link matched by `selector` opens a view whose panel really renders — and there are
 * `expected` of them.
 *
 * The count is the assertion's control and it is the whole point: with zero links, "every link
 * resolves" is vacuously true.
 *
 * The CHECK fits a dashboard that shows one panel at a time. Resolving a `#dash-x` fragment
 * against the DOM would not do, because a fragment with no target still sets `location.hash`
 * and so looks like it worked. A `?view=` link cannot be checked that way at all — the panel it
 * names is deliberately not on the page until you follow it — so this follows each one and asserts
 * the panel ARRIVED. That is strictly stronger than the fragment version: it proves the
 * destination renders, not merely that some element carries that id.
 *
 * It returns the page to where it started, so a caller can keep using the flow it was in.
 */
async function expectViewLinksResolve(page: Page, selector: string, expected: number) {
  const links = page.locator(selector);
  await expect(links).toHaveCount(expected);
  const started = page.url();
  const hrefs = await links.evaluateAll((nodes) =>
    nodes.map((node) => node.getAttribute("href") ?? ""),
  );
  for (const href of hrefs) {
    expect(href).toMatch(/^\?view=/);
    await page.goto(`/dashboard${href}`);
    await expect(page.locator(`#dash-${href.slice("?view=".length)}`)).toBeVisible();
  }
  await page.goto(started);
}

/** The same shape `buy-now.spec.ts` pins for a rendered slot range: concrete datetimes, UTC. */
const SLOT_RANGE =
  /^\d{4}-\d{2}-\d{2} \d{2}:\d{2}(–\d{2}:\d{2} UTC|.*→ \d{4}-\d{2}-\d{2} \d{2}:\d{2} UTC)$/;

test("signed out, /dashboard is a 401 sign-in prompt — never data", async ({ page }) => {
  // A fresh Playwright context carries no cookies, so this IS the signed-out state.
  const response = await page.goto("/dashboard");
  expect(response?.status()).toBe(401);
  await expect(page.locator("main")).toContainText("not signed in");
  // `.first()`: the shell is growing its own session links in a parallel change, and a second
  // `/login` anchor must not turn this into a strict-mode violation.
  await expect(page.locator('a[href="/login"]').first()).toBeVisible();
  // The absence assertions with their control above: the prompt rendered, the data did not.
  await expect(page.locator("[data-dash-email]")).toHaveCount(0);
  await expect(page.locator("[data-dash-sell]")).toHaveCount(0);
});

test("the seller journey: claim, list with escrow, pause, resume, sell", async ({
  page,
  context,
  request,
}) => {
  const email = `${uniqueHandle("dash")}@example.test`;
  const token = await apiSession(email);
  await context.addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);

  // Signed in: the dashboard knows who I am. The email is in the page header, which sits above
  // the view and is therefore on every one of them.
  await gotoDashboard(page);
  await expect(page.locator("[data-dash-email]")).toHaveText(email);

  // Claim a handle through the page's form; the header flips to the selling identity. The claim
  // form is its own view now — it is the panel that disappears once the handle exists, so it is
  // reached from the overview's checklist rather than from a sidebar entry that would vanish.
  const handle = uniqueHandle("dash-sell");
  await gotoDashboard(page, "claim");
  await page.fill("#claim-handle", handle);
  await page.getByRole("button", { name: "Claim" }).click();
  await expect(page.locator(`.canvas a[href="/@${handle}"]`).first()).toBeVisible();

  // Create the listing through the form: $70/hour, escrow ON. Dollars are typed as dollars —
  // the page owns the one conversion to minor units.
  await gotoDashboard(page, "sell");
  await page.selectOption("#listing-block", { label: "1 hour" });
  await page.fill("#listing-floor", "70");
  await page.check('input[name="escrow"]');
  await page.getByRole("button", { name: "Create listing" }).click();

  // The SELL panel now shows the live market state — including the concrete next-slot datetime
  // (D36 applies to the seller too), and the floor as money.
  await expect(page.locator('[data-dash-mode="buy_now"]')).toBeVisible();
  const slotFact = page.locator("[data-dash-slot]");
  await expect(slotFact).toBeVisible();
  expect((await slotFact.textContent()) ?? "").toMatch(SLOT_RANGE);
  await expect(page.locator("[data-dash-sell]")).toContainText("$70.00");

  // The public page now serves a market for this handle.
  const pub = await request.get(`${E2E_WEB}/@${handle}`);
  expect(pub.ok()).toBe(true);
  expect(await pub.text()).toContain("data-market");

  // Pause through the toggle: the dashboard reflects it, and so does the PUBLIC market — the
  // toggle is only real if the surface buyers see changes.
  await page.getByRole("button", { name: "Pause selling" }).click();
  await expect(page.locator('[data-dash-mode="paused"]')).toBeVisible();
  const paused = await request.get(`${E2E_WEB}/@${handle}`);
  expect(await paused.text()).toContain('data-mode="paused"');

  // Resume — a paused market rejects every bid, and the next step needs a sale.
  await page.getByRole("button", { name: "Resume selling" }).click();
  await expect(page.locator('[data-dash-mode="buy_now"]')).toBeVisible();

  // A guest buys the slot at the floor. Escrow was ON, so the money captures now and settles
  // through the release gate.
  const won = await accountBid(handle, {
    as: "buyer",
    amountMinor: 7000,
    idempotencyKey: uniqueHandle("dash-key"),
  });
  expect(won.outcome).toBe("won");
  expect(won.escrow).toBe(true);

  // The sale lands under SALES: buyer, money, and the escrow's silence deadline disclosed.
  // Its own view now — and `page.reload()` below keeps the `?view=sales` URL, so the retry loop
  // reloads the sales panel rather than bouncing back to the overview on every attempt.
  await gotoDashboard(page, "sales");
  const sales = page.locator("[data-dash-sales]");
  // `place_bid` commits the won sale inside its own transaction (market.rs), so it is in the DB
  // the moment `accountBid` returned above. Two separate things can still race a loaded CI stack,
  // so wait on each in turn rather than a single reload that couples them: first the authoritative
  // overview API reflecting the sale (the exact data the SSR reads), then the SSR reload actually
  // rendering it. Both are bounded, deterministic waits on a condition that already holds -- not a
  // retry of the assertions, which run below against a page guaranteed to carry the sale.
  await expect(async () => {
    const overview = await request.get(`${API}/v1/my/overview`, {
      headers: { "x-ever-now-session": token },
    });
    expect(overview.ok()).toBeTruthy();
    expect(((await overview.json()) as { sales?: unknown[] }).sales?.length ?? 0).toBeGreaterThan(
      0,
    );
  }).toPass({ timeout: 30_000 });
  // The rendered sale has two valid faces here, and the test must not pick one by timing. D86
  // hands the seller the buyer's contact the moment the capture succeeds at the rail, and it is
  // the WORKER that writes that fact (`settlement_once`): this stack runs the real worker against
  // the fake rail, whose capture succeeds at once, so the exchange lands within one worker tick
  // of the bid. A reload before that tick sees the pending notice; one after it sees the contact.
  // Both are the sale, rendered. Asserting the pending face alone raced the worker and lost
  // whenever its tick came first -- and every longer wait only gave it more room to.
  const buyerFact = sales.locator("[data-buyer-pending], [data-buyer-contact]").first();
  await expect(async () => {
    await page.reload();
    await expect(buyerFact).toBeVisible({ timeout: 2_000 });
  }).toPass({ timeout: 15_000 });
  // 🛑 **D86 sets this assertion.** It does not require the buyer's account id to be PRESENT
  // in `data-buyer`, whatever the argument that the visible column had stopped printing a ULID as a
  // name and the fact should stay "in the markup for anything reading it". D86 consequence 1
  // rules that an internal identifier shown to a user is a leak *whatever else is displayed
  // beside it* — an attribute included. The id is now absent from the payload and from the
  // markup, and the seller's real handle on the trade is the contact they are given at
  // settlement (`notify-d86.spec.ts` covers that half).
  const buyerId = await bidderAccountId("buyer", handle);
  await expect(sales).not.toContainText(buyerId);
  await expect(page.locator(`[data-buyer="${buyerId}"]`)).toHaveCount(0);
  // Whichever face the row wears, the seller is told something REAL about the buyer -- when the
  // details arrive, or the details themselves -- and never a blank cell (D86 consequences 1, 6).
  await expect(buyerFact).toBeVisible();
  // **The control.** Every assertion above is true of a page that rendered no sale at all. The
  // money and the escrow deadline the seller IS entitled to must be in the same panel.
  await expect(sales).toContainText("$70.00");
  await expect(sales).toContainText("silence releases at");
});

/**
 * 🔴 Review A7 / D43 rule 1: a pause pressed while an auction is open is REAL but PENDING, and
 * the seller must be told so.
 *
 * The ruling forbids a pause from cancelling a live auction with standing bids, so the API
 * answers 204, the listing flag flips, and the market mode correctly stays `auction`. Keyed on
 * the mode alone — which this panel was — the button went on reading "Pause selling" over a
 * hidden field posting `paused=true` again: a control that had been pressed, had worked, and
 * looked untouched, on the one screen where the seller is deciding whether to stop selling.
 */
test("pausing mid-auction says WHEN it takes effect, and offers the resume", async ({
  page,
  context,
  request,
}) => {
  const handle = uniqueHandle("dash-pause");
  const token = await sellerSession(handle);
  await context.addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);
  await putListing(handle, { blockMinutes: 60, floorMinor: 6000 }, token);
  // A buy-now purchase takes the idle slot and opens the auction on the next one — the honest
  // way to get a round with money committed to it.
  const won = await accountBid(handle, {
    as: "pause-buyer",
    amountMinor: 6000,
    idempotencyKey: uniqueHandle("dash-pause-k"),
  });
  expect(won.outcome).toBe("won");

  await gotoDashboard(page, "sell");
  // The CONTROL, before anything is pressed: an open round, nobody pausing, nothing said.
  await expect(page.locator('[data-dash-mode="auction"]')).toBeVisible();
  await expect(page.locator("[data-dash-pause]")).toHaveText("Pause selling");
  await expect(page.locator("[data-dash-pause-pending]")).toHaveCount(0);

  await page.locator("[data-dash-pause]").click();

  // The round is untouched — D43.1 forbids a pause from reaching a commitment…
  await expect(page.locator('[data-dash-mode="auction"]')).toBeVisible();
  // …and the panel now says so, instead of looking exactly as it did a moment ago.
  const pending = page.locator("[data-dash-pause-pending]");
  await expect(pending).toBeVisible();
  await expect(pending).toContainText("takes effect when the current auction closes");
  await expect(pending).toHaveAttribute("role", "status");
  // The button is the way back out, in one click (D43: "one click, both ways").
  await expect(page.locator("[data-dash-pause]")).toHaveText("Resume selling");

  // And the buyer-facing surface says it too, without refusing the bids the round still takes.
  const publicPage = await (await request.get(`${E2E_WEB}/@${handle}`)).text();
  expect(publicPage).toContain("pausing takes effect when the current auction closes");
  expect(
    publicPage,
    "the open round still accepts bids — the pause may not cancel a commitment",
  ).toContain("data-bid-form");
});

test("the overview is a checklist until something happens, then it is the figures", async ({
  page,
  context,
}) => {
  const email = `${uniqueHandle("dash-ov")}@example.test`;
  const token = await apiSession(email);
  await context.addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);

  // A signed-in account with nothing on it: the overview must be the setup list, not a grid of
  // zeroes. Both halves are asserted — the presence of one and the ABSENCE of the other — because
  // "the checklist rendered" would also be true of a page that rendered both.
  await gotoDashboard(page);
  await expect(page.locator("[data-dash-checklist]")).toBeVisible();
  await expect(page.locator("[data-dash-summary]")).toHaveCount(0);
  await expect(page.locator('[data-checklist-key="handle"]')).toHaveAttribute(
    "data-checklist-done",
    "no",
  );
  // Every link the checklist offers opens a view that renders. Before a handle exists the seller
  // panels do not, so four of the five steps deliberately carry NO link — and the one that does
  // must work. The count is this loop's control: with zero links "every link resolves" is
  // vacuously true.
  await expectViewLinksResolve(page, ".dash-checklist a[href^='?view=']", 1);

  // Claim and list. Both boxes tick — and the overview is STILL the checklist, because a listing
  // is an intention rather than an event and there is nothing yet to summarise.
  const handle = uniqueHandle("dash-ov");
  await gotoDashboard(page, "claim");
  await page.fill("#claim-handle", handle);
  await page.getByRole("button", { name: "Claim" }).click();
  await expect(page.locator(`.canvas a[href="/@${handle}"]`).first()).toBeVisible();
  await gotoDashboard(page, "sell");
  await page.selectOption("#listing-block", { label: "1 hour" });
  await page.fill("#listing-floor", "70");
  await page.getByRole("button", { name: "Create listing" }).click();
  await expect(page.locator('[data-dash-mode="buy_now"]')).toBeVisible();
  // Back to the overview to read the checklist: it is the overview's panel, and the listing form
  // above is a different view entirely now.
  await gotoDashboard(page);
  await expect(page.locator('[data-checklist-key="handle"]')).toHaveAttribute(
    "data-checklist-done",
    "yes",
  );
  await expect(page.locator('[data-checklist-key="listing"]')).toHaveAttribute(
    "data-checklist-done",
    "yes",
  );
  await expect(page.locator("[data-dash-summary]")).toHaveCount(0);

  // A real sale — the first thing that has actually HAPPENED to this account.
  const won = await accountBid(handle, {
    as: "ov-buyer",
    amountMinor: 7000,
    idempotencyKey: uniqueHandle("dash-ov-key"),
  });
  expect(won.outcome).toBe("won");

  // Now the figures replace the checklist. The tile reads the slot's real length (a 1-hour block),
  // and the activity row names the side, the counterparty and the money — off the same payload the
  // sales table below renders, so the two cannot disagree.
  await page.reload();
  await expect(page.locator("[data-dash-summary]")).toBeVisible();
  await expect(page.locator("[data-dash-checklist]")).toHaveCount(0);
  await expect(page.locator('[data-dash-stat="time-sold"] [data-value]')).toHaveText("1h");
  await expect(page.locator('[data-dash-stat="time-sold"]')).toContainText("across 1 sale");
  const activity = page.locator('[data-dash-activity] li[data-activity-side="sold"]');
  await expect(activity).toHaveCount(1);
  // The counterparty of a SALE is a buyer, and before settlement the seller is entitled to know
  // nothing about them — so the row says the ROLE and carries no anchor. The "Open" link beside
  // it is the row's own and is asserted separately below, so this absence is scoped to the
  // counterparty span rather than to the row.
  //
  // 🛑 **D86 sets the middle assertion.** It does not require the buyer's account id to be
  // PRESENT in `data-counterparty`, whatever the argument that the visible words had stopped printing
  // a ULID as a name. D86 consequence 1 rules that an internal identifier shown to a user is a
  // leak whatever else is displayed beside it, attributes included. The counterparty on a sale is
  // now the buyer's HANDLE once settlement has disclosed one, and empty until then.
  const buyerId = await bidderAccountId("ov-buyer", handle);
  const who = activity.locator(".dash-activity-what");
  await expect(who).toHaveText("Sold 1h to a buyer");
  await expect(who).toHaveAttribute("data-counterparty", "");
  await expect(page.locator(`[data-counterparty="${buyerId}"]`)).toHaveCount(0);
  await expect(who.locator("a")).toHaveCount(0);
  // The control for that absence: this row DOES render an anchor — its "Open" jump — so the
  // zero above is the counterparty being unlinked, not links failing to render at all.
  await expect(activity.getByRole("link", { name: "Open" })).toHaveCount(1);
  await expect(activity).toContainText("$70.00");
});

test("every entry in the sidebar opens a dashboard view that renders", async ({
  page,
  context,
}) => {
  const email = `${uniqueHandle("dash-nav")}@example.test`;
  const token = await apiSession(email);
  await context.addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);
  const handle = uniqueHandle("dash-nav");
  await gotoDashboard(page, "claim");
  await page.fill("#claim-handle", handle);
  await page.getByRole("button", { name: "Claim" }).click();
  await expect(page.locator(`.canvas a[href="/@${handle}"]`).first()).toBeVisible();

  // The roadmap's second acceptance clause — "all child sections are reachable" — re-proved
  // against the surface that now does the reaching. The dashboard shows ONE panel at a time
  // and the app's sidebar switches between them, so this walks the real
  // sidebar: click each entry and require the panel it names to appear.
  //
  // Clicking rather than visiting the href is deliberate here, and this is the ONE spec that
  // should: everywhere else the sidebar is scaffolding, but this test IS the claim that it
  // works. A href that is right while the link is unclickable would pass a URL-visiting version.
  // The market's rows beside them leave the dashboard; `app-shell.spec.ts` holds those.
  const rail = page.locator('.side-nav a[href^="/dashboard"]');
  const labels = await rail.evaluateAll((nodes) => nodes.map((node) => node.textContent ?? ""));
  // Twelve: the nine views plus Workspace, Settings and Preferences, which keep their own pages.
  // The count is the control: "every entry resolves" is vacuously true of a sidebar with no entries,
  // and a sidebar that silently lost one would still pass the loop below.
  expect(labels).toHaveLength(12);

  for (const [index, label] of labels.entries()) {
    const href = await rail.nth(index).getAttribute("href");
    await rail.nth(index).click();
    // Settings, Workspace and Preferences are real pages rather than views, so they are the entries
    // that leave /dashboard.
    if (/^\/dashboard\/(settings|workspace|preferences)$/.test(href ?? "")) {
      await expect(page).toHaveURL(`${E2E_WEB}${href}`);
      await expect(page.locator("h1").first()).toBeVisible();
      await gotoDashboard(page);
      continue;
    }
    const view = new URL(href ?? "", E2E_WEB).searchParams.get("view") ?? "overview";
    await expect(page.locator(`#dash-${view}`), `${label} → #dash-${view}`).toBeVisible();
    // …and the rail says where you are. A view that rendered without its entry going current
    // would leave the reader with no way to tell which of ten pages they are on.
    await expect(rail.nth(index)).toHaveAttribute("aria-current", "page");
  }
});

test("the buyer's release gate: a pending escrow purchase asks the ruled question; Confirm releases", async ({
  page,
  context,
}) => {
  const email = `${uniqueHandle("dash-buy")}@example.test`;
  const token = await apiSession(email);
  await context.addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);
  // Naming the bidder needs no `whoAmI`: `sessionBid` bids AS this token, so the account id is
  // decided by the session rather than passed in and hoped for.

  // An escrow seller exists; this account buys their slot AS ITS ACCOUNT ID — the identity the
  // dashboard's purchases key on (my.rs's identity seam).
  const seller = uniqueHandle("dash-esc");
  // The SELLER’s session, not `token` — that one belongs to the buying account a few lines up,
  // and this route checks who owns the handle being listed.
  await putEscrowListing(seller, 6000, await sellerSession(seller));
  // As the buying account itself — this spec then asserts that THIS account sees the gate on its
  // own dashboard, so a bid from any other identity would be testing somebody else’s purchase.
  const won = await sessionBid(token, seller, {
    amountMinor: 6000,
    idempotencyKey: uniqueHandle("gate-key"),
  });
  expect(won.outcome).toBe("won");

  // 🔑 BEFORE THE SLOT ENDS THERE IS NOTHING TO ANSWER, and the row must not pretend otherwise.
  //
  // This is the control for the gate assertions further down. With spec 015 FR032's clock gate
  // in the API, a row that offered **Confirm** from the moment the buyer paid would answer `409`
  // and render the problem document into the panel — a raw `{"code":"invalid", …}` beside a
  // sentence asking whether an hour that had not happened had been given. A dead control that
  // fails in JSON is worse than no control, so `refusalState` withholds it until `end_at`.
  await gotoDashboard(page, "purchases");
  const purchases = page.locator("[data-dash-purchases]");
  await expect(purchases.getByRole("button", { name: "Confirm" })).toHaveCount(0);
  await expect(purchases).not.toContainText(`Did ${seller} give you the time you bought?`);
  // The row still tells the buyer the refusal exists — BEFORE it opens, which is the whole
  // reason that sentence is written there. This is the control: the panel IS rendering this
  // purchase, so the two absences above are the gate being shut rather than an empty panel.
  await expect(purchases).toContainText("you can tell us");

  // Now move the hour into the past, because it has to have HAPPENED before the buyer can
  // answer for it — and this listing is `lead_minutes: 0`, so the won slot starts at the moment
  // of the bid.
  //
  // Moved by SQL, the same escape hatch `won-slot.spec.ts` and `money-truth.spec.ts` use: a
  // booked hour cannot be waited through, and nothing else about the sale is faked. Ended 30
  // minutes ago puts it squarely inside the buyer's 2-hour refusal window (D79), so the gate is
  // still the reader's to answer — which is the state the rest of this test is about.
  const [slot] = await sql<{ id: string }>(
    "SELECT id FROM p_auction.slot WHERE seller = $1 ORDER BY start_at DESC LIMIT 1",
    [seller],
  );
  expect(slot, "the won slot exists to be backdated").toBeTruthy();
  // The `expect` above has already thrown if that query came back empty; this narrows the row so
  // the UPDATE below cannot run with an undefined id — Postgres would then match no slot at all,
  // back-date nothing, and every gate assertion after it would be read off an hour still in the
  // future, failing for a reason that has nothing to do with the gate.
  if (!slot) throw new Error(`no slot row for seller ${seller}: the won hour was never written`);
  await sql(
    `UPDATE p_auction.slot SET start_at = now() - interval '90 minutes',
            end_at = now() - interval '30 minutes' WHERE id = $1`,
    [slot.id],
  );

  // The purchase now renders the release gate: the ruled wording exactly (D40 — did this
  // HAPPEN, never "was this good"), and the seller linked.
  await gotoDashboard(page, "purchases");
  await expect(purchases).toContainText(`Did ${seller} give you the time you bought?`);
  await expect(purchases.locator(`a[href="/@${seller}"]`)).toBeVisible();

  // Confirm releases: after the action the page shows the refreshed state — the gate is gone
  // because the release_state is now "released", not because the click hoped so.
  await page.getByRole("button", { name: "Confirm" }).click();
  await expect(purchases).toContainText("released");
  await expect(purchases.getByRole("button", { name: "Confirm" })).toHaveCount(0);
});

/**
 * D79’s window has two edges and they belong to DIFFERENT controls.
 *
 * The gate has an opening edge, because time that has not happened can be neither confirmed nor
 * refused. The closing edge is not symmetrical, and the API says so in its own
 * words: `confirm_release`’s "closing edge deliberately stays open to a confirmation, because a
 * buyer saying ‘yes, I got it’ after the deadline is agreeing with what already happened", while
 * `dispute_release` refuses once `now > closes` — "the window to tell us the time was not given
 * closed at …".
 *
 * One state for both controls would, past the close, go on offering a **Dispute** the API answers
 * 409 to — the same dead control the opening edge keeps off the other end of the window, and the
 * reason a shared state is the wrong shape for two independent rules.
 *
 * Both controls are asserted PRESENT inside the window first, with the same locators used for
 * the absences afterwards. Without that, "no Dispute button" is equally true of a page that
 * failed to render the purchase at all.
 */
test("past the window, the gate keeps Confirm and drops Dispute", async ({ page, context }) => {
  const email = `${uniqueHandle("dash-edge")}@example.test`;
  const token = await apiSession(email);
  await context.addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);

  const seller = uniqueHandle("edge-esc");
  await putEscrowListing(seller, 6000, await sellerSession(seller));
  const won = await sessionBid(token, seller, {
    amountMinor: 6000,
    idempotencyKey: uniqueHandle("edge-key"),
  });
  expect(won.outcome).toBe("won");

  const [slot] = await sql<{ id: string }>(
    "SELECT id FROM p_auction.slot WHERE seller = $1 ORDER BY start_at DESC LIMIT 1",
    [seller],
  );
  expect(slot, "the won slot exists to be moved").toBeTruthy();
  // The same narrowing the first backdated slot in this file gets, and for the same reason: the
  // `expect` above has already thrown if the query came back empty, but it does not narrow the
  // type, so the three UPDATEs below would be free to run with an undefined id. Postgres would
  // then match no slot, move nothing, and every window assertion after it would be read off a
  // slot still sitting in the future — failing for a reason with nothing to do with the window.
  if (!slot) throw new Error(`no slot row for seller ${seller}: the won hour was never written`);

  const purchases = page.locator("[data-dash-purchases]");
  const confirm = purchases.getByRole("button", { name: "Confirm" });
  const dispute = purchases.getByRole("button", { name: "Dispute" });

  // ---- INSIDE the window: both controls. This is the control for the two absences below.
  //
  // `release_at` is moved with the slot, not left where the purchase wrote it: it IS the close
  // on this lane. `my.rs::refusal_closes_at` returns the stored `release_at` verbatim when there
  // is one and `end + release_window(block)` otherwise, and `service::dispute_release` compares
  // against that same expression — "the two agree by construction on the escrow lane". Moving
  // `end_at` alone would leave a row whose window closed before its slot ended.
  await sql(
    `UPDATE p_auction.slot
        SET start_at = now() - interval '90 minutes',
            end_at = now() - interval '30 minutes',
            release_at = now() + interval '90 minutes'
      WHERE id = $1`,
    [slot.id],
  );
  await gotoDashboard(page, "purchases");
  await expect(purchases).toContainText(`Did ${seller} give you the time you bought?`);
  await expect(confirm, "inside the window the buyer may confirm").toHaveCount(1);
  await expect(dispute, "inside the window the buyer may refuse").toHaveCount(1);
  // The escrowed buyer is TOLD when their right to refuse ends. Gating that sentence on the
  // ordinary lane only would leave the one buyer whose money is actually being held the one never
  // given the deadline.
  await expect(purchases).toContainText("to tell us. After that the sale stands");

  // ---- PAST the close: the right to refuse has ended; agreeing has not.
  await sql(`UPDATE p_auction.slot SET release_at = now() - interval '10 minutes' WHERE id = $1`, [
    slot.id,
  ]);
  await gotoDashboard(page, "purchases");

  // The POSITIVE half first — it is what makes the negative half mean anything. Confirm has no
  // closing edge at the API, so it must survive; if the row had simply stopped rendering, this
  // fails here rather than passing silently below.
  await expect(confirm, "Confirm has no closing edge — it must survive").toHaveCount(1);
  await expect(dispute, "Dispute must not be offered after its window closed").toHaveCount(0);

  // And the row does not pretend the deadline is still ahead of the reader.
  await expect(purchases).not.toContainText("to tell us. After that the sale stands");
  // …and neither deadline sentence outlives its deadline. This one is a SEPARATE render path
  // (it reads release_at, not the control), so asserting only the line above would leave half
  // the row still promising a deadline that had passed.
  await expect(purchases).not.toContainText("silence releases the money at");
});

/**
 * The page says when its picture was taken, and the instant is the SERVER's.
 *
 * Every other number on this page is a fact about somebody's money — an open round, a refusal
 * window still running, a balance inside its payout guard — and without a stamp the page gives a
 * reader no way to tell a fresh render from one a browser had been holding. Spec 017 FR-002 asks
 * for the stamp and FR-007 asks the page to show it.
 *
 * The assertion that matters is the second one: the rendered text is derived from the machine
 * readable `data-as-of`, so a page that printed the BROWSER's clock while carrying the server's
 * attribute would fail here. The clock skew between a Playwright worker and the API is small
 * enough that a naive "is it about now" check would pass for either, which is exactly why this
 * compares the two values to each other instead.
 */
test("the dashboard states when its picture was taken, from the server's clock", async ({
  page,
  context,
}) => {
  const email = `${uniqueHandle("dash-asof")}@example.test`;
  const token = await apiSession(email);
  await context.addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);
  await gotoDashboard(page);

  const stamp = page.locator("[data-as-of]").first();
  await expect(stamp).toBeVisible();

  const iso = await stamp.getAttribute("data-as-of");
  expect(iso, "the server's instant reaches the markup").toBeTruthy();
  const parsed = Date.parse(String(iso));
  expect(Number.isNaN(parsed), `data-as-of is not a date: ${iso}`).toBe(false);

  // The rendered words ARE that instant, to the minute, in the zone the server stated it in.
  // `utcStamp`'s shape: "YYYY-MM-DD HH:MM UTC".
  const expected = `${String(iso).slice(0, 10)} ${String(iso).slice(11, 16)} UTC`;
  await expect(stamp).toHaveText(`As of ${expected}`);

  // And it is a real read of the moment, not a build-time constant: within ten minutes of now.
  expect(Math.abs(Date.now() - parsed)).toBeLessThan(10 * 60 * 1000);
});

/**
 * **A capped panel says how much it is a page of.**
 *
 * Sales, Purchases and Bids are capped at fifty rows by `crates/api/src/my.rs::PANEL_LIMIT` and
 * said nothing about it: a seller with more than fifty sales counted fifty on their own dashboard
 * and had no way to learn from the page that the rest existed. Their own money history,
 * understated, with no signal that it was.
 *
 * The rows are written with SQL because the question is what the PAGE says for a given database
 * state, and driving fifty-one real sales through the auction would test the auction. The shape is
 * `board-views.spec.ts`'s `deliveredHour` — a row the product actually writes.
 */
test("a seller past the panel cap is told how many sales there really are", async ({
  page,
  context,
}) => {
  const handle = uniqueHandle("dash-cap");
  const token = await apiSession(`${handle}@example.test`);
  // Claimed on the session this test holds. `sellerSession` would mint a SECOND account and claim
  // the handle there, and the dashboard under test reads the cookie's account — the handle would
  // belong to somebody else and the sales panel would be empty.
  await claimHandle(token, handle);
  await context.addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);
  // A slot's seller is a foreign key into `listing`, so the seller has to be ON the market before
  // a sale can exist — which is true of the real lane too. Signed with the token this test holds,
  // for the same reason the claim above is.
  await putListing(handle, {}, token);

  // One past the cap — the boundary where a flag derived from `rows.length === limit` alone
  // would be right for the wrong reason.
  for (let index = 0; index < 51; index += 1) {
    await sql(
      `INSERT INTO p_auction.slot
         (id, seller, buyer, amount_minor, currency, start_at, end_at, status, release_state,
          settled_at)
       VALUES ($1, $2, 'cap-buyer', 9000, 'USD',
               now() - ($3 || ' hours')::interval, now() - ($4 || ' hours')::interval,
               'done', 'none', now() - interval '1 hour')`,
      [
        `slot-${index}-${Math.random().toString(36).slice(2)}-${Date.now().toString(36)}`,
        handle,
        String(index + 2),
        String(index + 1),
      ],
    );
  }

  await gotoDashboard(page, "sales");
  const ceiling = page.locator("[data-dash-sales] [data-panel-ceiling]");
  await expect(ceiling).toHaveCount(1);
  // Both numbers, because "there are more" is a different sentence from "there are 51" — and only
  // the second lets a seller tell a nearly-complete page from a third of their history.
  await expect(ceiling).toContainText("50");
  await expect(ceiling).toContainText("51");
  // The control, on the same page: the panels that are NOT capped say nothing, so the note means
  // something when it appears. This account has bought nothing and bid on nothing.
  await expect(page.locator("[data-dash-sales] li").first()).toBeVisible();
  await gotoDashboard(page, "purchases");
  await expect(page.locator("[data-dash-purchases] [data-panel-ceiling]")).toHaveCount(0);

  // ── and the fifty-first sale is reachable ──────────────────────────────────────────────────
  //
  // The count above tells a seller the size of a room; this is the door. Followed as a LINK,
  // because that is what the page offers and because the dashboard's paging has to work for a
  // reader who is not running the framework.
  await gotoDashboard(page, "sales");
  const firstIds = await page
    .locator("[data-dash-sales] li[data-sale]")
    .evaluateAll((nodes) => nodes.map((node) => node.getAttribute("data-sale") ?? ""));
  expect(firstIds).toHaveLength(50);
  await page.locator("[data-dash-sales] [data-panel-older]").click();
  await expect(page.locator("[data-dash-sales] li[data-sale]")).toHaveCount(1);
  const secondIds = await page
    .locator("[data-dash-sales] li[data-sale]")
    .evaluateAll((nodes) => nodes.map((node) => node.getAttribute("data-sale") ?? ""));
  // Tiling, end to end: fifty-one distinct sales across two pages, none repeated, none lost.
  expect(new Set([...firstIds, ...secondIds]).size).toBe(51);
  // The last page offers no "show older" — a link to an empty page is a dead end wearing a
  // control — and does offer the way back, which is the half that keeps a paged panel from being
  // a corridor.
  await expect(page.locator("[data-dash-sales] [data-panel-older]")).toHaveCount(0);
  await page.locator("[data-dash-sales] [data-panel-newest]").click();
  await expect(page.locator("[data-dash-sales] li[data-sale]")).toHaveCount(50);
  // And back where it started: the first page carries no "back to newest", because it is there.
  await expect(page.locator("[data-dash-sales] [data-panel-newest]")).toHaveCount(0);
});

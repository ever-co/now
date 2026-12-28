// SPDX-License-Identifier: Apache-2.0
/**
 * `/dashboard/settings` on the real stack (spec 017 US3, ab-003; D44/D47/D50).
 *
 * Four properties, and the reason each is an e2e rather than a unit test is the same: the page's
 * whole job is to render a verdict the SERVER reached. A unit test with a fixture matrix would be
 * asserting about the fixture. What has to be true is that a real seller, with a real rate, gets a
 * real ladder — and that deleting the `disabled` attribute in the DOM gets them nowhere.
 *
 *  1. Every sub-minimum rung is greyed, with the ONE fixed reason (D50).
 *  2. Saving lands the seller "listed, not auctioned" until a bid opens a round (D47).
 *  3. A term a running round froze is locked in the UI **and refused by the API** — the control
 *     for this spec, run by tampering with the page rather than by asking politely.
 *  4. Every control explains what it decides (D44).
 */

import { expect, test } from "@playwright/test";
import { API, getMarket, putListing, sellerSession, signInBrowser, uniqueHandle } from "./helpers";

/** The exact sentence D50 requires — one reason, on every greyed rung. */
const ONE_REASON = "needs a higher rate to reach the $5.00 minimum sale";

/**
 * Declare a seller kind (D54) through the profile editor, because the ladder is the KIND's ladder
 * (D50 §1, D89): a human is shown 15 min → month, an agent 6 min → day. A seller who never saves a
 * profile reads as `human`, which is the narrower list.
 */
async function setKind(token: string, kind: "human" | "agent"): Promise<void> {
  const response = await fetch(`${API}/v1/my/profile`, {
    method: "PUT",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({ kind, links: [] }),
  });
  if (response.status !== 200) {
    throw new Error(`setKind(${kind}) answered ${response.status}: ${await response.text()}`);
  }
}

test("every sub-minimum rung is greyed with the one reason, and a higher rate opens them", async ({
  page,
  context,
}) => {
  const handle = uniqueHandle("rungs");
  await signInBrowser(context, handle);
  const token = await sellerSession(handle);
  // An AGENT, because the band under test runs 6 min → day: the six-minute rung exists on this
  // ladder and on no human's (D50.5, D89). A human seller is covered by the kind test below.
  await setKind(token, "agent");
  // $5.00 for an hour: the rate is exactly the minimum sale per hour, so nothing shorter than an
  // hour can reach it and everything an hour or longer can.
  await putListing(handle, { blockMinutes: 60, floorMinor: 500 }, token);

  await page.goto("/dashboard/settings");
  await expect(page.locator("[data-ladder]")).toBeVisible();

  for (const minutes of [6, 15, 30]) {
    const rung = page.locator(`[data-rung="${minutes}"]`);
    await expect(rung).toHaveAttribute("data-available", "no");
    // Verbatim, and the SAME sentence on each — a different reason per rung is a formula in
    // disguise, which is what D50 replaced.
    await expect(rung.locator("[data-rung-reason]")).toHaveText(ONE_REASON);
    // The control is disabled too, so the greying is not merely decorative.
    await expect(rung.locator("input[type=radio]")).toBeDisabled();
  }
  for (const minutes of [60, 480]) {
    const rung = page.locator(`[data-rung="${minutes}"]`);
    await expect(rung).toHaveAttribute("data-available", "yes");
    await expect(rung.locator("[data-rung-reason]")).toHaveCount(0);
    // 🔑 And it is SELECTABLE. Without this the whole test passes against a ladder whose every
    // radio is disabled — a seller who cannot pick any block at all would be "correctly greyed".
    await expect(rung.locator("input[type=radio]")).toBeEnabled();
  }

  // THE CONTROL. Ten times the rate and the ladder opens. Without it, a page that greyed
  // everything — or a server that always says "no" — would pass everything above.
  await putListing(handle, { blockMinutes: 60, floorMinor: 5_000 }, token);
  await page.reload();
  for (const minutes of [6, 15, 30]) {
    const rung = page.locator(`[data-rung="${minutes}"]`);
    await expect(rung).toHaveAttribute("data-available", "yes");
    await expect(rung.locator("input[type=radio]")).toBeEnabled();
  }
  await expect(page.locator("[data-rung-reason]")).toHaveCount(0);
});

test("saving lands the seller listed, not auctioned, until a bid opens a round", async ({
  page,
  context,
}) => {
  const handle = uniqueHandle("d47");
  await signInBrowser(context, handle);
  const token = await sellerSession(handle);
  await putListing(handle, { blockMinutes: 60, floorMinor: 5_000 }, token);

  await page.goto("/dashboard/settings");

  // 🔑 SAVE THROUGH THE PAGE, not through the API. Everything below is a claim about what a
  // seller who fills this form in gets, and a spec that reached for `putListing()` would be
  // asserting about the API the API's own tests already cover — while a form that posted the
  // wrong field names, or no field names, sailed through every gate. So: pick a different rung,
  // change the floor, press Save, and read the result back.
  await page.locator('[data-rung="30"] input[type=radio]').check();
  await page.locator("#settings-floor").fill("60");
  await page.locator("#settings-lead").fill("10");
  await page.locator("[data-save-terms]").click();
  // 🔑 THE POSITIVE SIGNAL FIRST. The ladder re-renders from the server's own matrix, so a checked
  // 30-minute rung is proof the save round-tripped. It has to be asserted BEFORE the error channel,
  // because `toHaveCount(0)` passes instantly against a page that has not finished submitting.
  // With the two the other way round this spec stays green while the form's field name and the
  // server's `form.get(...)` disagree, and every save answers "pick a block from the ladder" and
  // writes nothing.
  await expect(page.locator('[data-rung="30"] input[type=radio]')).toBeChecked();
  // And now the absence means something: the page finished, and `data-terms-error` — its own
  // failure channel — is empty.
  await expect(page.locator("[data-terms-error]")).toHaveCount(0);
  await expect(page.locator("#settings-floor")).toHaveValue("60");
  await expect(page.locator("#settings-lead")).toHaveValue("10");

  // And the SERVER has the seller's new terms, which is what "saved" has to mean. The public
  // market endpoint is the reader, not the settings payload the page just rendered: a page that
  // echoed its own form back would satisfy the assertions above and have written nothing.
  const saved = await getMarket(handle);
  expect(saved.block_nanos).toBe(30 * 60 * 1_000_000_000);
  expect(saved.floor_minor).toBe(6_000);

  const state = page.locator("[data-sale-state]");
  await expect(state).toHaveAttribute("data-sale-state", "listed_not_auctioned");
  // The words matter as much as the state name: D47's shape is "listed, ranked and linked — not
  // auctioned", and a seller reading this page must learn that their page is live.
  await expect(state).toContainText("Listed, not auctioned");
  await expect(state).toContainText("The first bid opens a round");

  // The public market agrees, which is what makes the page's claim a fact rather than a label it
  // invented for itself. Saving TERMS did not start an auction — that is D47's whole shape.
  const market = await getMarket(handle);
  expect(market.mode).toBe("buy_now");
  expect(market.auction).toBeUndefined();

  // The floor the whole ladder is measured against is stated once, as one number (D55).
  await expect(page.locator("[data-minimum-sale]")).toContainText("5.00");
});

test("a term a running round froze is locked, and DOM tampering does not get past the API", async ({
  page,
  context,
}) => {
  const handle = uniqueHandle("frozen");
  await signInBrowser(context, handle);
  const token = await sellerSession(handle);
  await putListing(handle, { blockMinutes: 60, floorMinor: 5_000 }, token);

  // Control 1: with no round open, the form is live and the terms are editable. A spec that only
  // looked at the locked state could not tell a lock from a page that is always disabled.
  await page.goto("/dashboard/settings");
  await expect(page.locator("[data-sale-state]")).toHaveAttribute(
    "data-sale-state",
    "listed_not_auctioned",
  );
  await expect(page.locator("[data-save-terms]")).toBeEnabled();
  await expect(page.locator("[data-lock=block]")).toHaveCount(0);

  // A buy-now at the floor wins and opens the round for the NEXT slot — people are now bidding on
  // terms they were shown.
  const bidder = await sellerSession(uniqueHandle("bidder"));
  const placed = await fetch(`${API}/v1/sellers/${encodeURIComponent(handle)}/bids`, {
    method: "POST",
    headers: { "content-type": "application/json", "x-ever-now-session": bidder },
    body: JSON.stringify({
      bidder: "",
      amount_minor: 5_000,
      currency: "USD",
      idempotency_key: `e2e-settings-${Date.now()}`,
    }),
  });
  expect(placed.status).toBe(200);

  await page.reload();
  await expect(page.locator("[data-sale-state]")).toHaveAttribute("data-sale-state", "auctioned");
  // Locked, and the lock says why — once, for all four terms, because they are frozen by one
  // cause. The word "round" has to be in it: a lock that said only "locked" leaves the seller
  // guessing which of their own actions did it.
  await expect(page.locator("[data-lock=block]")).toContainText("round");
  await expect(page.locator("#settings-floor")).toBeDisabled();
  await expect(page.locator("[data-save-terms]")).toBeDisabled();

  // Control 3: NOT everything is locked. Pausing rewrites nothing a bidder was shown, so it stays
  // available — which is what makes the lock a statement about the round's terms rather than a
  // page that switches itself off. Pressed, not merely inspected: an enabled button that posts
  // the wrong field name is an enabled button that does nothing, and this page's pause form is
  // its own action (`/dashboard` has a different one).
  await expect(page.locator("#dash-pause button")).toBeEnabled();
  await page.locator("#dash-pause button").click();
  await expect(page.locator("[data-sale-state]")).toHaveAttribute("data-sale-state", "paused");
  // D43: paused stops the NEXT round; the open one still runs to its close, which is why the
  // terms are still locked and the market still says `auction`.
  await expect(page.locator("[data-lock=block]")).toContainText("round");
  // And back again, so "paused" is a verdict the page can leave as well as reach.
  await page.locator("#dash-pause button").click();
  await expect(page.locator("[data-sale-state]")).toHaveAttribute("data-sale-state", "auctioned");

  // 🔑 THE CONTROL THIS SPEC EXISTS FOR. A disabled attribute is a courtesy. Delete it, submit the
  // form the way a tampering seller would, and the API must still refuse — because the rule lives
  // in `refuse_frozen_rewrite`, not in the markup.
  const refused = await page.evaluate(
    // The handle crosses into the browser as an OBJECT, not a one-element tuple: destructuring a
    // tuple types the seller as possibly-absent, and a missing handle would be spelled into the
    // URL as the literal `undefined` — the 409 below would then be a verdict about a seller who
    // does not exist rather than about the frozen round this control exists to prove.
    async ({ seller }) => {
      const response = await fetch(`/v1/sellers/${encodeURIComponent(seller)}/listing`, {
        method: "PUT",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          block_minutes: 30,
          floor_minor: 5_000,
          currency: "USD",
          lead_minutes: 0,
          escrow: false,
        }),
      });
      return { status: response.status, body: await response.text() };
    },
    { seller: handle },
  );
  // 409 CONFLICT — the request is well-formed and the state refuses it. A 401 here would mean the
  // spec proved something about credentials instead.
  expect(refused.status).toBe(409);
  expect(refused.body).toContain("round");

  // And the round really did keep the terms its bidders were shown.
  const market = await getMarket(handle);
  expect(market.mode).toBe("auction");
});

test("every control on the settings page explains what it decides", async ({ page, context }) => {
  const handle = uniqueHandle("d44");
  await signInBrowser(context, handle);
  const token = await sellerSession(handle);
  await putListing(handle, { blockMinutes: 60, floorMinor: 20_000 }, token);
  await page.goto("/dashboard/settings");

  // D44 makes slot size an explained choice at the point of choosing, never a bare `<select>`.
  // The assertion is not "some text exists" — it is that the hour and month rungs say the
  // specific things the ruling wrote down, and that they DIFFER, so one generic sentence
  // repeated seven times fails.
  const hour = await page.locator('[data-rung="60"] .dash-rung-explain').innerText();
  const month = await page.locator('[data-rung="10560"] .dash-rung-explain').innerText();
  expect(hour).toContain("visible");
  expect(hour).toContain("within an hour");
  expect(month).toContain("unavailable");
  expect(hour).not.toEqual(month);

  // Every field carries what it decides and when a change lands (spec 017 FR-023).
  for (const key of ["block", "floor", "lead", "escrow", "paused"]) {
    const explain = page.locator(`[data-explain="${key}"]`);
    await expect(explain).toBeVisible();
    expect((await explain.innerText()).trim().length).toBeGreaterThan(20);
    await expect(page.locator(`[data-effective="${key}"]`)).toContainText("Takes effect");
  }

  // The one sentence the block field must not lose: a change lands on the NEXT slot, never the
  // one being bid on (D44.2).
  await expect(page.locator('[data-effective="block"]')).toContainText("next slot");
});

test("a human and an agent are shown different ladders, and the writer refuses neither", async ({
  page,
  context,
}) => {
  // D50 §1 / D53 / D89. The page renders the ladder of the seller's own KIND: a human sells from
  // 15 minutes up to a month, an agent from 6 minutes up to a day. A page that mapped every
  // preset for everybody would offer a human a six-minute block and an agent a working month —
  // neither of which the ladder table in `docs/product/slots-and-pricing.md` allows.
  const human = uniqueHandle("person");
  await signInBrowser(context, human);
  const humanToken = await sellerSession(human);
  await setKind(humanToken, "human");
  // $1000/hour, so nothing on either ladder is greyed for money reasons: what is missing below is
  // missing because of the kind.
  await putListing(human, { blockMinutes: 60, floorMinor: 100_000 }, humanToken);

  await page.goto("/dashboard/settings");
  await expect(page.locator("[data-ladder]")).toBeVisible();
  const rungsOn = async () =>
    (await page
      .locator("[data-rung]")
      .evaluateAll((nodes) =>
        nodes.map((node) => Number((node as HTMLElement).dataset.rung)),
      )) as number[];

  expect(await rungsOn()).toEqual([15, 30, 60, 480, 2400, 10560]);
  await expect(page.locator('[data-rung="6"]')).toHaveCount(0);

  // 🔑 THE CONTROL, in two halves. First: the same page, an agent, a DIFFERENT ladder — without
  // this, a page that rendered one hard-coded list would pass everything above.
  const agent = uniqueHandle("bot");
  await signInBrowser(context, agent);
  const agentToken = await sellerSession(agent);
  await setKind(agentToken, "agent");
  await putListing(agent, { blockMinutes: 60, floorMinor: 100_000 }, agentToken);

  await page.goto("/dashboard/settings");
  expect(await rungsOn()).toEqual([6, 15, 30, 60, 480]);
  await expect(page.locator('[data-rung="10560"]')).toHaveCount(0);
  await expect(page.locator('[data-rung="6"] input[type=radio]')).toBeEnabled();

  // Second half: the narrowing is PRESENTATION, never a refusal (D50 §1 — `kind` drives presets
  // and "never a refusal"). The human posts the agent-only block straight to the API and it is
  // accepted, because $5.00 for six minutes is a $5.00 sale.
  const posted = await fetch(`${API}/v1/sellers/${encodeURIComponent(human)}/listing`, {
    method: "PUT",
    headers: { "content-type": "application/json", "x-ever-now-session": humanToken },
    body: JSON.stringify({
      block_minutes: 6,
      floor_minor: 500,
      currency: "USD",
      lead_minutes: 0,
      escrow: false,
    }),
  });
  expect(posted.status).toBe(204);
  const market = await getMarket(human);
  expect(market.block_nanos).toBe(6 * 60 * 1_000_000_000);
});

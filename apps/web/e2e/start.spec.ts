// SPDX-License-Identifier: Apache-2.0
/**
 * `/start` — the Get Started page (Feature 025, FR-033 / US3): its sign-in door, and the rule that
 * every door on it leads where its label says.
 *
 * The three cards are a URL (`?as=`), and the sign-in card carries the real login form with a
 * hidden `back=start` so a rejected address comes BACK to this page rather than to `/login`.
 * That branch is the one piece of `login-form.tsx` no other spec exercises, so both directions
 * are held here: the rejection lands on `/start?as=signin&error=1` with an announced alert, and a
 * good address still reaches `/login/check` — the door is a door, not a dead end.
 *
 * The door tests exist because the buy card once said "pick a seller on today's board" and then
 * sent the buyer to the ALL-TIME board (`/?scope=all`): a label leading somewhere other than
 * where it said (ruling 4). Asserting an `href` proves the page agrees with
 * itself; walking through the door and reading what answers — which time span is current, which
 * heading sits at the fragment, whether the browser scrolled to it — proves the destination is
 * the one the label named. Both are held, in that order, so a failure says whether the door is
 * aimed wrong or the destination moved.
 *
 * Those two name their destinations, which is what makes them precise and also what makes them
 * blind to a door added later. The last test closes that: it enumerates whatever `main` actually
 * renders across all four states and walks every internal href, asserting the page answers and
 * that a fragment names an element. It is the weakest form of the rule — "leads somewhere real"
 * rather than "leads where it says" — and the only one that covers a door nobody has written a
 * test for yet. Measured: with a `/pricing#tomorrows-typo` door injected into the buy card, the
 * seven tests above all stayed green and this one alone failed, naming the href.
 */

import { expect, test } from "@playwright/test";

import { E2E_WEB } from "./global-setup";

test("/start?as=signin opens the sign-in card with the form pointed back at /start", async ({
  page,
}) => {
  await page.goto(`${E2E_WEB}/start?as=signin`);
  await expect(page).toHaveTitle(/Get started/i);
  await expect(page.locator("#signin")).toHaveClass(/is-open/);
  await expect(page.locator("#buy")).not.toHaveClass(/is-open/);
  await expect(page.locator("#sell-card")).not.toHaveClass(/is-open/);
  const form = page.locator("#signin form");
  await expect(form.locator('input[name="email"]')).toBeVisible();
  await expect(form.locator('input[name="back"]')).toHaveAttribute("value", "start");
  // Nothing hides the way in: the link at the top names the same card.
  await expect(
    page.getByRole("link", { name: /Already have a profile\? Sign in/ }),
  ).toHaveAttribute("href", "/start?as=signin");
});

test("a rejected address comes back to /start with an alert, not to /login", async ({ page }) => {
  await page.goto(`${E2E_WEB}/start?as=signin`);
  const form = page.locator("#signin form");
  // The browser's own `type=email` check would stop a malformed address before the server saw
  // it; the server's shape veto is what this test is about, so submit without client validation.
  await form.locator('input[name="email"]').fill("not-an-address");
  await form.evaluate((f: HTMLFormElement) => {
    f.noValidate = true;
    f.requestSubmit();
  });
  await expect(page).toHaveURL(/\/start\?as=signin&error=1/);
  await expect(page.locator("#signin")).toHaveClass(/is-open/);
  await expect(page.getByRole("alert")).toBeVisible();
  await expect(page.locator('#signin form input[name="back"]')).toHaveAttribute("value", "start");
});

test("a good address from /start reaches the check page like /login does", async ({ page }) => {
  await page.goto(`${E2E_WEB}/start?as=signin`);
  const address = `start-${Date.now().toString(36)}@example.test`;
  await page.locator('#signin form input[name="email"]').fill(address);
  await page.locator('#signin form button[type="submit"]').click();
  await expect(page).toHaveURL(/\/login\/check\?to=/);
  // The check page echoes the half of the address before the `@`, so that half is what `main` is
  // asked for. Split blind, an address that carried no local part would hand the matcher
  // `undefined` and "contains nothing" is a sentence every page answers — the absence is named
  // here instead, before anything is read off the split.
  const localPart = address.split("@")[0];
  const noLocalPart = `the filled address ${address} split to no local part, so the check page below would be asked to contain nothing`;
  expect(localPart, noLocalPart).toBeDefined();
  // `expect` has already thrown by the time this runs; the throw keeps a missing local part a
  // failure carrying the same sentence rather than a value the matcher would have to pretend about.
  if (localPart === undefined) throw new Error(noLocalPart);
  await expect(page.locator("main")).toContainText(localPart);
});

/** The page's four states: nothing chosen, then each card open. */
const STATES = ["", "?as=buyer", "?as=seller", "?as=signin"] as const;

test("the three card doors open the card they name", async ({ page }) => {
  await page.goto(`${E2E_WEB}/start`);
  for (const card of ["#buy", "#sell-card", "#signin"]) {
    await expect(page.locator(card)).not.toHaveClass(/is-open/);
  }
  const doors = [
    { card: "#buy", name: /I want to buy time/, href: "/start?as=buyer" },
    { card: "#sell-card", name: /I want to sell time/, href: "/start?as=seller" },
    { card: "#signin", name: /I already have a profile/, href: "/start?as=signin" },
  ];
  for (const door of doors) {
    await expect(
      page.locator(`${door.card} h2`).getByRole("link", { name: door.name }),
    ).toHaveAttribute("href", door.href);
  }
  // Walk one: choosing a card is a navigation, and the card that opens is the one chosen.
  await page
    .locator("#buy h2")
    .getByRole("link", { name: /I want to buy time/ })
    .click();
  await expect(page).toHaveURL(`${E2E_WEB}/start?as=buyer`);
  await expect(page.locator("#buy")).toHaveClass(/is-open/);
  await expect(page.locator("#buy h2 a")).toHaveAttribute("aria-current", "true");
  await expect(page.locator("#sell-card")).not.toHaveClass(/is-open/);
  await expect(page.locator("#signin")).not.toHaveClass(/is-open/);
});

test("the buy card's board door is today's board, not the all-time one", async ({ page }) => {
  await page.goto(`${E2E_WEB}/start?as=buyer`);
  const buy = page.locator("#buy");
  await expect(buy).toHaveClass(/is-open/);
  // The copy names today's board, so the button under it must name the same board and go there.
  await expect(buy).toContainText(/today.s board/);
  const board = buy.getByRole("link", { name: /today.s board/i });
  await expect(board).toHaveAttribute("href", "/today");
  await expect(buy.getByRole("link", { name: /How buying works/ })).toHaveAttribute(
    "href",
    "/docs/how-it-works",
  );

  // Through the door. What answers has to be the board whose "Today" span is current: the
  // all-time board is the same page with the other span current, so the URL alone would not
  // distinguish a fixed door from one that merely moved.
  await board.click();
  await expect(page).toHaveURL(`${E2E_WEB}/today`);
  const span = page.getByRole("navigation", { name: "In this section" });
  await expect(span.getByRole("link", { name: "Today" })).toHaveAttribute("aria-current", "page");
  await expect(span.getByRole("link", { name: "All-time" })).not.toHaveAttribute(
    "aria-current",
    "page",
  );

  // The card's other door. "How buying works" is the buying explainer FR-033 names, and what
  // answers has to explain buying: a reader walked through the door for a heading, not a URL.
  await page.goto(`${E2E_WEB}/start?as=buyer`);
  await buy.getByRole("link", { name: /How buying works/ }).click();
  await expect(page).toHaveURL(`${E2E_WEB}/docs/how-it-works`);
  const explainer = page.locator("main");
  await expect(explainer.getByRole("heading", { name: /How the market works/ })).toBeVisible();
  await expect(explainer.getByRole("heading", { name: /The two ways to buy/ })).toBeVisible();
});

test("no door on /start leads to the all-time board", async ({ page }) => {
  // The defect, held as a rule over every state of the page. Scoped to `main` because the route
  // owns it and the shell's header does not belong to this page: where the header's Buy link
  // goes is the shell's ruling, not this one.
  for (const state of STATES) {
    await page.goto(`${E2E_WEB}/start${state}`);
    const hrefs = await page
      .locator("main a[href]")
      .evaluateAll((links) => links.map((a) => a.getAttribute("href") ?? ""));
    // The control: a page that rendered no links at all would pass the filter below for the
    // wrong reason.
    expect(hrefs.length, `/start${state} renders its doors`).toBeGreaterThan(0);
    expect(
      hrefs.filter((href) => href.includes("scope=all")),
      `/start${state} carries no door to the all-time board`,
    ).toEqual([]);
  }
});

test("each seller door lands on the heading its label names", async ({ page }) => {
  await page.goto(`${E2E_WEB}/start?as=seller`);
  const card = page.locator("#sell-card");
  await expect(card).toHaveClass(/is-open/);
  const doors = [
    { name: /Claim your rank/, href: "/sell#claim", heading: /^Claim your rank$/ },
    { name: /How selling works/, href: "/sell#how", heading: /^How selling works$/ },
    { name: /Pricing for sellers/, href: "/pricing#selling", heading: /^Selling$/ },
  ];
  for (const door of doors) {
    await expect(card.getByRole("link", { name: door.name })).toHaveAttribute("href", door.href);
  }
  for (const door of doors) {
    // Through the door, as a browser goes: the fragment must name an element on the page that
    // answers, that element must carry the heading the label promised, and the browser must have
    // scrolled it into view. A fragment nothing matches lands silently at the top of the page —
    // exactly the failure an `href` assertion cannot see.
    await page.goto(`${E2E_WEB}${door.href}`);
    const target = page.locator(`#${door.href.slice(door.href.indexOf("#") + 1)}`);
    await expect(target, `${door.href} names an element`).toBeAttached();
    const heading = await target.evaluate((el) => {
      const h = el.matches("h1, h2, h3") ? el : el.querySelector("h1, h2, h3");
      return h?.textContent?.trim() ?? "";
    });
    expect(heading, `${door.href} carries the heading its door promised`).toMatch(door.heading);
    const placed = await target.evaluate((el) => ({
      top: el.getBoundingClientRect().top,
      viewport: window.innerHeight,
    }));
    expect(placed.top, `${door.href} was scrolled into view`).toBeGreaterThanOrEqual(-1);
    expect(placed.top, `${door.href} was scrolled into view`).toBeLessThan(placed.viewport);
  }
});

test("every door on /start leads somewhere that exists", async ({ page }) => {
  // The rule the two tests above hold for the doors that were WRONG, generalised to the doors
  // that are merely right today. Those tests name their destinations, so they cannot see a door
  // added tomorrow — and the cheapest version of "a label leads where it says" is that the label
  // leads anywhere at all. A `/sell#hwo` typo is the failure this catches: SolidStart answers
  // `/sell` with 200 and the browser silently stays at the top of the page, so the visitor is
  // told nothing and every href assertion on the page still passes.
  const seen = new Set<string>();
  for (const state of STATES) {
    await page.goto(`${E2E_WEB}/start${state}`);
    const hrefs = await page
      .locator("main a[href]")
      .evaluateAll((links) => links.map((a) => a.getAttribute("href") ?? ""));
    for (const href of hrefs) if (href.startsWith("/")) seen.add(href);
  }
  // The control: an empty set would walk nothing and pass, and so would a set that had lost the
  // two doors this ruling is about. Named explicitly, because "some links were found" is the
  // assertion that let a page render its shell and none of its cards.
  expect([...seen].sort(), "the doors this ruling is about are among those walked").toEqual(
    expect.arrayContaining([
      "/today",
      "/docs/how-it-works",
      "/pricing#selling",
      "/sell#claim",
      "/sell#how",
    ]),
  );

  for (const href of [...seen].sort()) {
    const response = await page.goto(`${E2E_WEB}${href}`);
    expect(response?.status() ?? 0, `${href} answers`).toBeLessThan(400);
    const hash = href.indexOf("#");
    if (hash === -1) continue;
    // A fragment that matches nothing is the silent half of this defect: the page answers 200 and
    // the browser does nothing, so only asking the document can tell the two apart.
    await expect(
      page.locator(`[id="${href.slice(hash + 1)}"]`),
      `${href} names an element`,
    ).toBeAttached();
  }
});

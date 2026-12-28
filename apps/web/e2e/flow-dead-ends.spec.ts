// SPDX-License-Identifier: Apache-2.0
/**
 * Four flow dead ends, and the posture question beside them.
 *
 * Each of these is a place where the product answered a reader with something that LOOKED like an
 * answer. None of them threw, none of them logged, and none of them could be seen by any existing
 * spec — which is the family resemblance worth stating once here rather than four times below:
 *
 *  - **The claimed handle** — a handle that has been claimed and nothing else must not answer
 *    `404 "@name is available"`, on the exact URL the dashboard's own checklist tells its owner to share.
 *  - **One signed-out status** — `/dashboard` answers `401` signed out, so `/dashboard/settings`
 *    must not answer `200` with an equivalent wall. Same audience, same state, one status, on the pair
 *    `pages-and-ia.md` lists as one `noindex` logged-in app.
 *  - **Named views** — `?view=claim` must not render the OVERVIEW for a seller who already holds
 *    a handle, nor `?view=` anything-else silently: a bookmark, a shared link and a typo would all
 *    land somewhere that neither shows what was asked for nor says it has not.
 *  - **The assistant's audience** — the assistant shell renders for a signed-in reader and for nobody else.
 *    That is a RULING (D105), not an accident, and
 *    without an assertion the two halves would be free to drift apart in either direction.
 *
 * Every test states its control. A status assertion that has never seen the other status is a
 * coin that has only ever been looked at from one side.
 */

import { expect, type Page, test } from "@playwright/test";

import { appSelectorsIn } from "../app-shell-selectors.mjs";
import { API, ORIGIN, sellerSession, sessionFor, uniqueHandle } from "./helpers";

/**
 * A brand-new seller who has claimed a handle and stopped there.
 *
 * Deliberately NOT `sellerSession` plus a listing: the whole state under test is the window
 * between claiming a name and the first save, and a fixture that saved anything would close it.
 * `sellerSession` claims the handle and does nothing else, which is exactly the state the
 * dashboard's checklist leaves a new account in.
 */
async function claimedAndEmpty(label: string): Promise<string> {
  const handle = uniqueHandle(label);
  await sellerSession(handle);
  return handle;
}

test.describe("a claimed handle is not an available one", () => {
  test("a handle with no card and no listing answers 200 and says the name is taken", async ({
    page,
  }) => {
    const handle = await claimedAndEmpty("fde-held");

    // The API's own answer first, because the page's three branches turn on it and a page
    // assertion alone could not tell "the branch is wrong" from "the read is wrong".
    const state = await fetch(`${API}/v1/handles/${handle}`);
    expect(state.status).toBe(200);
    expect(await state.json()).toMatchObject({ handle, state: "held" });

    const response = await page.goto(`/@${handle}`);
    expect(response?.status(), "a name somebody holds is not a 404").toBe(200);
    await expect(page.locator("h1")).toHaveText(`@${handle}`);
    await expect(page.locator(`[data-handle-held="${handle}"]`)).toBeVisible();
    await expect(page.locator("body")).toContainText("This handle is taken");
    // It must NOT invite the next visitor to take the name.
    await expect(page.locator("body")).not.toContainText("is available");
    // Nothing to rank, so nothing indexed — but the links are still worth following.
    await expect(page.locator('meta[name="robots"]')).toHaveAttribute("content", "noindex, follow");
  });

  test("the control: a name nobody has ever claimed is still a 404 that offers it", async ({
    page,
  }) => {
    const never = uniqueHandle("fde-free");
    const state = await fetch(`${API}/v1/handles/${never}`);
    expect(await state.json()).toMatchObject({ state: "available" });

    const response = await page.goto(`/@${never}`);
    expect(response?.status(), "an unclaimed name must stay a real 404").toBe(404);
    await expect(page.locator("body")).toContainText("is available");
  });

  test("the markdown twin answers the same third state, so no agent is told the name is free", async ({
    request,
  }) => {
    const held = await claimedAndEmpty("fde-heldmd");
    const never = uniqueHandle("fde-freemd");

    const heldMd = await request.get(`${ORIGIN}/@${held}.md`);
    expect(heldMd.status()).toBe(200);
    expect(await heldMd.text()).toContain("This handle is taken");

    // The control, in the same test: the lane still 404s a name nobody holds, so the 200 above is
    // about this handle rather than about the route having stopped refusing anything.
    const freeMd = await request.get(`${ORIGIN}/@${never}.md`);
    expect(freeMd.status()).toBe(404);
    expect(await freeMd.text()).toContain("lists no time on Ever Now");
  });
});

test.describe("two doors onto one signed-out wall", () => {
  test("/dashboard and /dashboard/settings answer the same status signed out", async ({
    request,
  }) => {
    const dashboard = await request.get(`${ORIGIN}/dashboard`);
    const settings = await request.get(`${ORIGIN}/dashboard/settings`);
    expect(dashboard.status()).toBe(401);
    expect(settings.status(), "the settings page answered 200 while /dashboard answered 401").toBe(
      401,
    );
    // The body is unchanged and still a door, not an error: the status is what was wrong.
    expect(await settings.text()).toContain("Sign in");
  });

  test("the control: a signed-in seller with no handle still gets 200, not 401", async ({
    page,
  }) => {
    // This is the state `settings()` folds into the same `null` as a dead session, and it is the
    // reason the status could not simply be attached to the empty panel: this reader IS
    // authenticated, and answering 401 to them would be the same defect pointed the other way.
    const token = await sessionFor(uniqueHandle("fde-nohandle"));
    await page.context().addCookies([{ name: "ever_now_session", value: token, url: ORIGIN }]);
    const response = await page.goto("/dashboard/settings");
    expect(response?.status()).toBe(200);
    await expect(page.locator("body")).toContainText("Nothing to configure yet");
  });
});

test.describe("a view that is named is a view that is answered", () => {
  test("?view=claim tells a seller who already holds a handle so, and links to their page", async ({
    page,
  }) => {
    const handle = await claimedAndEmpty("fde-claimed");
    const token = await sellerSession(handle);
    await page.context().addCookies([{ name: "ever_now_session", value: token, url: ORIGIN }]);

    await page.goto("/dashboard?view=claim");
    // The panel the URL names, by the id `e2e/helpers.ts` has always waited for — now present for
    // an account WITH a handle rather than only for one without.
    await expect(page.locator("#dash-claim")).toBeVisible();
    await expect(page.locator(`[data-dash-claimed="${handle}"]`)).toBeVisible();
    await expect(page.locator("#dash-claim")).toContainText("You already hold");
    await expect(page.locator(`#dash-claim a[href="/@${handle}"]`)).toBeVisible();
    // And it is NOT the overview wearing the claim view's URL.
    await expect(page.locator("#dash-overview")).toHaveCount(0);
  });

  test("the control: an account with no handle still gets the real claim form there", async ({
    page,
  }) => {
    const token = await sessionFor(uniqueHandle("fde-toclaim"));
    await page.context().addCookies([{ name: "ever_now_session", value: token, url: ORIGIN }]);
    await page.goto("/dashboard?view=claim");
    await expect(page.locator("#dash-claim")).toBeVisible();
    await expect(page.locator('#dash-claim input[name="handle"]')).toBeVisible();
    await expect(page.locator("#dash-claim")).not.toContainText("You already hold");
  });

  test("an unknown ?view= says so, over the overview rather than instead of it", async ({
    page,
  }) => {
    const handle = await claimedAndEmpty("fde-badview");
    const token = await sellerSession(handle);
    await page.context().addCookies([{ name: "ever_now_session", value: token, url: ORIGIN }]);

    await page.goto("/dashboard?view=nosuchview");
    await expect(page.locator('[data-dash-unknown-view="nosuchview"]')).toBeVisible();
    await expect(page.locator("body")).toContainText("No such view");
    // The reader still has a dashboard: the panel explains, it does not replace.
    await expect(page.locator("#dash-overview")).toBeVisible();

    // The control: a REAL view produces no such panel, so the assertion above is about the name
    // being unknown rather than about the panel rendering unconditionally.
    await page.goto("/dashboard?view=bids");
    await expect(page.locator("[data-dash-unknown-view]")).toHaveCount(0);
    await expect(page.locator("#dash-bids")).toBeVisible();
  });
});

/**
 * Who the app's frame renders for, asserted rather than assumed.
 *
 * D105 gives Ever SI to signed-in accounts only, and D128 says the same of the whole app frame. The
 * two halves can drift apart unnoticed: markup gone for signed-out readers while the frame's rules
 * still ship to them, which is why those rules live in a sheet of their own. This pins the posture for
 * both audiences on one public route, markup AND stylesheet, so the next change in either direction is
 * a decision somebody makes rather than a difference nobody notices.
 */

/**
 * How many of the stylesheet rules this page has actually loaded belong to the app's frame.
 *
 * Read from the CSSOM (what the browser parsed) rather than from the response text, which is what
 * `shell.spec.ts` reads: two routes to the same fact, so a stylesheet that reached the page by a path
 * the other check does not look at is still counted. An `@media` block counts once, since its text
 * carries the rules nested in it. What makes a rule the frame's is `appSelectorsIn` from
 * `app-shell-selectors.mjs`, the definition the raw-HTML gate and the build gate share.
 */
async function frameRulesLoaded(page: Page): Promise<number> {
  const rules = await page.evaluate(() =>
    Array.from(document.styleSheets)
      .flatMap((sheet) => Array.from(sheet.cssRules))
      .map((rule) => rule.cssText),
  );
  return rules.filter((text) => appSelectorsIn(text).length > 0).length;
}
test.describe("who the app's frame renders for", () => {
  test("a public route ships the app to a signed-in reader and not to a visitor", async ({
    page,
  }) => {
    // Signed out: no frame at all, and none of its stylesheet.
    await page.goto("/");
    await expect(page.locator("h1").first()).toBeVisible();
    await expect(page.locator("#si-text")).toHaveCount(0);
    await expect(page.locator("#ever-si")).toHaveCount(0);
    await expect(page.locator(".app-side")).toHaveCount(0);
    expect(await frameRulesLoaded(page), "signed out: the frame's rules loaded").toBe(0);
    // The same count must be able to see them: two of the frame's rules, parsed by this very page,
    // must both be counted. A count that stays at zero here was never looking.
    await page.evaluate(() => {
      const style = document.createElement("style");
      style.textContent = ".si{position:sticky}body:has(.app-side){padding:0}";
      document.head.append(style);
    });
    expect(await frameRulesLoaded(page), "the frame's rules, injected").toBe(2);

    // Signed in, same route: the frame is there, in the server's HTML.
    const handle = await claimedAndEmpty("fde-assist");
    const token = await sellerSession(handle);
    await page.context().addCookies([{ name: "ever_now_session", value: token, url: ORIGIN }]);
    await page.goto("/");
    await expect(page.locator("#ever-si")).toBeAttached();
    await expect(page.locator("#si-text")).toHaveCount(1);
    // The control for the signed-out zero above: the same count, on the same route, finds the
    // frame's rules once the frame is there.
    expect(await frameRulesLoaded(page), "signed in: the frame's rules loaded").toBeGreaterThan(0);
  });

  test("Ever SI says what it does before anything is typed into it", async ({ page }) => {
    // No model is behind it until D104 §4 is approved, so the panel may only say what it does today,
    // and what it does not. In the server's HTML, so it is there before any script.
    const handle = await claimedAndEmpty("fde-assist2");
    const token = await sellerSession(handle);
    await page.context().addCookies([{ name: "ever_now_session", value: token, url: ORIGIN }]);
    const served = await (await page.request.get(`${ORIGIN}/dashboard`)).text();
    const panel = /<aside\b[^>]*\bid="ever-si"[\s\S]*?<\/aside>/.exec(served)?.[0] ?? "";
    expect(panel, "the panel's markup was found, so the check below reads something").toContain(
      'id="si-text"',
    );
    expect(panel).toMatch(/finds sellers, tags and pages, and it cannot buy, bid/);
    for (const promise of [/\bsoon\b/i, /on its way/i, /\barriv/i]) {
      expect(panel, `the panel promises what is not built: ${promise}`).not.toMatch(promise);
    }
    await page.goto("/dashboard");
    await expect(page.locator("#si-text")).toBeEnabled();
  });
});

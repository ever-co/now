// SPDX-License-Identifier: Apache-2.0
/**
 * `/dashboard/payouts` — the door a seller uses to say where their money goes.
 *
 * # The defect this spec exists to catch, and why nothing caught it before
 *
 * `crates/checkout/src/payouts.rs` mints the rail's return links as
 * `{web_url}/dashboard/payouts?return=1` and `?refresh=1` for a seller who started here. Without
 * such a route, a seller who finished Stripe's hosted onboarding — the last step of getting paid —
 * was returned to the site's 404 page. And nothing in the product linked to the route either, so
 * nobody could start in the first place: `GET /v1/my/payouts` and `POST /v1/my/payouts/onboard`
 * were mounted, working, and reachable only by an agent reading `/docs/api`.
 *
 * Every existing test passed throughout. The Rust side was tested and correct; the web side had no
 * route to test. The gap was exactly the seam between them — which is what an e2e is for, and why
 * the FIRST assertion here is simply that this URL is not the 404 page.
 *
 * # Why the assertions are shaped around "never blank, never 404"
 *
 * The desk renders one of several standings, and which one depends on whether the deployment under
 * test has a payout rail configured. A spec that asserted one particular standing would be
 * asserting the test stack's configuration rather than the product's behaviour, and would go red
 * the day the harness changed its rail.
 *
 * So what is held here is the part that must be true on every deployment: the route resolves, the
 * page names itself, and the panel says something specific about where this seller's money stands.
 * A blank panel over somebody's money is the failure mode, and `payoutDesk`'s unit tests
 * (`src/dashboard-payouts.test.ts`) hold each individual standing's wording.
 */

import { expect, test } from "@playwright/test";

import { E2E_WEB } from "./global-setup";
import { apiSession, claimHandle, gotoDashboard, uniqueHandle } from "./helpers";

test("the payout desk exists at the URL the rail returns sellers to", async ({ page, context }) => {
  const handle = uniqueHandle("payout-desk");
  const token = await apiSession(`${handle}@example.test`);
  await claimHandle(token, handle);
  await context.addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);

  const response = await page.goto(`${E2E_WEB}/dashboard/payouts`);

  // 🔑 Asserted first and on its own: the rail's own return URL lands here. Without this route it
  // would land on `[...notfound].tsx` — the site's 404, not an error about payouts.
  expect(response?.status(), "the rail returns sellers here; it must not be a 404").toBe(200);
  await expect(page.locator("h1")).toHaveText("Payouts");

  // The panel must say something specific. A heading with an empty body is the shape a seller
  // would read as "nothing to do here", which is the opposite of true for every standing.
  const headline = page.getByTestId("payouts-headline");
  const detail = page.getByTestId("payouts-detail");
  await expect(headline).toBeVisible();
  await expect(detail).toBeVisible();
  expect((await headline.innerText()).trim().length).toBeGreaterThan(0);
  expect((await detail.innerText()).trim().length).toBeGreaterThan(0);

  // Private surface, like the rest of the dashboard.
  await expect(page.locator('meta[name="robots"]')).toHaveAttribute("content", "noindex, nofollow");
});

test("the rail's two return URLs each say what happened", async ({ page, context }) => {
  const handle = uniqueHandle("payout-return");
  const token = await apiSession(`${handle}@example.test`);
  await claimHandle(token, handle);
  await context.addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);

  // `?return=1` — came back from the hosted form. Landing on a page identical to the one you left
  // is how a person concludes the last ten minutes did nothing.
  const returned = await page.goto(`${E2E_WEB}/dashboard/payouts?return=1`);
  expect(returned?.status()).toBe(200);
  await expect(page.getByTestId("payouts-returned")).toBeVisible();
  await expect(page.getByTestId("payouts-refresh")).toHaveCount(0);

  // `?refresh=1` — the link expired or was opened twice. Nothing is wrong and nothing was lost,
  // which is worth saying: being bounced back reads as failure.
  const refreshed = await page.goto(`${E2E_WEB}/dashboard/payouts?refresh=1`);
  expect(refreshed?.status()).toBe(200);
  await expect(page.getByTestId("payouts-refresh")).toBeVisible();
  await expect(page.getByTestId("payouts-returned")).toHaveCount(0);

  // The control for both absences above: with neither parameter, neither notice renders — so the
  // two `toHaveCount(0)` assertions are measuring the parameter and not a broken selector.
  const plain = await page.goto(`${E2E_WEB}/dashboard/payouts`);
  expect(plain?.status()).toBe(200);
  await expect(page.getByTestId("payouts-returned")).toHaveCount(0);
  await expect(page.getByTestId("payouts-refresh")).toHaveCount(0);
});

test("an account with no handle is led to the form that claims one, or to its workspace", async ({
  page,
  context,
}) => {
  const token = await apiSession(`${uniqueHandle("pay-nohandle")}@example.test`);
  await context.addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);

  await page.goto(`${E2E_WEB}/dashboard/payouts`);
  await expect(page.getByTestId("payouts-headline")).toHaveText("Claim your handle first");
  await page.getByTestId("payouts-link").click();
  await expect(page.locator("[data-dash-claim] h2")).toHaveText("Claim your handle");
  await expect(page.getByLabel("Handle", { exact: true })).toBeVisible();

  // The owner of a workspace is paid through it, and needs no handle.
  await page.goto(`${E2E_WEB}/dashboard/payouts`);
  await page.getByTestId("payouts-also").getByRole("link").click();
  await expect(page).toHaveURL(/\/dashboard\/workspace$/);
});

test("a signed-out reader gets 401 and a way in, not a payouts page", async ({ page }) => {
  // No session cookie at all. `/dashboard` has always answered 401 here; this page must agree,
  // which is the one-status rule `settings.tsx` records.
  const response = await page.goto(`${E2E_WEB}/dashboard/payouts`);
  expect(response?.status()).toBe(401);
  await expect(page.locator("main")).toContainText("Sign in");
  // And it must not render a desk to somebody with no account behind it.
  await expect(page.getByTestId("payouts-headline")).toHaveCount(0);
});

test("the wallet — where a seller looks for their money — links to the desk", async ({
  page,
  context,
}) => {
  const handle = uniqueHandle("payout-link");
  const token = await apiSession(`${handle}@example.test`);
  await claimHandle(token, handle);
  await context.addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);

  await gotoDashboard(page, "wallet");
  const link = page.locator("[data-wallet-payouts]");
  await expect(link).toBeVisible();
  await expect(link).toHaveAttribute("href", "/dashboard/payouts");

  // Following it has to arrive somewhere real — the whole defect was a link-shaped thing that
  // ended at the 404, so "the anchor exists" is not the assertion worth making on its own.
  await link.click();
  await expect(page).toHaveURL(/\/dashboard\/payouts$/);
  await expect(page.locator("h1")).toHaveText("Payouts");
});

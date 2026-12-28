// SPDX-License-Identifier: Apache-2.0
/**
 * Identity verification (spec 026) on the real stack — what exists tonight is an ABSENCE, and this
 * file is what makes that absence a measurement rather than a shrug.
 *
 * Nothing of feature 026 is built behind these pages: `EVER_NOW_IDENTITY_VERIFICATION` is unset on
 * this stack (it defaults off, FR-038) and the API has no `/v1/my/identity` route. So:
 *
 *  1. Settings carries no identity panel, no opt-in control, no "Verify my ID" — and the control
 *     that the page was there to carry one is the terms panel beside where it would sit. The
 *     positive half of SC-001 (flag on → panel) cannot run until the API route exists; the unit
 *     test `src/identity-view.test.ts` is the control for what the panel would say, state by
 *     state, in the meantime.
 *  2. The three public promises are in the FUTURE tense (FR-040 — SC-012's "before" fixture): the
 *     dashboard ladder, `/pricing` and `/sell` say the check is coming and not offered yet, that
 *     the seller who opts in pays, and none of them says Ever Now pays or quotes a price. When the flag
 *     is turned on for production these assertions are meant to flip, in the same change.
 *
 * ## Turning the flag on does not take the page down (measured)
 *
 * The one thing a flag-off panel can still break is the page it is folded into, so this file was
 * run a second time with `EVER_NOW_IDENTITY_VERIFICATION=1` exported into the harness. All three tests
 * passed unchanged. That run exercises a DIFFERENT branch than the default one, and the chain is
 * closed rather than assumed:
 *
 *  - `global-setup` spawns every process with `env: { ...process.env, ...env }`, so the variable
 *    reaches the SSR server rather than stopping at the test runner.
 *  - With it set, `server/my.ts::identity()` cannot return early on `flag_off` — it MUST fetch.
 *  - `crates/api/src/lib.rs` registers no `/v1/my/identity` route, so that fetch is a 404.
 *  - The 404 folds to `{ offered: false, reason: "route_absent" }`, `identityOffer()` is
 *    `undefined`, and the `<Show>` renders nothing — which is what test 1 then measures, with the
 *    terms panel and `#dash-pause` as the control proving the page itself still rendered.
 *
 * So the fold is proven by construction, not by a green test that would have been green anyway.
 * Note that the API logs no request paths (no 404 lines at all), so the server log CANNOT be used
 * as evidence here — the route table is the evidence.
 */

import { expect, test } from "@playwright/test";
import { gotoDashboard, putListing, sellerSession, signInBrowser, uniqueHandle } from "./helpers";

test("with the feature off, Settings carries no identity panel — and the page is there to carry one", async ({
  page,
  context,
}) => {
  const handle = uniqueHandle("noid");
  await signInBrowser(context, handle);
  const token = await sellerSession(handle);
  await putListing(handle, { blockMinutes: 60, floorMinor: 5_000 }, token);

  await page.goto("/dashboard/settings");
  // The control: the settings page rendered its own panels for this seller…
  await expect(page.locator("[data-dash-terms]")).toBeVisible();
  await expect(page.locator("#dash-pause")).toBeVisible();
  // …and nothing of feature 026 is among them (FR-039).
  await expect(page.locator("[data-dash-identity]")).toHaveCount(0);
  await expect(page.locator("[data-identity-opt-in]")).toHaveCount(0);
  const html = await page.content();
  expect(html).not.toContain("Verify my ID");
  expect(html).not.toContain("data-identity-state");
});

test("the dashboard ladder promises the badge in the future tense while nothing is built", async ({
  page,
  context,
}) => {
  const handle = uniqueHandle("ladder");
  await signInBrowser(context, handle);
  const token = await sellerSession(handle);
  await putListing(handle, { blockMinutes: 60, floorMinor: 5_000 }, token);

  await gotoDashboard(page, "wallet");
  const ladder = page.locator("[data-wallet-ladder]");
  // The rung still exists under its ruled name (D3) — the control for the negatives below.
  await expect(ladder).toContainText("ID verified");
  await expect(ladder).toContainText("not offered yet");
  await expect(ladder).toContainText("paid for by the seller who opts in");
  await expect(ladder).toContainText("will carry");
  await expect(ladder).not.toContainText("It also earns");
  await expect(ladder).not.toContainText("Ever Now pays");
});

test("/pricing and /sell promise the badge in the future tense, name who pays, and quote no price", async ({
  page,
}) => {
  await page.goto("/pricing");
  const pricing = await page.locator("main").innerText();
  expect(pricing).toContain("Identity verification is coming and is not offered yet");
  expect(pricing).toContain("you will pay the cost of the check yourself when you opt in");
  expect(pricing).toContain("will carry a badge buyers can see");
  expect(pricing).not.toContain("Ever Now pays for the ID check");
  // The fact list has its own row, for the reader who only scans the list — and that row names
  // no number: the price is unset until Stripe's pricing page has been read (MUST-CONFIRM).
  const term = page.locator("dt", { hasText: "ID verification" });
  await expect(term).toHaveCount(1);
  const definition = term.locator("xpath=following-sibling::dd[1]");
  await expect(definition).toContainText("not offered yet");
  await expect(definition).toContainText("the seller who opts in pays");
  await expect(definition).not.toContainText(/\$\s?\d/);

  await page.goto("/sell");
  const sell = await page.locator("main").innerText();
  // The ladder's fine print, without the em dash of
  // "Verify your ID — coming, not offered yet"; the promise it pins is the same future tense.
  expect(sell).toContain("ID verification is coming, not offered yet");
  expect(sell).toContain("you will pay for the check yourself when you opt in");
  expect(sell).toContain("a badge will appear on your page");
  expect(sell).not.toContain("Ever Now pays for the check");
});

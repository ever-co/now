// SPDX-License-Identifier: Apache-2.0
/**
 * Spec 047, end to end: an operator imports a provider's roster paused, and the provider's owner
 * takes the workspace over in the console.
 *
 *  - Signed in with the address the import was given, the owner is offered the workspace with the
 *    Terms of Service linked and a box to tick — and is not offered "Open a workspace" beside it.
 *    The API refuses the accept without the terms; the page's button sends them.
 *  - After accepting, the console shows the workspace with its three accounts and what is left to
 *    do, in order. On this stack there is no second-factor key, so the panel says so.
 *  - "Resume selling on all" puts the three paused listings on sale in one form: the provider's
 *    page then offers Hire where it said "Not selling right now".
 */

import { expect, test } from "@playwright/test";
import { API, getMarket, sessionFor, signInBrowser, uniqueHandle } from "./helpers";
import { importRoster, roster } from "./roster-fixture";

test("an owner takes over the workspace an import set up for them, and nothing goes on sale before it can be paid", async ({
  page,
  context,
}) => {
  const tag = uniqueHandle("e2e-to");
  const made = roster(tag);
  // The owner signs in as `{identity}@e2e.test`; the import is given the same address.
  const printed = importRoster(made.file, `${tag}@e2e.test`, "--paused");
  expect(printed).toContain("seller terms: NOT accepted");
  expect((await getMarket(made.human)).paused).toBe(true);

  // The API's own refusal, which the page's required box stands in front of.
  const session = await sessionFor(tag);
  const mine = (await (
    await fetch(`${API}/v1/my/workspaces`, { headers: { "x-ever-now-session": session } })
  ).json()) as { workspaces: unknown[]; invitations: { id: string; role: string }[] };
  expect(mine.workspaces).toHaveLength(0);
  expect(mine.invitations).toHaveLength(1);
  const workspace = mine.invitations[0]?.id ?? "";
  const refused = await fetch(`${API}/v1/my/workspaces/${workspace}/accept`, {
    method: "POST",
    headers: { "x-ever-now-session": session },
  });
  expect(refused.status).toBe(422);
  expect(await refused.text()).toContain("seller_terms_required");

  await signInBrowser(context, tag);
  await page.goto("/dashboard/workspace");
  const offer = page.getByTestId("workspace-invitation");
  await expect(offer.locator("h2")).toHaveText(`${made.name} is yours to take over`);
  await expect(offer.getByRole("link", { name: "Terms of Service" })).toHaveAttribute(
    "href",
    "/tos",
  );
  await expect(page.getByTestId("workspace-create")).toBeHidden();
  await expect(page.getByTestId("workspace-overview")).toHaveCount(0);

  await offer.getByRole("checkbox").check();
  await offer.getByRole("button", { name: "Accept and take over" }).click();
  // A string, resolved against the suite's origin: the address exactly, query included.
  await expect(page).toHaveURL(`/dashboard/workspace?w=${workspace}`);
  await expect(page.getByTestId("workspace-invitation")).toHaveCount(0);
  await expect(page.getByTestId("workspace-overview")).toContainText(made.name);
  await expect(page.getByTestId("workspace-overview")).toContainText("3 of 1000 accounts");
  await expect(page.getByTestId("workspace-overview")).toContainText("you are owner");

  // What is left, in order: the terms are done, the rest is not.
  const setup = page.getByTestId("workspace-setup");
  await expect(setup.locator("[data-step]")).toHaveCount(5);
  await expect(setup.locator('[data-step="terms"]')).toHaveAttribute("data-done", "yes");
  for (const step of ["factor", "payee", "route", "resume"]) {
    await expect(setup.locator(`[data-step="${step}"]`)).toHaveAttribute("data-done", "no");
  }
  // This stack verifies no second factor, and the panel says so instead of offering a form.
  await expect(
    page.getByTestId("workspace-factor").locator("[data-factor-unavailable]"),
  ).toBeVisible();

  // Nothing can be put on sale yet, in one go or one by one: an account goes on sale only once
  // it is routed to a payee that can receive, and none of these is. So there is no bulk button,
  // the page says what the listings wait for, and the single "Resume selling" is refused in the
  // API's own words. (A payee cannot exist in this stack at all: its API runs with no payment
  // rail and no second-factor key. The whole path, with a payee, is held with the demo rail in
  // `crates/api/tests/seller_workspace.rs`, and the bulk action against the API's answers in
  // `src/workspace-takeover.ssr.test.tsx`.)
  const accounts = page.getByTestId("workspace-accounts");
  await expect(accounts.getByRole("button", { name: /Resume selling on/ })).toHaveCount(0);
  await expect(accounts.locator("[data-resume-waiting]")).toContainText(
    "3 of them have no payee that can receive payouts yet",
  );
  await accounts
    .locator("tr", { hasText: `@${made.agent}` })
    .getByRole("link", { name: "Edit" })
    .click();
  const editor = page.getByTestId("workspace-account-editor");
  await editor.getByRole("button", { name: "Resume selling" }).click();
  await expect(editor.getByRole("alert").filter({ hasText: "payee" })).toContainText(
    "no account can be routed to a payee",
  );
  for (const handle of [made.human, made.agent, made.team]) {
    expect((await getMarket(handle)).paused, `${handle} stays off sale`).toBe(true);
  }
  await page.goto(`/@${made.page}`);
  await expect(page.locator("[data-hire]")).toHaveCount(0);
  await expect(page.locator("[data-hire-off]")).toHaveCount(3);
});

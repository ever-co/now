// SPDX-License-Identifier: Apache-2.0
/**
 * The seller workspace console, end to end (spec 034 FR-048): a person opens a
 * workspace in the console, an account the workspace owns is created through the API, the console
 * shows it, a console edit lands, and the API pull returns the console's value (FR-025, SC-004).
 *
 * A deployment without a factor key still serves an unenrolled owner.
 */

import { expect, test } from "@playwright/test";
import { API, sessionFor, signInBrowser, uniqueHandle } from "./helpers";

test("a workspace opened in the console shows its accounts, and a console edit is what the API returns", async ({
  page,
  context,
}) => {
  const person = uniqueHandle("wsowner");
  await signInBrowser(context, person);
  const token = await sessionFor(person);

  await page.goto("/dashboard/workspace");
  const create = page.getByTestId("workspace-create");
  await expect(create).toBeVisible();
  await create.getByLabel("Name").fill(`Console ${person}`);
  await create.getByRole("button", { name: "Open the workspace" }).click();
  await expect(page.getByTestId("workspace-overview")).toContainText(`Console ${person}`);

  const workspaceId = new URL(page.url()).searchParams.get("w");
  expect(workspaceId, "the console lands on the workspace it opened").toBeTruthy();

  // Back from the payment rail's form, or from a link of its that had expired: each says so, and
  // leads to the payees. The page without either is the control.
  await expect(page.getByTestId("workspace-payee-returned")).toHaveCount(0);
  for (const [parameter, notice] of [
    ["return", "workspace-payee-returned"],
    ["refresh", "workspace-payee-refresh"],
  ]) {
    await page.goto(`/dashboard/workspace?w=${workspaceId}&${parameter}=1`);
    await expect(page.getByTestId(notice ?? "")).toBeVisible();
    await expect(page.getByTestId("workspace-overview")).toContainText(`Console ${person}`);
    await expect(page.getByTestId("workspace-payees")).toBeVisible();
  }
  await page.goto(`/dashboard/workspace?w=${workspaceId}`);

  // An account the workspace owns, created through the API as an Ever Ops would — here with the
  // owner's session, which the route accepts like a credential with `accounts.write`.
  const handle = uniqueHandle("wsagent");
  const created = await fetch(`${API}/v1/seller-workspace/accounts`, {
    method: "POST",
    headers: {
      "content-type": "application/json",
      "x-ever-now-session": token,
      "ever-now-workspace": workspaceId ?? "",
    },
    body: JSON.stringify({ handle, kind: "agent", idempotency_key: handle }),
  });
  expect(created.status, await created.clone().text()).toBe(201);
  const account = (await created.json()) as { id: string };

  // The console shows it, unrouted, with the sentence that says its sales would wait.
  await page.reload();
  const row = page.locator(`[data-account="${account.id}"]`);
  await expect(row).toContainText(`@${handle}`);
  await expect(row).toContainText("No payee");
  await expect(row).toContainText("Unlisted");
  await page.locator(".dash-filters").getByLabel("Handle").fill(`@${handle.toUpperCase()}`);
  await page.locator(".dash-filters").getByRole("button", { name: "Filter" }).click();
  await expect(page).toHaveURL(/handle=/);
  await row.getByRole("link", { name: "Edit" }).click();
  await expect(page.getByTestId("workspace-account-editor")).toBeVisible();
  await page.getByTestId("workspace-account-editor").getByRole("link", { name: "Close" }).click();
  await expect(page.locator(".dash-filters").getByLabel("Handle")).toHaveValue(
    handle.toUpperCase(),
  );
  await expect(row).toBeVisible();

  // The control on the filter: the unrouted filter keeps it, a kind it is not hides it.
  await page.goto(`/dashboard/workspace?w=${workspaceId}&payee=none`);
  await expect(page.locator(`[data-account="${account.id}"]`)).toBeVisible();
  const filters = page.locator(".dash-filters");
  await expect(filters.getByLabel("Payee")).toHaveValue("none");
  await filters.getByLabel("Kind").selectOption("human");
  await filters.getByRole("button", { name: "Filter" }).click();
  await expect(filters.getByLabel("Kind")).toHaveValue("human");
  await expect(page.getByText("No accounts match these filters.")).toBeVisible();
  await expect(filters.getByLabel("Payee")).toHaveValue("none");
  await expect(page.locator(`[data-account="${account.id}"]`)).toHaveCount(0);

  // A console edit, and what the API then returns. The account lists first, PAUSED: a workspace
  // account goes on sale only once it is routed to a payee that can receive, and this one has
  // none (a first listing that did not say `paused: true` would be refused the same way).
  const listing = (body: Record<string, unknown>) =>
    fetch(`${API}/v1/seller-workspace/accounts/${account.id}/listing`, {
      method: "PUT",
      headers: {
        "content-type": "application/json",
        "x-ever-now-session": token,
        "ever-now-workspace": workspaceId ?? "",
      },
      body: JSON.stringify({ block_minutes: 60, floor_minor: 6_000, currency: "USD", ...body }),
    });
  const onSale = await listing({});
  expect(onSale.status, await onSale.clone().text()).toBe(409);
  expect(await onSale.text()).toContain("payee_required");
  const listed = await listing({ paused: true });
  expect(listed.ok, await listed.clone().text()).toBe(true);

  await page.getByRole("link", { name: "Clear filters" }).click();
  await expect(row).toBeVisible();

  // The edit: "Resume selling" in the account's editor. The console shows the API's refusal in
  // its own words, and the API's own read still says paused.
  await page.goto(`/dashboard/workspace?w=${workspaceId}&account=${account.id}`);
  const editor = page.getByTestId("workspace-account-editor");
  await editor.getByRole("button", { name: "Resume selling" }).click();
  await expect(editor.getByRole("alert").filter({ hasText: "payee" })).toContainText(
    "an account is put on sale only once it is",
  );
  await expect(editor.getByRole("button", { name: "Resume selling" })).toBeVisible();
  const pulled = await fetch(`${API}/v1/seller-workspace/accounts/${account.id}`, {
    headers: { "x-ever-now-session": token, "ever-now-workspace": workspaceId ?? "" },
  });
  expect(pulled.status).toBe(200);
  expect(((await pulled.json()) as { paused: boolean }).paused).toBe(true);

  // What a buyer gets is asked about on a fixed price only, and this listing sells by bids.
  await expect(page.getByTestId("workspace-settlement")).toHaveCount(0);
  const fixed = await listing({
    paused: true,
    mode: "fixed_price",
    list_price_minor: 6_500,
    offers: [{ hours: 10, discount_bps: 500 }],
  });
  expect(fixed.ok, await fixed.clone().text()).toBe(true);
  await page.reload();
  await expect(editor).toContainText("sold as 60-minute blocks");
  const choice = page.getByTestId("workspace-settlement");
  await expect(choice.getByLabel("One block of time")).toBeChecked();
  await choice.getByLabel("Hours to use over weeks").check();
  await choice.getByLabel("Days the hours can be used").fill("20");
  await choice.getByRole("button", { name: "Save what a buyer gets" }).click();
  await expect(choice.getByRole("alert")).toContainText("from 30 to 365");
  await choice.getByLabel("Hours to use over weeks").check();
  await choice.getByLabel("Days the hours can be used").fill("60");
  await choice.getByRole("button", { name: "Save what a buyer gets" }).click();
  await expect(editor).toContainText("sold as hours to use within 60 days");
  const sold = await fetch(`${API}/v1/seller-workspace/accounts/${account.id}/listing`, {
    headers: { "x-ever-now-session": token, "ever-now-workspace": workspaceId ?? "" },
  });
  // The rest of the listing is as the API wrote it: the console changed the one thing it asked about.
  const terms = await sold.json();
  expect(terms.offers).toContainEqual(expect.objectContaining({ hours: 10, discount_bps: 500 }));
  expect(terms).toMatchObject({
    settlement: "pool",
    pool_validity_days: 60,
    block_minutes: 60,
    floor_minor: 6_000,
    mode: "fixed_price",
    list_price_minor: 6_500,
    paused: true,
  });

  // Optional protection leaves the owner free to issue a credential on this stack.
  const credentials = page.getByTestId("workspace-credentials");
  await credentials.getByLabel("Name").fill("ever-ops");
  await expect(credentials.getByLabel("Your second-factor code")).toHaveCount(0);
  await credentials.locator('input[value="events.read"]').check();
  await credentials.getByRole("button", { name: "Mint a credential" }).click();
  await expect(page.getByTestId("workspace-token")).toBeVisible();
});

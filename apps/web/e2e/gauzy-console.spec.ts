// SPDX-License-Identifier: Apache-2.0
/**
 * The Gauzy time feed in the console, on the real stack (spec 041) — the part this stack can
 * show.
 *
 * # What this stack cannot show, and where it is shown instead
 *
 * This stack runs the API WITHOUT the Gauzy plugin (`EVER_NOW_GAUZY` unset), and it could not run it
 * against a fake Gauzy as it stands: the fake is an in-process Rust fixture (the `fake` feature of
 * `ever-now-gauzy-client`), not a server this suite can boot, and the loopback door the API would need
 * to reach one opens only on the fake rail, which this stack's API deliberately does not compose
 * (`ELEMENT_POSTURE` in `global-setup.ts`). So connect → map → a slot record written to Gauzy is
 * proved in the Rust suites against the fake (`crates/plugins/gauzy/tests/connector.rs`,
 * `crates/api/tests/gauzy.rs`, `crates/integration-tests/tests/gauzy_connector.rs`), and the
 * console's forms, their request shapes and the token's absence in
 * `src/gauzy-console.ssr.test.tsx`.
 *
 * # What only this stack shows
 *
 * That the page's reading of "off" is the real API's answer: every Gauzy route here is the
 * router's own `404`, and both pages that carry the feed say it is not enabled, in a sentence, on
 * a `200` page, with no form and no error.
 */

import { expect, test } from "@playwright/test";
import { API, putListing, sellerSession, sessionFor, signInBrowser, uniqueHandle } from "./helpers";

const OFF = "The Gauzy feed is not enabled on this deployment.";

test("without the plugin, the workspace console says the Gauzy feed is not enabled", async ({
  page,
  context,
}) => {
  const person = uniqueHandle("gzowner");
  await signInBrowser(context, person);
  const token = await sessionFor(person);

  await page.goto("/dashboard/workspace");
  const create = page.getByTestId("workspace-create");
  await expect(create).toBeVisible();
  await create.getByLabel("Name").fill(`Gauzy ${person}`);
  await create.getByRole("button", { name: "Open the workspace" }).click();
  await expect(page.getByTestId("workspace-overview")).toContainText(`Gauzy ${person}`);
  const workspaceId = new URL(page.url()).searchParams.get("w") ?? "";

  // The API's own answer for this workspace: the route does not exist on this stack.
  const read = await fetch(`${API}/v1/seller-workspace/gauzy`, {
    headers: { "x-ever-now-session": token, "ever-now-workspace": workspaceId },
  });
  expect(read.status, await read.clone().text()).toBe(404);
  // Control: the same session and workspace read the workspace itself.
  const overview = await fetch(`${API}/v1/seller-workspace`, {
    headers: { "x-ever-now-session": token, "ever-now-workspace": workspaceId },
  });
  expect(overview.status).toBe(200);

  const response = await page.goto(`/dashboard/workspace?w=${workspaceId}`);
  expect(response?.status()).toBe(200);
  const feed = page.getByTestId("workspace-gauzy");
  await expect(feed).toHaveAttribute("data-gauzy-state", "off");
  await expect(feed).toContainText(OFF);
  await expect(feed.locator("form")).toHaveCount(0);
  await expect(feed.getByRole("alert")).toHaveCount(0);
});

test("without the plugin, the seller's settings say the Gauzy feed is not enabled", async ({
  page,
  context,
}) => {
  const handle = uniqueHandle("gzseller");
  await signInBrowser(context, handle);
  const token = await sellerSession(handle);
  await putListing(handle, { blockMinutes: 60, floorMinor: 500 }, token);

  const read = await fetch(`${API}/v1/my/gauzy`, { headers: { "x-ever-now-session": token } });
  expect(read.status, await read.clone().text()).toBe(404);

  const response = await page.goto("/dashboard/settings");
  expect(response?.status()).toBe(200);
  // Control: the settings themselves rendered around it.
  await expect(page.locator("[data-dash-terms]")).toBeVisible();
  const feed = page.getByTestId("settings-gauzy");
  await expect(feed).toHaveAttribute("data-gauzy-state", "off");
  await expect(feed).toContainText(OFF);
  await expect(feed.locator("form")).toHaveCount(0);
});

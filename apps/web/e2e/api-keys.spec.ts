// SPDX-License-Identifier: Apache-2.0
/**
 * The key desk on the Developers page: an operator issues a key, the agent buys with it, and the
 * operator reads what it used.
 */

import { expect, test } from "@playwright/test";
import {
  API,
  gotoDashboard,
  launchPosture,
  putListing,
  sellerSession,
  signInBrowser,
  sql,
  uniqueHandle,
} from "./helpers";

test("the operator reads what each key used, and what a revoked one had", async ({
  page,
  context,
}) => {
  test.skip(launchPosture, "a bid goes through a checkout in this posture");
  const seller = uniqueHandle("e2e-key-s");
  await sellerSession(seller);
  await putListing(seller, { floorMinor: 1_000 });

  const operator = uniqueHandle("e2e-key-op");
  const account = await signInBrowser(context, operator);
  // A key is issued to an account that bought something before.
  await sql("UPDATE account SET activated_at = now() WHERE id = $1", [account]);

  await gotoDashboard(page, "developers");
  await page.getByLabel("Name", { exact: true }).fill("booking-agent");
  await page.getByLabel("Most one purchase may be").fill("20");
  await page.getByLabel("Most it may spend in a day").fill("60");
  await page.getByRole("button", { name: "Issue key" }).click();
  const key = (await page.locator("[data-issued-key]").innerText()).trim();

  await gotoDashboard(page, "developers");
  const usage = page.locator("[data-key-row] [data-key-usage]");
  await expect(usage).toHaveText("Nothing used so far");

  const bid = await fetch(`${API}/v1/sellers/${seller}/bids`, {
    method: "POST",
    headers: { "content-type": "application/json", authorization: `Bearer ${key}` },
    body: JSON.stringify({
      bidder: "ignored",
      amount_minor: 1_250,
      currency: "USD",
      idempotency_key: uniqueHandle("key-bid"),
    }),
  });
  expect(bid.status, await bid.text()).toBe(200);

  await gotoDashboard(page, "developers");
  await expect(usage).toHaveText(
    "Used 12.50 USD of 60 USD in the last 24 hours, 12.50 USD since it was issued",
  );

  await page.locator("[data-key-row]").getByRole("button", { name: "Revoke" }).click();
  await expect(page.locator('[data-key-row][data-key-revoked="yes"]')).toBeVisible();
  await expect(usage).toHaveText("Used 12.50 USD since it was issued");
});

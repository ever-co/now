// SPDX-License-Identifier: Apache-2.0
/**
 * A purchase of hours that are used over weeks, as its buyer reads it (spec 039 FR-025).
 *
 * The payment and the seller's reports are written in SQL: this stack has no payment rail, and the
 * path that books them is covered over HTTP by `crates/integration-tests/tests/minute_pools.rs`. What
 * is tested here is the page: who reads it, what it says, and that its request reaches the API.
 */
import { expect, test } from "@playwright/test";
import {
  accountIdOf,
  gotoDashboard,
  putListing,
  sellerSession,
  signInBrowser,
  sql,
  uniqueHandle,
} from "./helpers";

/** Ten hours for $290.00 that started two days ago, with two days of them reported. */
async function hoursBought(seller: string, buyer: string): Promise<string> {
  const slot = `hours-${seller}`;
  const capture = `bid:${slot}:capture`;
  await sql(
    `INSERT INTO p_auction.slot
       (id, seller, buyer, amount_minor, charged_minor, currency, start_at, end_at, status,
        release_state, capture_ref, settled_at, contact_exchanged_at, created_at)
     VALUES ($1, $2, $3, 29000, 30450, 'USD', now() - interval '2 days', now() + interval '88 days',
             'scheduled', 'none', $4, now() - interval '2 days', now() - interval '2 days',
             now() - interval '2 days')`,
    [slot, seller, buyer, capture],
  );
  await sql(
    `INSERT INTO ever_now_rail_call
       (movement_key, entry_id, entry_ulid, op, rail, plugin, command, state, idempotency_key)
     VALUES ($1, 0, $2, 'capture', 'seeded', 'auction', '{}', 'succeeded', $2)`,
    [`money.captured|auction:${capture}`, slot],
  );
  await sql(
    `INSERT INTO p_auction.pool
       (id, slot_id, workspace_id, currency, price_minor, buyer_fee_minor, unit, minutes_total,
        drawn_minutes, settled_price_minor, settled_fee_minor, starts_at, expires_at, first_purchase,
        created_at)
     VALUES ($1, $1, $2, 'USD', 29000, 1450, 'instance_minutes', 600, 150, 7250, 362,
             now() - interval '2 days', now() + interval '88 days', true, now() - interval '2 days')`,
    [slot, `ws-${seller}`],
  );
  const days: [number, number, string][] = [
    [2, 60, "Read the worker and wrote down its retry rules."],
    [1, 90, "Moved the <b>queue</b> worker, with its tests."],
  ];
  for (const [ago, minutes, summary] of days) {
    const version = `${slot}-${ago}`;
    await sql(
      `INSERT INTO p_auction.usage_report
         (id, report_id, workspace_id, engagement_ref, profile_handle, billing_day, billing_tz,
          status, version, previous_minutes, minutes, unit, work_summary, idempotency_key,
          fingerprint, acknowledgement, accepted_at)
       VALUES ($1, $1, $2, 'engagement', $3, (now() - make_interval(days => $4))::date, 'UTC',
               'final', 1, 0, $5, 'instance_minutes', $6, $1, $1, '{}', now())`,
      [version, `ws-${seller}`, seller, ago, minutes, summary],
    );
    await sql(
      "INSERT INTO p_auction.pool_draw (version_id, pool_id, minutes) VALUES ($1, $2, $3)",
      [version, slot, minutes],
    );
  }
  return slot;
}

test("a buyer reads each day of their hours and asks for the unused ones back", async ({
  page,
  context,
}) => {
  const seller = uniqueHandle("hours");
  await putListing(seller, {}, await sellerSession(seller));
  const buyer = uniqueHandle("hoursbuyer");
  await signInBrowser(context, buyer);
  const slot = await hoursBought(seller, await accountIdOf(buyer));

  // The list says how many hours are left, not how long the weeks are that they can be used in.
  await gotoDashboard(page, "purchases");
  const row = page.locator(`[data-purchase="${slot}"]`);
  await expect(row).toContainText("In use");
  await expect(row).toContainText("7 h 30 min of 10 h left");
  await row.getByRole("link", { name: "See each day's hours" }).click();
  await expect(page).toHaveURL(/\/dashboard\/hours\?purchase=/);

  await expect(page.getByRole("heading", { level: 1 })).toHaveText(`Your hours with ${seller}`);
  const days = page.getByRole("table", { name: "Hours used each day" });
  await expect(days.locator("tbody tr")).toHaveCount(2);
  await expect(days).toContainText("1 h 30 min");
  // The seller's words are text, whatever they hold.
  await expect(days).toContainText("Moved the <b>queue</b> worker, with its tests.");

  // A table of days never makes a phone scroll sideways.
  await page.setViewportSize({ width: 375, height: 812 });
  const wider = await page.evaluate(
    () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
  );
  expect(wider).toBe(0);

  await page.getByRole("button", { name: "Return my unused hours" }).click();
  await expect(page.locator("[data-money-back]")).toContainText("You asked for");
  await expect(page.getByRole("button", { name: "Return my unused hours" })).toHaveCount(0);
  const [asked] = await sql<{ asked: boolean }>(
    "SELECT money_back_asked_at IS NOT NULL AS asked FROM p_auction.pool WHERE slot_id = $1",
    [slot],
  );
  expect(asked?.asked).toBe(true);

  // The control: how much somebody used is their own business, and their seller's.
  await signInBrowser(context, uniqueHandle("stranger"));
  const answer = await page.goto(`/dashboard/hours?purchase=${slot}`);
  expect(answer?.status()).toBe(404);
  await expect(page.locator("main")).toContainText("You have no purchase at this address");
  await expect(page.locator("main")).not.toContainText(seller);
});

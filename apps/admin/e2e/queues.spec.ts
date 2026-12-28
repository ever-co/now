// SPDX-License-Identifier: Apache-2.0
import { expect, test } from "@playwright/test";

import { signedInHolder, sql } from "./helpers";

/**
 * The queues, and the two empty states that must not read as "a quiet day".
 *
 * # D85 §3's dead-screen tell
 *
 * *"A silent hold-everything is indistinguishable from a quiet day."* This stack boots without an
 * `OPENROUTER_API_KEY` and without the loopback allow-all door, so its screen is **unconfigured** —
 * which under strict hold means nothing publishes at all. That is exactly the state the desk must
 * not render as calm, and it is the state these tests assert on.
 *
 * # D76's queue is empty because nothing can file
 *
 * Not "no results". The escrow refusal path is not in force, so the appeals queue is correct and
 * empty — and the page has to say which, or somebody later reports appeals as broken.
 */

test("an empty moderation queue states the screen's health beside it", async ({ page }) => {
  await signedInHolder(page, "queue", ["moderation.review"]);
  await page.goto("/moderation");

  await expect(page.getByText(/Nothing is held/i)).toBeVisible();
  // The line that makes an empty queue readable. Without it, a dead screen and a quiet Tuesday
  // render identically — which is the outage detector failing at its only job.
  await expect(page.getByText(/EVERY submission is being held/i)).toBeVisible();
  await expect(page.getByText(/read the line above before treating that as calm/i)).toBeVisible();
});

test("the desk repeats the screen's state beside the queue count", async ({ page }) => {
  await signedInHolder(page, "desk-health", ["moderation.review"]);
  await page.goto("/");
  await expect(page.getByText(/The moderation screen/i)).toBeVisible();
  await expect(page.getByText(/Nothing is publishing/i)).toBeVisible();
});

test("the appeals queue says WHY it is empty, and never 'no results'", async ({ page }) => {
  await signedInHolder(page, "appeals", ["appeal.rule"]);
  await page.goto("/appeals");

  const empty = page.locator(".empty");
  await expect(empty).toContainText(/No appeals — and none can exist yet/i);
  // Scoped to the empty-state block: the standing money banner also cites D76, and an unscoped
  // match would pass on the banner while the empty state said nothing at all.
  await expect(empty).toContainText(/D76/);
  // The standing banner, on every appeal surface.
  await expect(page.getByText(/No appeal outcome moves money/i)).toBeVisible();
});

test("ruling an appeal records the outcome and writes no ledger entry", async ({ page }) => {
  const holder = await signedInHolder(page, "ruler", ["appeal.rule", "evidence.review"]);

  // Filed the way the escrow lane will file it when D76 lands. No route does this today, which is
  // why the queue is empty in production.
  const id = `01APPEAL${Date.now()}`.slice(0, 26).toUpperCase();
  await sql(
    `INSERT INTO p_moderation.appeal
       (id, slot_id, seller_handle, buyer_account_id, refusal_reason, seller_statement, evidence)
     VALUES ($1, 'slot-e2e', 'seller-e2e', 'buyer-e2e', 'the call never happened',
             'I was there for the full hour.',
             '[{"url_as_submitted":"https://example.test/rec","submitted_at":"2026-09-01T10:00:00Z"}]'::jsonb)`,
    [id],
  );

  const before = await sql<{ n: string }>("SELECT count(*)::text AS n FROM ledger_entry");

  await page.goto(`/appeals/${id}`);
  await expect(page.getByRole("heading", { name: /Appeal by seller-e2e/i })).toBeVisible();
  // Evidence is visible because this holder also has `evidence.review`, and it is labelled as an
  // unverified assertion (D87) rather than as something Ever Now checked.
  await expect(page.getByText("I was there for the full hour.")).toBeVisible();
  await expect(page.getByText("unverified").first()).toBeVisible();

  await page.getByLabel(/Reason/i).fill("the recording shows the full hour");
  await page.getByRole("button", { name: /Uphold/i }).click();
  await expect(page.getByText(/does not reverse a refund/i).first()).toBeVisible();

  const after = await sql<{ n: string }>("SELECT count(*)::text AS n FROM ledger_entry");
  expect(after[0]?.n, "an appeal ruling must not write a ledger entry (D76 §3, D97 §2)").toBe(
    before[0]?.n,
  );

  // THE CONTROL for the assertion above (constitution rule 2.1). Nothing in the admin stack can
  // write a ledger entry, so `before === after` is true whether or not `rule_appeal` moves money:
  // delete the entire no-money guard from the route and this test stays green. A known-dirty
  // write proves the counter is live and that this query observes it — which is what turns the
  // equality above from a tautology into a measurement.
  //
  // Written by hand rather than through a route because there is deliberately no route: the money
  // rail is the payments lane's, and an appeal outcome may never reach it (D76 §3). `ledger_entry` is
  // append-only by trigger, and the balance constraint fires on POSTINGS, so a bare entry is a
  // legal row that leaves the chain untouched for anything that reads postings.
  await sql(
    `INSERT INTO ledger_entry (ulid, kind, reference, platform_entity, prev_hash, hash)
     VALUES ($1, 'e2e.control', 'appeal-control', 'ever-technologies-ltd', '', 'e2e-control-hash')`,
    [`01LEDGERCTRL${Date.now()}`.slice(0, 26).toUpperCase()],
  );
  const moved = await sql<{ n: string }>("SELECT count(*)::text AS n FROM ledger_entry");
  expect(
    Number(moved[0]?.n),
    "the control: a real ledger write DOES move the counter this test reads",
  ).toBe(Number(after[0]?.n) + 1);

  const ruled = await sql<{ state: string; discounts_refusal: boolean; ruled_by: string }>(
    "SELECT state, discounts_refusal, ruled_by FROM p_moderation.appeal WHERE id = $1",
    [id],
  );
  expect(ruled[0]?.state).toBe("upheld");
  // D97 §2: the seller-side refusal rate counts net of upheld appeals.
  expect(ruled[0]?.discounts_refusal).toBe(true);
  expect(ruled[0]?.ruled_by).toBe(holder.id);

  const audited = await sql<{ n: string }>(
    `SELECT count(*)::text AS n FROM staff_audit
      WHERE actor_id = $1 AND scope = 'appeal.rule' AND action = 'appeal.rule'
        AND outcome = 'allowed'`,
    [holder.id],
  );
  expect(audited[0]?.n, "the ruling is audited under the scope it relied on").not.toBe("0");
});

test("without evidence.review the appeal says which capability is missing, not that there is none", async ({
  page,
}) => {
  // "There is nothing here" and "you may not see what is here" are different facts, and a reviewer
  // ruling on the second while believing the first would rule wrongly.
  await signedInHolder(page, "no-evidence", ["appeal.rule"]);
  const id = `01NOEV${Date.now()}`.slice(0, 26).toUpperCase();
  await sql(
    `INSERT INTO p_moderation.appeal
       (id, slot_id, seller_handle, buyer_account_id, refusal_reason, seller_statement, evidence)
     VALUES ($1, 'slot-x', 'seller-x', 'buyer-x', 'no show', 'A secret statement.', '[]'::jsonb)`,
    [id],
  );

  await page.goto(`/appeals/${id}`);
  await expect(page.getByText("evidence.review")).toBeVisible();
  await expect(page.getByText(/you are not being told it has none/i)).toBeVisible();
  await expect(page.getByText("A secret statement.")).toHaveCount(0);
});

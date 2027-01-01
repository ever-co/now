// SPDX-License-Identifier: Apache-2.0
/**
 * The staff desk passes axe at WCAG 2.2 AA, the level `apps/web/e2e/a11y.spec.ts` holds the site to.
 *
 * Axe reports nothing for markup that is not there, so every scan first asserts the page's status
 * and heading. A refusal carries the heading of the page it refuses, so the heading alone would let
 * one pass in its place.
 *
 * This file writes a held text and an open appeal, and `queues.spec.ts` asserts both queues empty.
 * The suite runs its files one at a time in name order, which is why this one sorts last.
 */

import AxeBuilder from "@axe-core/playwright";
import { expect, type Page, test } from "@playwright/test";

import { signedInHolder, signIn, sql, uniqueEmail } from "./helpers";

const TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];
const WIDTHS = [1280, 390] as const;

/** Every violation on `path` at each width, once it answered `status` with `heading` on screen. */
async function violations(
  page: Page,
  path: string,
  heading: string,
  status = 200,
): Promise<string[]> {
  const found: string[] = [];
  for (const width of WIDTHS) {
    await page.setViewportSize({ width, height: 844 });
    const response = await page.goto(path);
    expect(response?.status(), path).toBe(status);
    await expect(page.getByRole("heading", { level: 1, name: heading })).toBeVisible();
    const results = await new AxeBuilder({ page }).withTags(TAGS).analyze();
    for (const violation of results.violations) {
      const where = violation.nodes.map((node) => node.target.join(" ")).join(", ");
      found.push(`${path} at ${width}: ${violation.id}: ${violation.help} (${where})`);
    }
  }
  return found;
}

test("the pages before sign-in pass axe", async ({ page }) => {
  const found = [
    ...(await violations(page, "/login", "Staff sign-in")),
    ...(await violations(page, "/login/check", "Check your mail")),
    ...(await violations(
      page,
      "/login/verify?token=never-issued",
      "That link no longer works",
      401,
    )),
    ...(await violations(page, "/no-such-page", "Not found", 404)),
  ];
  expect(found).toEqual([]);
});

test("the desk, a refusal and the enrolment page pass axe for an account that holds nothing", async ({
  page,
}) => {
  await signIn(page, uniqueEmail("axe-nothing"));
  const found = [
    ...(await violations(page, "/", "Staff desk")),
    ...(await violations(page, "/moderation", "Moderation queue", 403)),
    ...(await violations(page, "/2fa", "Second factor")),
  ];
  expect(found).toEqual([]);
});

test("every queue, record and form on the desk passes axe", async ({ page }) => {
  // Two widths of ten pages, each a navigation and an analysis, after a full enrolment.
  test.slow();
  const holder = await signedInHolder(page, "axe-desk", [
    "moderation.review",
    "appeal.rule",
    "evidence.review",
    "account.suspend",
    "ledger.read",
    "scope.grant",
  ]);

  const stamp = Date.now();
  const text = `01AXETEXT${stamp}`.slice(0, 26);
  await sql(
    `INSERT INTO p_moderation.submission
       (id, surface, subject_kind, subject_id, content, digest, state)
     VALUES ($1, 'profile.bio', 'handle', $2, 'An hour of careful help with your garden.', $1, 'held')`,
    [text, `axe-${stamp}`],
  );
  await sql(
    `INSERT INTO p_moderation.screen (submission_id, verdict, failure_class, model, policy_version)
     VALUES ($1, 'unavailable', 'timeout', 'e2e', 'e2e')`,
    [text],
  );
  await sql(
    `INSERT INTO p_moderation.review (submission_id, priority, due_at, state)
     VALUES ($1, 1, now() - interval '1 hour', 'open')`,
    [text],
  );
  const appeal = `01AXEAPPEAL${stamp}`.slice(0, 26);
  await sql(
    `INSERT INTO p_moderation.appeal
       (id, slot_id, seller_handle, buyer_account_id, refusal_reason, seller_statement, evidence)
     VALUES ($1, 'slot-axe', 'seller-axe', 'buyer-axe', 'the call never happened',
             'I was there for the full hour.',
             '[{"url_as_submitted":"https://example.test/rec","submitted_at":"2026-09-01T10:00:00Z"}]'::jsonb)`,
    [appeal],
  );

  const found = [
    ...(await violations(page, "/", "Staff desk")),
    ...(await violations(page, "/moderation", "Moderation queue")),
    ...(await violations(page, `/moderation/${text}`, "bio")),
    ...(await violations(page, "/appeals", "Appeals")),
    ...(await violations(page, `/appeals/${appeal}`, "Appeal by seller-axe")),
    ...(await violations(page, "/accounts", "Find an account")),
    ...(await violations(page, `/accounts/${holder.id}`, holder.email)),
    ...(await violations(page, "/ledger", "Ledger")),
    ...(await violations(page, "/scopes", "Capabilities")),
    ...(await violations(page, "/2fa", "Second factor")),
  ];
  expect(found).toEqual([]);
});

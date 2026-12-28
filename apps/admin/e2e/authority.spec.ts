// SPDX-License-Identifier: Apache-2.0
import { expect, test } from "@playwright/test";

import { enrolAndPresent, grantByHand, signedInHolder, signIn, uniqueEmail } from "./helpers";

/**
 * The gate, in a real browser: what the desk shows, what it refuses, and **the one reason it gives**.
 *
 * Every refusal here is paired with the same page opening under the condition that is supposed to
 * admit it. A suite of 403s on its own proves only that something went wrong, and is equally
 * consistent with a desk that refuses everybody.
 */

test("an anonymous visitor gets a real 403 that names the capability, not a blank page", async ({
  page,
}) => {
  const response = await page.goto("/ledger");
  // A real status line, not a 200 that says "forbidden" in body text — a soft 403 lies to
  // everything that reads a status instead of the words.
  expect(response?.status()).toBe(403);
  // Two separate facts, asserted separately. The alert says what to DO (there is no session), and
  // the prose says what this page NEEDS — a bare "the word appears somewhere" would pass on either
  // alone, which is how a refusal page ends up naming a capability and no remedy, or the reverse.
  await expect(page.getByRole("alert")).toContainText(/Sign in to act/i);
  await expect(page.locator("code", { hasText: "ledger.read" })).toBeVisible();
  // And no navigation at all: a link to a page that would refuse teaches nothing.
  await expect(page.getByRole("link", { name: "Moderation" })).toHaveCount(0);
});

test("a signed-in account with no capability is told THAT, and never told to sign in again", async ({
  page,
}) => {
  await signIn(page, uniqueEmail("nothing"));
  await page.goto("/");
  await expect(page.getByText(/holds no live capability/i)).toBeVisible();
  // The failure this prevents: told to sign in, a real person signs in — successfully — and lands
  // in exactly the same place, having learned nothing.
  await expect(page.getByText(/Everything on it is behind a session/i)).toHaveCount(0);
});

test("a granted capability is INERT until a factor is enrolled, and the desk says which", async ({
  page,
}) => {
  const email = uniqueEmail("inert");
  const id = await signIn(page, email);
  await grantByHand(id, ["moderation.review"]);

  const refused = await page.goto("/moderation");
  expect(refused?.status()).toBe(403);
  // The order matters: told "you do not hold moderation.review", this person would go and ask for
  // a grant they already have. Told the truth, they enrol and find it works.
  await expect(page.getByRole("alert")).toContainText(/inert until you enrol a second factor/i);
  await expect(page.getByText(/You do not hold moderation.review/i)).toHaveCount(0);

  // The desk explains the same state and offers the one link that resolves it.
  await page.goto("/");
  await expect(page.getByText(/none of them work yet/i)).toBeVisible();
  await expect(page.getByRole("link", { name: /enrol a second factor/i })).toBeVisible();

  // THE CONTROL: the same page, the same grant, after enrolment.
  await enrolAndPresent(page);
  const admitted = await page.goto("/moderation");
  expect(admitted?.status()).toBe(200);
  await expect(page.getByRole("heading", { name: "Moderation queue" })).toBeVisible();
});

test("the navigation renders exactly what the session's grants admit", async ({ page }) => {
  await signedInHolder(page, "nav", ["appeal.rule"]);
  await page.goto("/");

  // Scoped to the navigation landmark. The desk also links to /appeals from its cards, and an
  // unscoped "is there a link called Appeals" would pass on the card while the nav rendered
  // nothing — which is the exact bug this test exists to catch.
  const nav = page.getByRole("navigation", { name: "Staff desk" });
  await expect(nav.getByRole("link", { name: "Appeals" })).toBeVisible();
  await expect(nav.getByRole("link", { name: "Second factor" })).toBeVisible();
  // Not merely hidden — absent. The pages themselves still refuse a direct URL.
  for (const label of ["Moderation", "Ledger", "Accounts", "Capabilities"]) {
    await expect(nav.getByRole("link", { name: label })).toHaveCount(0);
  }

  const refused = await page.goto("/scopes");
  expect(refused?.status()).toBe(403);
  await expect(page.getByRole("alert")).toContainText("scope.grant");
});

test("holding one capability does not admit another's page", async ({ page }) => {
  // D26 §3's separation, from the desk's side: the person doing moderation is not automatically
  // the person who can read the money record.
  await signedInHolder(page, "separation", ["moderation.review"]);

  const own = await page.goto("/moderation");
  expect(own?.status()).toBe(200);

  const other = await page.goto("/ledger");
  expect(other?.status()).toBe(403);
  await expect(page.getByRole("alert")).toContainText(/You do not hold ledger.read/i);
});

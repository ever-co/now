// SPDX-License-Identifier: Apache-2.0
import { expect, test } from "@playwright/test";

import { magicLinkToken, uniqueEmail } from "./helpers";

/**
 * The two-step door (D12, D26, D97): a magic link, then a second factor.
 *
 * The step that matters most is the one between them — the link produces a session that can do
 * NOTHING. A suite that only checked "sign-in works" would pass against a door with one step.
 */

test("the sign-in page says there are two steps before anyone starts", async ({ page }) => {
  await page.goto("/login");
  await expect(page.getByRole("heading", { name: "Staff sign-in" })).toBeVisible();
  // Somebody who expects one step and gets two assumes something is broken.
  await expect(page.getByText(/does .*not.* switch your capabilities on/i)).toBeVisible();
});

test("requesting a link lands on the check page and says where the mail went", async ({ page }) => {
  const email = uniqueEmail("door");
  await page.goto("/login");
  await page.getByLabel("E-mail address").fill(email);
  await page.getByRole("button", { name: /send my sign-in link/i }).click();

  await expect(page.getByRole("heading", { name: "Check your mail" })).toBeVisible();
  // The address is echoed twice on this page — once as the destination and once inside the
  // dev-mailbox hint — so name the one that is the answer to "did I type it right".
  await expect(page.locator("strong", { hasText: email })).toBeVisible();
  // The dev-mail door is open in this stack, and the page is honest that no real mail was sent
  // rather than letting somebody wait for one.
  await expect(page.getByText(/No real mail was sent/i)).toBeVisible();
});

test("an implausible address is refused as an address, not as an outage", async ({ page }) => {
  await page.goto("/login");
  // `type=email` would block a truly malformed value in the browser, so this is one the browser
  // accepts and the API's shape check does not.
  await page.getByLabel("E-mail address").fill("nobody@invalid");
  await page.getByRole("button", { name: /send my sign-in link/i }).click();
  await expect(page.getByRole("alert")).toContainText(/does not look like an e-mail address/i);
});

test("following the link signs in and sends the person to the second factor, not the desk", async ({
  page,
}) => {
  const email = uniqueEmail("landing");
  const token = await magicLinkToken(email);
  await page.goto(`/login/verify?token=${token}`);

  // A session that has not presented a factor can read nothing, so the desk would be a page of
  // refusals. `/2fa` is step two.
  await expect(page).toHaveURL(/\/2fa$/);
  const cookies = await page.context().cookies();
  const session = cookies.find((cookie) => cookie.name === "ever_now_admin_session");
  expect(session, "the staff session cookie must be set on this origin").toBeTruthy();
  expect(session?.httpOnly, "no script has any business reading a staff token").toBe(true);
  // Its own name, so a copied cookie jar cannot confuse the two origins' sessions.
  expect(cookies.find((cookie) => cookie.name === "ever_now_session")).toBeUndefined();
});

test("a link works exactly once, and the second attempt is an honest 401 page", async ({
  page,
}) => {
  const email = uniqueEmail("once");
  const token = await magicLinkToken(email);

  const first = await page.goto(`/login/verify?token=${token}`);
  expect(first?.status()).toBeLessThan(400);

  await page.context().clearCookies();
  const second = await page.goto(`/login/verify?token=${token}`);
  expect(second?.status()).toBe(401);
  await expect(page.getByRole("heading", { name: /no longer works/i })).toBeVisible();
  // One verdict for expired, used and never-issued: there is no honest use for telling somebody
  // holding a token which kind of wrong it is.
  await expect(page.getByText(/has been used, has expired, or was never issued/i)).toBeVisible();
});

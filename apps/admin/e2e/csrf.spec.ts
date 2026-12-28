// SPDX-License-Identifier: Apache-2.0
import { expect, type Page, test } from "@playwright/test";

import { signedInHolder, sql, uniqueEmail } from "./helpers";

/**
 * A capability may not be exercised by a page that is not this one.
 *
 * # What was actually forgeable
 *
 * The staff cookie is `httpOnly` and `SameSite=Strict`, which reads like a CSRF defence until you
 * notice SameSite is scoped to the SITE: `now.ever.co`, other Ever sites and every provisioned
 * `*.ever.co` subdomain are same-site with `now-admin.ever.co`, and their forms carry the cookie.
 * Every mutation on this desk is a native `<form method="post">`, and SolidStart checks no origin —
 * so a form on any sibling could grant a capability, suspend an account, promote a payout tier,
 * rule an appeal, or re-mint the second factor (which supersedes all ten recovery codes) while the
 * audit row named the victim as the actor.
 *
 * # Why this posts to the action the PAGE rendered
 *
 * A server-function action id is a build-stable string an attacker gets the way any visitor does:
 * off a legitimately rendered page. Reading it out of the DOM is not cheating — it is the only
 * honest way to reproduce the attack, and treating that id as a secret is exactly the obscurity
 * this guard replaces.
 */

/**
 * The `action` the GRANT form posts to — the server-function endpoint, id and all.
 *
 * Located by the field it contains, never by position. An earlier version of this file took the
 * first `form[action*="_server"]` on the page and got the header's **sign-out** form: the forged
 * POST was refused, the assertions all passed, and the test proved nothing about granting. A
 * selector that can silently address a different form is the failure this helper exists to prevent,
 * so it asserts there is exactly one match.
 */
async function grantFormAction(page: Page): Promise<string> {
  const form = page.locator("form").filter({ has: page.locator("#grant-account") });
  await expect(form, "exactly one grant form on /scopes").toHaveCount(1);
  const action = await form.getAttribute("action");
  if (!action) throw new Error("the grant form has no action attribute");
  return action;
}

/** An account that exists to be acted upon. It has no session and never signs in. */
async function bystander(label: string): Promise<string> {
  const id = `01${label}${"0".repeat(26)}`.slice(0, 20).toUpperCase() + `${Date.now()}`.slice(-6);
  await sql("INSERT INTO account (id, email) VALUES ($1, $2)", [id, uniqueEmail(label)]);
  return id;
}

test("a form on a sibling subdomain cannot grant a capability", async ({ page }) => {
  await signedInHolder(page, "csrfvictim", ["scope.grant"]);
  const target = await bystander("CSRFTARGET");

  const before = await sql<{ n: string }>(
    "SELECT count(*)::text AS n FROM account_scope WHERE account_id = $1",
    [target],
  );
  expect(before[0]?.n, "the fixture starts with the target holding nothing").toBe("0");

  await page.goto("/scopes");
  const action = await grantFormAction(page);

  const forged = await page.request.post(action, {
    headers: { origin: "https://evil.ever.co" },
    // multipart, because that is what a native <form> posts and therefore what a cross-site form
    // can produce without a preflight. Sending JSON here would test a request no attacker can make.
    multipart: { account_id: target, scope: "account.suspend", reason: "csrf", granted: "yes" },
  });
  expect(forged.status(), "a cross-site POST is refused before any handler runs").toBe(403);
  expect(await forged.text()).toContain("cross-site request refused");

  const after = await sql<{ n: string }>(
    "SELECT count(*)::text AS n FROM account_scope WHERE account_id = $1",
    [target],
  );
  expect(after[0]?.n, "no capability may be granted by a page that is not this one").toBe("0");

  // THE CONTROL, same run, same cookie jar, same action id: the desk's own origin still works.
  // Without it this file passes just as happily against a server that refuses every POST — which
  // would take the whole desk down behind a green tick.
  const genuine = await page.request.post(action, {
    headers: { origin: "http://127.0.0.1:8895" },
    multipart: { account_id: target, scope: "account.suspend", reason: "control", granted: "yes" },
  });
  expect(genuine.status(), "the desk's own form is not refused").not.toBe(403);

  const controlled = await sql<{ n: string }>(
    "SELECT count(*)::text AS n FROM account_scope WHERE account_id = $1 AND revoked_at IS NULL",
    [target],
  );
  expect(controlled[0]?.n, "the same request from THIS origin does grant").toBe("1");
});

test("a cross-origin write to the API proxy is refused too", async ({ page }) => {
  await signedInHolder(page, "csrfproxy", ["moderation.review"]);

  const forged = await page.request.post("/v1/staff/moderation", {
    headers: { origin: "https://evil.ever.co", "content-type": "application/json" },
    data: { submission_id: "01NOPE", decision: "approve" },
  });
  expect(forged.status()).toBe(403);
  expect(await forged.text()).toContain("cross-site request refused");

  // Control: the same relay, same session, THIS origin — answered by the API on its own terms
  // (there is no such submission), never by the origin guard.
  const genuine = await page.request.post("/v1/staff/moderation", {
    headers: { origin: "http://127.0.0.1:8895", "content-type": "application/json" },
    data: { submission_id: "01NOPE", decision: "approve" },
  });
  expect(genuine.status(), "this origin reaches the API").not.toBe(403);
  expect(await genuine.text()).not.toContain("cross-site request refused");
});

test("reads are never blocked, whatever the origin claims", async ({ page }) => {
  await signedInHolder(page, "csrfread", ["moderation.review"]);
  const read = await page.request.get("/moderation", {
    headers: { origin: "https://evil.ever.co" },
  });
  expect(read.status()).toBe(200);
});

// SPDX-License-Identifier: Apache-2.0
/**
 * The magic-link flow, end to end and for real: request a link for a fresh address, find the
 * actual mail in the dev outbox (the e2e API runs with `EVER_NOW_DEV_MAIL=1` — global-setup sets
 * it), follow the link in a real browser, and hold every promise the flow makes — the cookie's
 * pinned attributes, the shell flipping to the signed-in app, the link dying after one use, and sign-out
 * killing the session on both sides.
 *
 * The mail's EXISTENCE is itself an assertion: the outbox row is written in the same
 * transaction as the token (`crates/auth::issue_login`), and a flow test that took the token
 * from the login response's dev convenience instead would pass with a broken outbox — the exact
 * component production depends on.
 *
 * The session token is used (as the header the web server forwards) but never printed — a
 * failing assertion must not leave a live credential in a CI log.
 *
 * Sign-out runs in a JavaScript-DISABLED context on purpose: the shell's form must work on
 * runtime-free pages, so the no-JS path is the one this suite pins. (An earlier draft of this
 * header called it a workaround for serve.mjs dropping POST bodies — that defect is fixed and
 * the browser-submitted form test below is its regression guard.)
 */

import { expect, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import { API } from "./helpers";

// The stack under test, from the one place that decides it. A copied literal here is what
// pointed this file at a stack that was not running the moment a second posture existed.
const WEB = E2E_WEB;

/** A unique address per run, in the reserved-for-testing TLD — reruns never collide. */
function uniqueEmail(): string {
  const entropy = Math.random().toString(36).slice(2, 8);
  return `e2e-login-${Date.now().toString(36)}-${entropy}@example.test`;
}

test("/login is a complete server-rendered form with a real post target", async () => {
  // Raw response, no browser: the property is that the form exists without JavaScript.
  const response = await fetch(`${WEB}/login`, { headers: { accept: "text/html" } });
  expect(response.status).toBe(200);
  const body = await response.text();

  expect(body).toContain('name="email"');
  expect(body).toContain('method="post"');
  // The action attribute must be the server function's real URL — that is what makes the
  // no-JS submit reach the handler instead of posting the page to itself.
  expect(body).toContain("/_server");
  // The copy's promises are the crate's real numbers (LOGIN_TOKEN_TTL = 15 min, single use).
  expect(body).toContain("works once and expires in 15 minutes");
  // A sign-in form is nobody's search result.
  expect(body).toContain('content="noindex"');
});

test("magic-link login: mail, verify, session, single use, sign out", async ({ page, browser }) => {
  const email = uniqueEmail();

  // 1. Request a link exactly as the login form's server action does.
  const requested = await fetch(`${API}/v1/auth/login`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ email }),
  });
  expect(requested.status).toBe(200);
  expect(((await requested.json()) as { ok: boolean }).ok).toBe(true);

  // 2. The mail exists in the dev outbox and carries the verification link.
  const mailbox = await fetch(`${API}/v1/dev/mail?to=${encodeURIComponent(email)}`);
  expect(mailbox.status).toBe(200);
  const { mail } = (await mailbox.json()) as { mail: { subject: string; body: string }[] };
  expect(mail.length).toBeGreaterThan(0);
  const link = (mail[0]?.body ?? "").match(/login\/verify\?token=[0-9a-f]+/);
  expect(link, "the mail body must carry the verification link").not.toBeNull();
  const verifyUrl = `${WEB}/${link?.[0]}`;

  // 3. Follow the link in the browser: verified server-side, cookie set, redirected to the
  // dashboard. The dashboard page itself is landing concurrently — whether it answers 200 or
  // its reserved-name 404 today, the URL and the SESSION must be real either way.
  await page.goto(verifyUrl);
  await expect(page).toHaveURL(/\/dashboard/);

  const cookies = await page.context().cookies(WEB);
  const session = cookies.find((cookie) => cookie.name === "ever_now_session");
  expect(session, "the verify response must set the session cookie").toBeDefined();
  // The pinned contract, attribute for attribute (Secure stays off: this stack is http).
  expect(session?.httpOnly).toBe(true);
  expect(session?.sameSite).toBe("Lax");
  expect(session?.path).toBe("/");
  expect(session?.secure).toBe(false);

  // /v1/me recognises the cookie's value through the same header the web server forwards —
  // the whole point of the one-credential-shape contract.
  const me = await page.request.get(`${API}/v1/me`, {
    headers: { "x-ever-now-session": session?.value ?? "" },
  });
  expect(me.status()).toBe(200);
  expect(((await me.json()) as { email: string }).email).toBe(email);

  // 4. The shell knows, server-side: the app's sidebar with this person's menu, and no way to sign in.
  const side = page.locator(".app-side");
  await expect(side.getByRole("button", { name: "Your menu" })).toBeVisible();
  await expect(side.getByRole("link", { name: "Overview" })).toBeVisible();
  await expect(page.getByRole("link", { name: "Sign in" })).toHaveCount(0);

  // 5. The link works exactly ONCE: the second visit is the honest dead end with a real 401 —
  // and it must not disturb the session already held.
  const second = await page.goto(verifyUrl);
  expect(second?.status()).toBe(401);
  await expect(page.locator("h1")).toHaveText("This link is expired or already used");
  // A page of the website, whose header offers a signed-in person the way back into the app.
  await expect(
    page.locator("header.site-head").getByRole("link", { name: /Dashboard/ }),
  ).toBeVisible();

  // 6. Sign out — exercised through the NATIVE form path, in a JavaScript-disabled context
  // seeded with the same session cookie. Deliberate: the shell serves runtime-free pages, so
  // its sign-out form MUST work with no runtime at all — the stronger claim. (Body-carrying
  // POSTs through serve.mjs have their own regression test at the bottom of this file.)
  const noJs = await browser.newContext({ javaScriptEnabled: false });
  await noJs.addCookies([
    {
      name: "ever_now_session",
      value: session?.value ?? "",
      url: WEB,
      httpOnly: true,
      sameSite: "Lax" as const,
    },
  ]);
  const quiet = await noJs.newPage();
  // A runtime-free page on purpose: this also proves the shell's session zone renders
  // signed-in state as plain server HTML where no framework will ever hydrate it.
  await quiet.goto(`${WEB}/tags`);
  // The menu is the browser's own popover, so it opens with no script too.
  await quiet.getByRole("button", { name: "Your menu" }).click();
  await quiet.locator(".app-side").getByRole("button", { name: "Sign out" }).click();

  // The no-JS action path answers a real redirect; the browser lands on the board, signed out.
  await expect(quiet).toHaveURL(`${WEB}/`);
  await expect(
    quiet.locator("header.site-head").getByRole("link", { name: "Sign in" }),
  ).toBeVisible();
  await expect(quiet.locator(".app-side")).toHaveCount(0);
  const after = await noJs.cookies(WEB);
  expect(after.find((cookie) => cookie.name === "ever_now_session")).toBeUndefined();

  // Revoked SERVER-side too — the old token must stop answering, not merely stop being sent.
  const revoked = await quiet.request.get(`${API}/v1/me`, {
    headers: { "x-ever-now-session": session?.value ?? "" },
  });
  expect(revoked.status()).toBe(401);
  await noJs.close();
});

test("the login form submits from a real browser, body intact through the production server", async ({
  page,
}) => {
  // What this pins: serve.mjs builds the SSR Request WITH the incoming body. Without it, every
  // body-carrying server-function POST dies behind the production server while working under
  // `vite dev` — and the e2e stack runs serve.mjs, which makes this test the guard. A submitted
  // form that reaches the action proves the body crossed.
  const email = uniqueEmail();
  await page.goto("/login");
  await page.getByLabel("E-mail address").fill(email);
  await page.getByRole("button", { name: "Send my sign-in link" }).click();

  // The action answered: the browser lands on the check page with the address echoed…
  await expect(page).toHaveURL(/\/login\/check/);
  await expect(page.locator("main")).toContainText(email);

  // …and the SERVER really did the work — the mail is in the outbox. Without this half, a
  // page that redirected without acting would pass.
  const mailbox = await fetch(`${API}/v1/dev/mail?to=${encodeURIComponent(email)}`);
  const { mail } = (await mailbox.json()) as { mail: { body: string }[] };
  expect(mail.length).toBeGreaterThan(0);
  expect(mail[0]?.body ?? "").toMatch(/login\/verify\?token=[0-9a-f]+/);
});

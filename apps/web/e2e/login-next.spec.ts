// SPDX-License-Identifier: Apache-2.0
/**
 * The `?next=` allowlist proven where it actually matters: a real browser, the real magic-link
 * flow, and a destination an attacker chose.
 *
 * `src/safe-next.test.ts` pins the predicate — but a correct predicate nobody consults passes
 * every one of those tests while the door redirects wherever it is told. What this file holds is
 * the WIRING: that the parameter a visitor arrives at `/login` with survives the round trip
 * (hidden field → cookie → the redirect that ends verification), and that a hostile one cannot
 * take the browser off ever now's origin.
 *
 * The legitimate `/tags` case is not decoration — it is the control. A flow that dropped `next`
 * entirely, or one that refused every sign-in, would pass the hostile half on its own; only the
 * pair distinguishes "the allowlist works" from "nothing works".
 *
 * The mail is fetched from the dev outbox and followed like a human would, exactly as
 * `login.spec.ts` does: taking the token from the login response's dev convenience instead would
 * skip the component production actually depends on. The session token is never printed.
 */

import { type BrowserContext, expect, type Page, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import { API, putListing, uniqueHandle } from "./helpers";

// The stack under test, from the one place that decides it. A copied literal here is what
// pointed this file at a stack that was not running the moment a second posture existed.
const WEB = E2E_WEB;

/** A unique address per test — reruns against a dirty database never collide. */
function uniqueEmail(): string {
  const entropy = Math.random().toString(36).slice(2, 8);
  return `e2e-next-${Date.now().toString(36)}-${entropy}@example.test`;
}

/**
 * Signs one fresh visitor in through the whole door, starting at `/login?next=<requested>`:
 * submits the real form, finds the real mail, follows the real link. Asserts nothing about the
 * destination — where the browser ends up is the only thing this file is about, so that belongs
 * to the caller.
 */
async function signInWanting(page: Page, requested: string): Promise<void> {
  await page.goto(`${WEB}/${await requestLink(page, requested)}`);
}

/**
 * The first half of the door: submit the real form at `/login?next=<requested>` and return the
 * verification path from the real mail, WITHOUT following it.
 *
 * Split out because the login page rewrites the destination cookie as it renders. A test that
 * wants to hand the last hop a value the earlier hops would have refused has to get in after
 * that write and before the link is followed — which is exactly this seam.
 */
async function requestLink(page: Page, requested: string): Promise<string> {
  const email = uniqueEmail();

  await page.goto(`/login?next=${encodeURIComponent(requested)}`);
  await page.getByLabel("E-mail address").fill(email);
  await page.getByRole("button", { name: "Send my sign-in link" }).click();
  await expect(page).toHaveURL(/\/login\/check/);

  const mailbox = await fetch(`${API}/v1/dev/mail?to=${encodeURIComponent(email)}`);
  expect(mailbox.status).toBe(200);
  const { mail } = (await mailbox.json()) as { mail: { body: string }[] };
  const link = (mail[0]?.body ?? "").match(/login\/verify\?token=[0-9a-f]+/);
  expect(link, "the mail body must carry the verification link").not.toBeNull();
  return link?.[0] ?? "";
}

test("a hostile next cannot take the browser off ever now's origin", async ({ page }) => {
  await signInWanting(page, "https://evil.example");

  // The property, stated the way a browser sees it: whatever else happened, this visitor is on a
  // ever now URL. (`.example` never resolves, so an actual off-site hop would fail loudly too — but
  // that is luck, and this assertion is what would still catch a host that does resolve.)
  expect(page.url().startsWith(`${WEB}/`), `landed on ${page.url()}`).toBe(true);
  // …and on the default specifically, not on some half-applied destination.
  await expect(page).toHaveURL(`${WEB}/dashboard`);

  // The control that makes the assertions above mean something: this is a signed-in visitor who
  // was merely refused a destination, NOT a sign-in that failed. Without it, a flow that rejected
  // the whole login — or never set a session — would pass everything above.
  await expect(page.locator(".app-side").getByRole("button", { name: "Your menu" })).toBeVisible();
});

test("a legitimate next lands the visitor exactly where they were headed", async ({ page }) => {
  await signInWanting(page, "/tags");

  // The other half of the pair: `next` is genuinely honoured, so the refusal above is the
  // allowlist working and not the parameter being ignored.
  await expect(page).toHaveURL(`${WEB}/tags`);
  // The URL alone would also be satisfied by a redirect onto a 404 wearing that path.
  await expect(page.locator("h1")).toHaveText("Tags");

  // Same session control, on a runtime-free route: the shell renders signed-in state as plain
  // server HTML, so the destination was reached WITH the session, not instead of it.
  await expect(page.locator(".app-side").getByRole("button", { name: "Your menu" })).toBeVisible();
});

test("a seller's page, /@handle, is a destination the sign-in honours", async ({ page }) => {
  // 2026-12-12: the seller's page moved to `/@{handle}`, and the header's Sign in link on it carries
  // that address as `next`. `safeNext` refused every `@` before, so a visitor who signed in from a
  // seller's page landed on the dashboard instead of back on the page.
  const handle = uniqueHandle("e2e-next-at");
  await putListing(handle, { blockMinutes: 60, floorMinor: 7000, currency: "USD" });

  await signInWanting(page, `/@${handle}`);
  await expect(page).toHaveURL(`${WEB}/@${handle}`);
  await expect(page.locator("[data-market]")).toBeVisible();
  await expect(page.locator(".app-side").getByRole("button", { name: "Your menu" })).toBeVisible();
  // The encoded spelling is the same page, not a 404 the allowlist happened to let through.
  await signInWanting(page, `/%40${handle}`);
  await expect(page).toHaveURL(`${WEB}/%40${handle}`);
  await expect(page.locator("[data-market]")).toBeVisible();
});

/**
 * Writes `value` into the `ever_now_next` cookie the verification step consumes — reaching past the
 * login page's render-time check to hand the LAST hop something hostile.
 */
async function poisonNextCookie(context: BrowserContext, value: string): Promise<void> {
  await context.addCookies([{ name: "ever_now_next", value, url: WEB }]);
}

test("the allowlist is applied where the destination is CONSUMED, not only where it is typed", async ({
  page,
  context,
}) => {
  // The gap this closes: the login page sanitises `next` while RENDERING, so a hostile query
  // parameter is already harmless before the cookie is written. Both tests above would therefore
  // still pass with no allowlist at all in the remember/consume pair — they prove one hop of a
  // three-hop path. Writing the hostile value straight into the cookie is the only way to reach
  // that last hop with something the earlier hops would have caught.
  // Off-site, handed to the consuming hop directly.
  let link = await requestLink(page, "/tags");
  await poisonNextCookie(context, "https://evil.example/harvest");
  await page.goto(`${WEB}/${link}`);
  expect(page.url().startsWith(`${WEB}/`), `landed on ${page.url()}`).toBe(true);

  // The subtler half: this origin carries its OWN redirector. `/out/{id}` passes every
  // same-origin shape check and then 302s to a seller-supplied URL, and anybody can mint one.
  link = await requestLink(page, "/tags");
  await poisonNextCookie(context, "/out/01JA6R3ZK9WX5M2Q8TDVH4CNPB");
  await page.goto(`${WEB}/${link}`);
  expect(page.url(), "an /out redirect is never a sign-in destination").not.toContain("/out/");

  // The control, and it is the one that makes the two refusals mean something: the SAME
  // mechanism carrying a legitimate value is honoured, so the cookie really is what the last hop
  // reads — the refusals are the allowlist deciding, not the cookie being ignored outright.
  link = await requestLink(page, "/tags");
  await poisonNextCookie(context, "/stats");
  await page.goto(`${WEB}/${link}`);
  await expect(page).toHaveURL(`${WEB}/stats`);
});

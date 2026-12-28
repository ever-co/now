// SPDX-License-Identifier: Apache-2.0
/**
 * The seller's claim doors, measured the way a visitor meets them: submit the form signed out and
 * read the HTTP status.
 *
 * # What can go wrong, and why the default stack cannot see it
 *
 * Six controls in the product start a rank claim, and every one asks the API which door this
 * deployment has and points itself at `/claim` or `/dashboard` accordingly. A seller-surface form
 * that wrote `/dashboard` out as a literal would, on a deployment that takes payment at a
 * checkout, reach the dashboard's sign-in wall — **401**, plus a magic-link mail — while the
 * buyer's identical widget reaches a checkout that a signed-out visitor can complete (paying is
 * what creates the account). Same three fields, same five dollars, two different products.
 *
 * THIS SUITE'S default stack has no checkout rail, and on that posture the two doors coincide —
 * both are `/dashboard`, both answer 401, and the divergence is invisible. That is not a reason to
 * write the assertion loosely; it is the reason to write it against the posture the stack actually
 * reports, and to run the suite in both. `EVER_NOW_E2E_ELEMENT=1` boots the stack with the demo
 * rail installed, which is the posture where these tests bite.
 *
 * # Why the status, and not the markup
 *
 * A door is only correct if walking through it works. Asserting the `action` attribute proves the
 * page agrees with itself; asserting what the server answers when a signed-out browser submits
 * the form proves the seller can act — which is the thing a wrong door breaks. Both are here, in
 * that order, so a failure says whether the door is aimed wrong or the destination is.
 */

import { expect, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import { API, postClaim, uniqueHandle } from "./helpers";

/**
 * Which door this deployment has, asked of the API — the same fact, from the same endpoint, that
 * the pages themselves read through `~/server/checkout`.
 *
 * Read from the stack rather than from an environment variable on purpose. An env var here would
 * be a second source of truth about a posture the server owns, and the whole defect under test is
 * what happens when two places answer one question. `element` mirrors `parse()` in
 * `src/server/checkout.ts` exactly: a rail with no legal versions to display is not a usable
 * checkout, because the API refuses any `accept` other than the current pair.
 */
async function posture(): Promise<{ element: boolean }> {
  const response = await fetch(`${API}/v1/checkout/terms`, { headers: { accept: "text/json" } });
  expect(response.ok, "the stack under test must answer /v1/checkout/terms").toBe(true);
  const body = (await response.json()) as Record<string, unknown>;
  return { element: body.checkout === true && body.tos !== "" && body.privacy !== "" };
}

/** The address every claim door on this deployment must lead to. */
function expectedAction(element: boolean): "/claim" | "/dashboard" {
  return element ? "/claim" : "/dashboard";
}

/**
 * What a signed-out visitor gets at a URL, as raw HTTP.
 *
 * `fetch`, not the browser: node's fetch carries no cookies at all, so "signed out" is a property
 * of the request rather than of a context somebody might have seeded earlier in the file.
 */
async function statusFor(url: string): Promise<number> {
  const response = await fetch(url, { redirect: "manual" });
  return response.status;
}

test("every seller door is aimed where the buyer's door is aimed", async ({ page }) => {
  const { element } = await posture();
  const action = expectedAction(element);

  // The buyer's door FIRST, and it is the control for all five below: it is the one that was
  // always right, so a run where it is wrong is a run reporting on the harness, not the product.
  await page.goto("/");
  await expect(
    page.locator("[data-claim-widget] form.claim-form"),
    "the home board's claim widget is the door every other one has to match",
  ).toHaveAttribute("action", action);

  // `/sell` carries two: the rank claim and the tag mint.
  await page.goto("/sell");
  await expect(page.locator("#claim form.claim-form")).toHaveAttribute("action", action);
  await expect(page.locator("#new-tag form.tag-filter")).toHaveAttribute("action", action);

  // `/sell/tags` carries the mint block a buyer never sees. Scoped to `#new-tag`, because the
  // page also has a filter form whose action is the page itself and always has been.
  await page.goto("/sell/tags");
  await expect(page.locator("#new-tag form.tag-filter")).toHaveAttribute("action", action);

  // The two tag-board branches, which are links rather than forms. A claimed board...
  const seller = uniqueHandle("door-s");
  const tag = uniqueHandle("door-tag");
  await postClaim({ seller, tag, amountMinor: 500 });
  await page.goto(`/tag/${tag}`);
  await expect(page.locator("[data-claim-cta]")).toHaveAttribute(
    "href",
    element ? `/claim?tag=${tag}` : `/dashboard?claim_tag=${tag}`,
  );

  // ...and an unclaimed one, which is a 404 page that is still a sales surface.
  const empty = uniqueHandle("door-empty");
  await page.goto(`/tag/${empty}`);
  await expect(page.locator("[data-claim-cta]")).toHaveAttribute(
    "href",
    element ? `/claim?tag=${empty}` : `/dashboard?claim_tag=${empty}`,
  );
});

test("a signed-out seller submitting a seller form meets what the buyer meets", async ({
  page,
}) => {
  const { element } = await posture();

  /**
   * What the door is allowed to answer.
   *
   * Under a checkout, 200: the page a seller lands on is one they can finish, because paying is
   * what creates the account. Without one, 401 is the honest answer and the buyer's door gives it
   * too — there is no surface on that deployment where a stranger can pay, so a door that
   * pretended otherwise would lead to a 503. The point is never "401 is forbidden"; it is that
   * the seller and the buyer are answered the same way.
   */
  const allowed = element ? 200 : 401;

  // Submit the BUYER's form first — through the real browser, so the URL under test is the one a
  // browser actually builds from the form, field names and all, rather than one this file wrote.
  await page.goto("/");
  await page.locator("[data-claim-widget] [data-claim-amount]").fill("5");
  await page.locator("[data-claim-widget] input[id='claim-tag']").fill("rust");
  await page.locator("[data-claim-widget] form.claim-form button[type='submit']").click();
  await page.waitForURL(/\/(claim|dashboard)\?/);
  const buyerUrl = page.url();
  const buyer = await statusFor(buyerUrl);
  expect(
    buyer,
    `the BUYER's door answered ${buyer} at ${buyerUrl} — the control for this test is broken, ` +
      "so nothing below would mean what it says",
  ).toBe(allowed);

  /** Submits one form and reports where it landed and what that answered. */
  const walk = async (path: string, form: string, fill: Record<string, string>) => {
    await page.goto(path);
    for (const [selector, value] of Object.entries(fill)) {
      await page.locator(`${form} ${selector}`).fill(value);
    }
    await page.locator(`${form} button[type='submit']`).click();
    await page.waitForURL(/\/(claim|dashboard)\?/);
    const url = page.url();
    return { url, status: await statusFor(url) };
  };

  const doors = [
    await walk("/sell", "#claim form.claim-form", {
      "input[id='sell-claim-tag']": "rust",
      "input[id='sell-claim-amount']": "5",
    }),
    await walk("/sell", "#new-tag form.tag-filter", { "input[id='sell-mint-tag']": "rust" }),
    await walk("/sell/tags", "#new-tag form.tag-filter", { "input[id='mint-tag']": "rust" }),
  ];

  // The two tag-board doors are links, so they are followed rather than submitted.
  const seller = uniqueHandle("walk-s");
  const tag = uniqueHandle("walk-tag");
  await postClaim({ seller, tag, amountMinor: 500 });
  for (const path of [`/tag/${tag}`, `/tag/${uniqueHandle("walk-empty")}`]) {
    await page.goto(path);
    await page.locator("[data-claim-cta]").click();
    await page.waitForURL(/\/(claim|dashboard)\?/);
    doors.push({ url: page.url(), status: await statusFor(page.url()) });
  }

  for (const door of doors) {
    expect(
      door.status,
      `a signed-out seller reached ${door.url} and got ${door.status}; the buyer's identical ` +
        `intent got ${buyer}. A seller funnel that ends where the buyer funnel checks out is ` +
        "the defect this test exists for.",
    ).toBe(buyer);
  }
});

test("the sentence beside a door describes the door that is actually there", async ({ page }) => {
  const { element } = await posture();

  await page.goto("/sell");
  const claimDoor = (await page.locator("#claim").textContent()) ?? "";
  const mintDoor = (await page.locator("#new-tag").textContent()) ?? "";

  // The control: the blocks exist and were read. An absence assertion over an empty string is
  // satisfied by every string.
  expect(claimDoor.length, "the /sell claim block rendered nothing").toBeGreaterThan(80);
  expect(mintDoor.length, "the /sell mint block rendered nothing").toBeGreaterThan(80);

  if (element) {
    // No sentence may promise a sign-in step in every posture. On this one that would not be
    // stale wording, it is the 401 described as a feature — so it must be gone, and what replaces
    // it must say the true thing: the payment is what makes the account.
    expect(claimDoor).not.toMatch(/signed in/i);
    expect(mintDoor).not.toMatch(/sign in/i);
    expect(claimDoor).toMatch(/paying is what creates/i);
  } else {
    // And where the sign-in door IS what happens, the page still says so. A fix that made the
    // copy vague enough to be true everywhere would be a worse page than the one it replaced.
    expect(claimDoor).toMatch(/signed in/i);
    expect(mintDoor).toMatch(/sign in/i);
  }

  await page.goto("/sell/tags");
  const tagsMint = (await page.locator("#new-tag").textContent()) ?? "";
  expect(tagsMint.length, "the /sell/tags mint block rendered nothing").toBeGreaterThan(80);
  expect(tagsMint).toMatch(element ? /paying is what creates/i : /sign in/i);
});

/**
 * The suite must not be able to claim this page is fine because it never looked at it.
 *
 * `E2E_WEB` is used directly here rather than through `page`, so the assertion is about the
 * server's own bytes: a runtime-free page's doors are in the initial HTML or they are nowhere,
 * and half this page's audience is a crawler or an agent that never runs a script.
 */
test("the doors are in the server-rendered HTML, not patched in afterwards", async () => {
  const { element } = await posture();
  const action = expectedAction(element);

  for (const path of ["/sell", "/sell/tags"]) {
    const html = await (await fetch(`${E2E_WEB}${path}`)).text();
    expect(html, `${path} served no claim door in its initial HTML`).toContain(
      `action="${action}"`,
    );
    expect(
      html.includes(`action="${action === "/claim" ? "/dashboard" : "/claim"}"`),
      `${path} served a door for the OTHER posture`,
    ).toBe(false);
  }
});

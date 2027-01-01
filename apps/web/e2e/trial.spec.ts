// SPDX-License-Identifier: Apache-2.0
/**
 * A trial, from the seller's listing to the payment page (spec 040 US1 to US3).
 *
 * The browser does every step a person does: the seller ticks the offer on their listing, a company
 * asks for it on the seller's page, and the seller answers in the Sales view. The card itself is
 * `crates/integration-tests/tests/trial_payment.rs`: this stack takes no card, so the last page
 * says so, which is asserted too.
 */
import { expect, type Page, test } from "@playwright/test";

import { E2E_WEB } from "./global-setup";
import { apiSession, claimHandle, gotoDashboard, putListing, uniqueHandle } from "./helpers";

async function as(page: Page, token: string): Promise<void> {
  await page.context().addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);
}

/** A seller with a listing and no trial, and somebody at a company who will ask for one. */
async function people(label: string) {
  const handle = uniqueHandle(label);
  const seller = await apiSession(`${handle}@example.test`);
  await claimHandle(seller, handle);
  await putListing(handle, { blockMinutes: 60, floorMinor: 6_000 }, seller);
  const company = `${uniqueHandle("acme")}.example`;
  const buyer = await apiSession(`ana@${company}`);
  return { handle, seller, buyer, company };
}

async function offerTrial(page: Page, seller: string, hours: string): Promise<void> {
  await as(page, seller);
  await gotoDashboard(page, "sell");
  await page.getByLabel("Offer a trial").check();
  await page.getByLabel("How long it lasts").selectOption(hours);
  await page.getByRole("button", { name: "Save listing" }).click();
  // Read back from a fresh page: the box a form leaves ticked proves nothing about what was saved.
  await expect
    .poll(async () => {
      await gotoDashboard(page, "sell");
      return page.getByLabel("Offer a trial").isChecked();
    })
    .toBe(true);
  await expect(page.getByLabel("How long it lasts")).toHaveValue(hours);
}

async function ask(page: Page, buyer: string, handle: string, wants: string): Promise<void> {
  await as(page, buyer);
  await page.goto(`/@${handle}`);
  await expect(page.locator(".profile-trial-terms")).toHaveText(
    "2 hours for a $9.00 fee, if they approve it",
  );
  await page.getByRole("link", { name: "Request a trial" }).click();
  await expect(page).toHaveURL(new RegExp(`/dashboard/trial\\?seller=${handle}$`));
  await expect(page.getByTestId("trial-terms")).toContainText("$9.00");
  await page.getByLabel("What do you want done?").fill(wants);
  await page.getByLabel("Company (optional)").fill("Acme");
  await page.getByLabel("Website (optional)").fill("acme.example");
  await page.getByRole("button", { name: "Send the request" }).click();
  await expect(page).toHaveURL(/view=purchases/);
  await expect(page.locator("#trials")).toContainText("Waiting for an answer");
}

test("a company asks for a trial, the seller approves it, and the applicant is sent to pay", async ({
  page,
}) => {
  const { handle, seller, buyer, company } = await people("trial-yes");

  // The control: no offer, so no link, and the page that asks says there is none.
  await page.goto(`/@${handle}`);
  await expect(page.locator("[data-trial]")).toHaveCount(0);
  const none = await page.goto(`/dashboard/trial?seller=${handle}`);
  expect(none?.status()).toBe(404);

  await offerTrial(page, seller, "2");
  await ask(page, buyer, handle, "Port our worker to the new queue.");

  await as(page, seller);
  await gotoDashboard(page, "overview");
  await expect(page.locator("main")).toContainText("Somebody asked you for a trial.");
  await gotoDashboard(page, "sales");
  const request = page.locator("#trial-requests [data-trial]");
  await expect(request).toHaveCount(1);
  await expect(request).toContainText("Acme");
  await expect(request).toContainText(`ana@${company}`);
  await expect(request).toContainText("Port our worker to the new queue.");
  await request.getByRole("button", { name: "Approve" }).click();
  await expect(request).toHaveAttribute("data-trial-status", "approved");
  await expect(request).toContainText("Approved, not paid yet");

  await as(page, buyer);
  await gotoDashboard(page, "purchases");
  const mine = page.locator("#trials [data-trial]");
  await expect(mine).toContainText("Pay the $9.00 fee by");
  await mine.getByRole("link", { name: "Pay the fee" }).click();
  await expect(page).toHaveURL(/\/pay\/trial\?application=/);
  await expect(page.locator("h1")).toHaveText(`Your trial with ${handle}`);
  await expect(page.locator("main")).toContainText("$9.00 fee");
  await expect(page.locator("main")).toContainText("Cards are not accepted here yet");

  // Nobody else can open it, signed in or not.
  const payment = page.url();
  await as(page, seller);
  expect((await page.goto(payment))?.status()).toBe(404);
  await page.context().clearCookies();
  expect((await page.goto(payment))?.status()).toBe(401);
});

test("a declined request shows the reason, and charges nothing", async ({ page }) => {
  const { handle, seller, buyer } = await people("trial-no");
  await offerTrial(page, seller, "2");
  await ask(page, buyer, handle, "Rewrite everything by Monday.");

  await as(page, seller);
  await gotoDashboard(page, "sales");
  const request = page.locator("#trial-requests [data-trial]");
  await request.getByLabel(/reason/i).fill("Two hours are not enough for that.");
  await request.getByRole("button", { name: "Decline" }).click();
  await expect(request).toHaveAttribute("data-trial-status", "declined");

  await as(page, buyer);
  await gotoDashboard(page, "purchases");
  await expect(page.locator("#trials")).toContainText(
    `${handle} wrote: "Two hours are not enough for that." Nothing was charged.`,
  );
  await expect(page.locator("[data-trial-pay]")).toHaveCount(0);
});

test("asking works with no script, and a refusal keeps what was typed", async ({ browser }) => {
  const { handle, seller, buyer } = await people("trial-plain");
  const scripted = await browser.newPage();
  await offerTrial(scripted, seller, "2");
  await scripted.close();

  const context = await browser.newContext({ javaScriptEnabled: false });
  const page = await context.newPage();
  await as(page, buyer);
  await page.goto(`/dashboard/trial?seller=${handle}`);
  await page.getByLabel("What do you want done?").fill("Port our worker.");
  await page.getByLabel("Website (optional)").fill("not an address");
  await page.getByRole("button", { name: "Send the request" }).click();
  await expect(page.getByTestId("trial-refusal")).toBeVisible();
  await expect(page.getByLabel("What do you want done?")).toHaveValue("Port our worker.");

  await page.getByLabel("Website (optional)").fill("acme.example");
  await page.getByRole("button", { name: "Send the request" }).click();
  await expect(page.locator("#trials")).toContainText("Waiting for an answer");
  await context.close();
});

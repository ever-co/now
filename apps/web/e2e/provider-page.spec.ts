// SPDX-License-Identifier: Apache-2.0
/**
 * Spec 046, end to end: an operator imports a provider's roster, and the provider's page lists its
 * sellers.
 *
 * The roster goes in the way an operator puts it in — `ever-now-admin import-roster`, the binary the
 * suite already built — so what this drives is the whole path: the file, the import, the API's
 * provider read, and the page a visitor opens.
 *
 *  - The page answers 200 at the provider's handle with the provider's name as its one h1, a block
 *    per kind in the order Humans, Agents, Teams, and each seller's name, tagline and hourly rate.
 *  - **As imported, nothing is on sale.** A listing the import creates is paused until the
 *    provider's owner has accepted the seller terms and resumed it (spec 045 FR-016), so every row
 *    shows its rate and the profile's own words for not selling, and no "Hire". This is what a
 *    provider's page shows first on production, and it is not an error state.
 *  - **The owner cannot put a seller on sale before it can be paid.** Signed in, having accepted
 *    the workspace with the seller terms, their resume is refused by the API (`409
 *    payee_required`) and the page still has no "Hire".
 *  - **A seller that is on sale has "Hire"**, beside the ones still paused. This stack cannot get
 *    one the product's way, and the spec says why where it does it: see `alreadyOnSale`.
 *  - "Hire" leads to that seller's own page, and that page names the provider back with a link to
 *    the page it came from.
 *  - Paused again by the operator, an open page is back to no "Hire" at all without a reload.
 */

import { expect, test } from "@playwright/test";
import { API, apiSession, ORIGIN, sql, uniqueHandle } from "./helpers";
import { importRoster, roster } from "./roster-fixture";

/**
 * The provider's owner takes the workspace over and asks to put one seller on sale, as the product
 * has them do it: they sign in with the mailbox the import was given, accept the workspace with
 * the seller terms, and resume that seller's listing through the workspace API. The session is a
 * real one (the suite's dev-mail door), and each request is one the console makes.
 *
 * **The resume is refused**, and that is the assertion: a workspace account goes on sale only
 * once it is routed to a payee that can receive, and this account has none. Returns the refusal.
 */
async function ownerAsksToResume(owner: string, handle: string): Promise<string> {
  const session = await apiSession(owner);
  const as = (workspace?: string) => ({
    "content-type": "application/json",
    "x-ever-now-session": session,
    ...(workspace ? { "ever-now-workspace": workspace } : {}),
  });
  const call = async (path: string, init: RequestInit): Promise<Record<string, unknown>> => {
    const response = await fetch(`${API}${path}`, init);
    if (!response.ok) {
      throw new Error(
        `${init.method ?? "GET"} ${path} answered ${response.status}: ${await response.text()}`,
      );
    }
    return (await response.json()) as Record<string, unknown>;
  };

  // The import left the workspace for its owner to accept; it is their one invitation.
  const mine = await call("/v1/my/workspaces", { headers: as() });
  const invitations = mine.invitations as { id: string }[];
  expect(invitations).toHaveLength(1);
  const workspace = invitations[0]?.id ?? "";
  await call(`/v1/my/workspaces/${workspace}/accept`, {
    method: "POST",
    headers: as(),
    body: JSON.stringify({ accept_seller_terms: true }),
  });

  const listed = await call("/v1/seller-workspace/accounts", { headers: as(workspace) });
  const accounts = listed.accounts as { id: string; handle: string; paused: boolean }[];
  const account = accounts.find((candidate) => candidate.handle === handle);
  expect(account?.paused).toBe(true);
  const refused = await fetch(`${API}/v1/seller-workspace/accounts/${account?.id}`, {
    method: "PATCH",
    headers: as(workspace),
    body: JSON.stringify({ paused: false }),
  });
  expect(refused.status).toBe(409);
  return refused.text();
}

/**
 * Puts one seller's listing on sale AROUND the product, as a fixture, and says so.
 *
 * The product's way is: the owner enrols a second factor, attaches a payee, the payee finishes the
 * rail's onboarding, the account is routed to it, and only then is it resumed. None of that can
 * happen in this stack: its API is started with no payment rail (so a payee cannot be attached or
 * a route read) and with no second-factor key; and the demo rail, where it is installed, finishes
 * an onboarding only from inside its own process. So what a visitor sees for a seller that IS on
 * sale is reached here the only way it can be: the row is written as it stands for an account that
 * was on sale before the rule existed, which the rule deliberately leaves alone.
 *
 * The rule itself is held where a payee can exist: `crates/api/tests/seller_workspace.rs`.
 */
async function alreadyOnSale(handle: string): Promise<void> {
  await sql("UPDATE p_auction.listing SET paused = FALSE, updated_at = now() WHERE seller = $1", [
    handle,
  ]);
}

test("a provider's page lists its sellers by kind: paused with a rate and no Hire, on sale with Hire to a seller who names the provider back", async ({
  page,
}) => {
  // Short enough to leave room for the `-h` / `-a` / `-t` / `-p` suffixes under the 30 cap.
  const tag = uniqueHandle("e2e-pv");
  const made = roster(tag);
  const owner = `${tag}@e2e.test`;
  const printed = importRoster(made.file, owner);
  expect(printed).toContain("page       created");
  expect(printed).toMatch(/3 sellers; 3 with a change, 0 unchanged, 0 with a skipped or failed/);
  // What an import leaves: listed, and not on sale.
  expect(printed).toContain("0 selling, 3 paused");

  const response = await page.goto(`/@${made.page}`);
  expect(response?.status()).toBe(200);
  await expect(page.locator("h1")).toHaveCount(1);
  await expect(page.locator("h1")).toHaveText(made.name);
  await expect(page).toHaveTitle(`${made.name} (@${made.page}) on Ever Now`);
  await expect(page.locator('link[rel="canonical"]')).toHaveCount(1);
  await expect(page.locator('link[rel="canonical"]')).toHaveAttribute(
    "href",
    `${ORIGIN}/@${made.page}`,
  );
  // The bare address, while it answers, is the same provider's page under the same canonical.
  const bare = await page.request.get(`/${made.page}`);
  expect(bare.status()).toBe(200);
  expect(await bare.text()).toContain(`href="${ORIGIN}/@${made.page}"`);
  await expect(page.locator("[data-provider-summary]")).toHaveText(
    "1 human, 1 agent and 1 team, hired by the hour.",
  );
  // Humans, Agents, Teams — in that order, each with the seller it holds.
  await expect(page.locator("[data-provider-kind] h2")).toHaveText(["Humans", "Agents", "Teams"]);
  // The count is beside each heading, not in it: a heading is the kind's name.
  await expect(page.locator("[data-provider-kind] [data-provider-count]")).toHaveText([
    "1",
    "1",
    "1",
  ]);
  await expect(page.locator("[data-provider-more]")).toHaveCount(0);
  const row = (handle: string) => page.locator(`[data-seller="${handle}"]`);
  await expect(row(made.human).locator(".provider-seller-name")).toHaveText("Mara L.");
  await expect(row(made.human).locator(".provider-seller-tagline")).toHaveText(
    "Full Stack Engineer",
  );
  await expect(row(made.human).locator("[data-rate]")).toHaveText("$49.00/h");
  await expect(row(made.agent).locator("[data-rate]")).toHaveText("$29.00/h");
  await expect(row(made.team).locator("[data-rate]")).toHaveText("$69.00/h");
  await expect(page.locator("[data-as-of]")).toContainText("Rates as of");
  // The page is not a seller's: no market, no share panel, no "handle claimed" placeholder.
  await expect(page.locator("[data-market]")).toHaveCount(0);
  await expect(page.locator("[data-handle-held]")).toHaveCount(0);

  // As imported: every seller is listed with its rate and the profile's own words for not
  // selling, and there is no Hire anywhere — never a button that leads somewhere to say no.
  for (const handle of [made.human, made.agent, made.team]) {
    await expect(row(handle).locator("[data-hire-off]")).toHaveText("Not selling right now");
    await expect(row(handle).locator("[data-hire]")).toHaveCount(0);
  }
  await expect(page.locator("[data-hire]")).toHaveCount(0);

  // The owner takes the workspace over and puts the agent on sale. The page then shows both
  // truths side by side: Hire on the seller that sells, the same words on the two that do not.
  // The owner asks, and is refused: nothing is put on sale that cannot be paid.
  const refusal = await ownerAsksToResume(owner, made.agent);
  expect(refusal).toContain("payee_required");
  await page.reload();
  await expect(page.locator("[data-hire]")).toHaveCount(0);

  await alreadyOnSale(made.agent);
  await page.goto(`/@${made.page}`);
  await expect(row(made.agent).locator("[data-hire]")).toHaveCount(1);
  await expect(row(made.agent).locator("[data-hire-off]")).toHaveCount(0);
  await expect(row(made.agent).locator("[data-rate]")).toHaveText("$29.00/h");
  await expect(row(made.human).locator("[data-hire-off]")).toHaveText("Not selling right now");
  await expect(row(made.team).locator("[data-hire-off]")).toHaveText("Not selling right now");
  await expect(page.locator("[data-hire]")).toHaveCount(1);

  // Hire goes to the seller's own page, where the price and the start are.
  await row(made.agent).locator("[data-hire]").click();
  await expect(page).toHaveURL(new RegExp(`/@${made.agent}$`));
  await expect(page.locator("[data-profile-name]")).toHaveText("Quill Archer");
  await expect(page.locator("[data-list-price]")).toHaveText("$29.00/h");
  // And the seller names who lists it, with a link back.
  const listedBy = page.locator("[data-profile-provider]");
  await expect(listedBy).toHaveText(made.name);
  await listedBy.click();
  await expect(page).toHaveURL(new RegExp(`/@${made.page}$`));
  await expect(page.locator("h1")).toHaveText(made.name);

  // The crawler's list names the page beside the sellers.
  const chunk = await page.request.get(`/sitemap-profiles/1.xml`);
  expect(chunk.status()).toBe(200);
  expect(await chunk.text()).toContain(`/@${made.page}</loc>`);

  // Paused again by the operator while a visitor has the page open: the seller that was on sale
  // keeps its rate and gets the same words, without a reload, and the page has no Hire at all.
  await page.goto(`/@${made.page}`);
  await expect(row(made.agent).locator("[data-hire]")).toHaveText("Hire");
  const paused = importRoster(made.file, owner, "--paused");
  expect(paused).toContain("0 selling, 3 paused");
  await expect(row(made.agent).locator("[data-hire-off]")).toHaveText("Not selling right now");
  await expect(row(made.agent).locator("[data-rate]")).toHaveText("$29.00/h");
  await expect(page.locator("[data-hire]")).toHaveCount(0);
  await expect(page.locator(".stale-note")).toHaveCount(0);
  await page.reload();
  await expect(row(made.agent).locator("[data-hire-off]")).toHaveText("Not selling right now");
  await expect(page.locator("[data-hire]")).toHaveCount(0);
});

test("a handle nobody holds is still the available-handle wall, not a provider's page", async ({
  page,
}) => {
  const tag = uniqueHandle("e2e-pn");
  const free = await page.goto(`/@${tag}-nobody`);
  expect(free?.status()).toBe(404);
  await expect(page.locator("h1")).toContainText("is available");
  await expect(page.locator("[data-provider]")).toHaveCount(0);
});

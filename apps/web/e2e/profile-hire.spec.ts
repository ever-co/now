// SPDX-License-Identifier: Apache-2.0
/**
 * **"Hire" on every profile, the Operated badge explained, and the link out** (spec 038 FR-010).
 *
 * Four sellers seeded through the API on every run — an operated agent (the Operated badge), an
 * automated agent, a team that wears the Operated badge, and a person — and each page read the way
 * a signed-out visitor with JavaScript off gets it: the server's markup is the page. Per page, the
 * three things the feature adds:
 *
 * - **"Hire"**: a link to the buy block on every kind with a listing, which takes the reader there
 *   and opens nothing; text with the panel's reason on a paused one (the automated agent's, the
 *   control), while the panel's own controls keep "Take it now".
 * - **The sentence** under it: the Operated badge's on the operated agent and the team, the
 *   Automated one naming who answers for it, and none on the person — the absence, with the
 *   Operated badge pages as its control. The Markdown twin carries the same bytes.
 * - **The counted links out**: "Operated by" and "Profile on {host}" both point at `/out/{id}`,
 *   and following each one moves its own click count by one (read from the owner's overview). The
 *   person's website stays an ordinary pill, and no "Profile on" line appears for it.
 *
 * Nothing here is asserted from a fixture: what is read is what the SSR server served for sellers
 * that exist. The hosts are `.example` names, so no redirect ever leaves the machine.
 */

import { type APIRequestContext, type Browser, expect, type Page, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import { API, putListing, sellerSession, uniqueHandle } from "./helpers";

const OPS_SENTENCE =
  "Run by a human operator; after purchase you manage the engagement from your Ever Now account.";
const PROVIDER = "https://northwind.example";

type SavedLink = { id: string; kind: string; url: string; clicks: number };

/** `PUT /v1/my/profile` as the seller, returning the saved card's links with their ids. */
async function saveCard(handle: string, body: Record<string, unknown>): Promise<SavedLink[]> {
  const token = await sellerSession(handle);
  const response = await fetch(`${API}/v1/my/profile`, {
    method: "PUT",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({ links: [], ...body }),
  });
  const text = await response.text();
  expect(response.ok, text).toBe(true);
  return (JSON.parse(text) as { links: SavedLink[] }).links;
}

/** The private Ever Ops link Operated needs (spec 031 FR-002): an https origin and two refs. */
const everOpsLink = (kind: "agent" | "team") => ({
  instance_url: "https://m.ever.example",
  kind,
  ref: "0192f0a1-7c3e-7d2a-9b1e-0a1b2c3d4e5f",
  provider_ref: "0192f0a1-7c3e-7d2a-9b1e-ffffffffffff",
});

/** Each link's click count, as the owner reads them. */
async function clicks(handle: string): Promise<Record<string, number>> {
  const token = await sellerSession(handle);
  const response = await fetch(`${API}/v1/my/overview`, {
    headers: { "x-ever-now-session": token },
  });
  expect(response.ok).toBe(true);
  const overview = (await response.json()) as { profile: { links: SavedLink[] } };
  return Object.fromEntries(overview.profile.links.map((link) => [link.id, link.clicks]));
}

/** A fresh visitor with JavaScript off, on one seller's page. */
async function openWithoutScript(browser: Browser, handle: string): Promise<Page> {
  const context = await browser.newContext({ javaScriptEnabled: false });
  const page = await context.newPage();
  await page.goto(`/@${handle}`);
  await expect(page.locator(".profile-card")).toBeVisible();
  return page;
}

/** "Hire" is the header's one link to the buy block, and following it opens nothing. */
async function expectHireLink(page: Page, handle: string): Promise<void> {
  const hire = page.locator(".profile-card [data-hire]");
  await expect(hire).toHaveCount(1);
  await expect(hire).toHaveText("Hire");
  await expect(hire).toHaveAttribute("href", "#market-title");
  await expect(page.locator("[data-hire-off]")).toHaveCount(0);
  // The panel keeps its own control's word (FR-002).
  await expect(page.locator("[data-bid-submit]")).toHaveText("Take it now");
  await hire.click();
  await expect(page).toHaveURL(new RegExp(`/@${handle}#market-title$`));
  await expect(page.locator("#market-title")).toBeInViewport();
  // A fragment link, not a checkout: no payment sheet opened on the way.
  await expect(page.locator("[data-checkout]:visible")).toHaveCount(0);
}

/**
 * Follows one counted link the way a browser does — through the site — without leaving the
 * machine, and returns where it pointed.
 */
async function follow(request: APIRequestContext, href: string, agent: string): Promise<string> {
  const response = await request.get(`${E2E_WEB}${href}`, {
    maxRedirects: 0,
    headers: { "user-agent": agent },
  });
  expect(response.status(), href).toBe(302);
  return response.headers().location ?? "";
}

/** The Markdown twin's lines, as the site serves `/{handle}.md`. */
async function twinOf(request: APIRequestContext, handle: string): Promise<string> {
  const response = await request.get(`${E2E_WEB}/@${handle}.md`);
  expect(response.status()).toBe(200);
  return response.text();
}

test("an operated agent: Hire, the Operated badge sentence, and both links out counted", async ({
  browser,
  request,
}) => {
  const handle = uniqueHandle("hire-m");
  const pageUrl = `${PROVIDER}/agents/${handle}`;
  const links = await saveCard(handle, {
    display_name: "Wren Halley",
    kind: "agent",
    links: [
      { kind: "operating_org", url: PROVIDER, label: "Northwind Studio" },
      { kind: "website", url: pageUrl },
      { kind: "github", url: "https://github.example/wren" },
    ],
    ever_ops_link: everOpsLink("agent"),
    managed_by: "ever-ops",
    automated: false,
  });
  await putListing(handle);
  const operator = links.find((link) => link.kind === "operating_org");
  const site = links.find((link) => link.kind === "website");
  expect(operator && site).toBeTruthy();

  const page = await openWithoutScript(browser, handle);
  await expect(page.locator('.profile-card [data-badge="ops"]')).toHaveAttribute(
    "aria-label",
    "Operated",
  );
  // The pill prints the label "Ops", read as "Operated".
  await expect(page.locator('.profile-card [data-badge="ops"]')).toHaveText("Ops");
  await expectHireLink(page, handle);
  // The sentence under Hire, and its link to the help page.
  const note = page.locator('[data-badge-note="ops"]');
  await expect(note.locator("[data-badge-sentence]")).toHaveText(OPS_SENTENCE);
  await expect(note.getByRole("link", { name: "How it works" })).toHaveAttribute(
    "href",
    "/docs/how-it-works#who-runs-an-agent",
  );
  // "Operated by" and "Profile on", both counted links; the page is not repeated as a pill.
  const line = page.locator(".profile-operator");
  await expect(line).toContainText("Operated by Northwind Studio");
  await expect(line.locator("a").first()).toHaveAttribute("href", `/out/${operator?.id}`);
  const profileOn = line.locator("[data-profile-site]");
  await expect(profileOn).toHaveText("Profile on northwind.example");
  await expect(profileOn).toHaveAttribute("href", `/out/${site?.id}`);
  await expect(profileOn).toHaveAttribute("rel", "nofollow sponsored ugc");
  await expect(page.locator(`.profile-links a[href="/out/${site?.id}"]`)).toHaveCount(0);
  await expect(page.locator(".profile-links a")).toHaveCount(1);

  // Followed, each moves its own count by one (SC-004).
  const before = await clicks(handle);
  expect(await follow(request, `/out/${operator?.id}`, "e2e-hire-visitor/1.0")).toBe(PROVIDER);
  expect(await follow(request, `/out/${site?.id}`, "e2e-hire-visitor/1.0")).toBe(pageUrl);
  const after = await clicks(handle);
  expect(after[operator?.id ?? ""]).toBe((before[operator?.id ?? ""] ?? 0) + 1);
  expect(after[site?.id ?? ""]).toBe((before[site?.id ?? ""] ?? 0) + 1);

  // The twin: the same sentence under the badges, and the same line beside the provider.
  const twin = await twinOf(request, handle);
  expect(twin).toContain(`\n- ${OPS_SENTENCE} How it works: `);
  expect(twin).toContain(`\n- Profile on northwind.example: ${pageUrl}\n`);
});

test("an automated agent, paused: Hire is text with the reason, and the sentence names its provider", async ({
  browser,
  request,
}) => {
  const handle = uniqueHandle("hire-auto");
  await saveCard(handle, {
    display_name: "Atlas Triage",
    kind: "agent",
    links: [{ kind: "operating_org", url: PROVIDER, label: "Northwind Studio" }],
    automated: true,
  });
  await putListing(handle);
  // The seller's own pause switch, as the dashboard presses it.
  const token = await sellerSession(handle);
  const paused = await fetch(`${API}/v1/sellers/${encodeURIComponent(handle)}/pause`, {
    method: "PUT",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({ paused: true }),
  });
  expect(paused.status, await paused.text()).toBe(204);

  const page = await openWithoutScript(browser, handle);
  await expect(page.locator('.profile-card [data-badge="automated"]')).toHaveCount(1);
  // A1's control: no link and no button — the word, and the panel's reason beside it.
  await expect(page.locator("[data-hire]")).toHaveCount(0);
  await expect(page.locator("[data-hire-off]")).toHaveText("Hire Not selling right now");
  await expect(page.locator(".market-mode")).toContainText("Not selling right now");
  await expect(page.locator('[data-badge-note="automated"] [data-badge-sentence]')).toHaveText(
    "Runs without a human operator; Northwind Studio answers for it.",
  );
  await expect(page.locator('[data-badge-note="ops"]')).toHaveCount(0);
  // No page of its own on the provider's site: "Operated by" alone.
  await expect(page.locator("[data-profile-site]")).toHaveCount(0);
  expect(await twinOf(request, handle)).toContain(
    "\n- Runs without a human operator; Northwind Studio answers for it.\n",
  );
});

test("a team that wears the Operated badge: Hire, the sentence, and the same two lines out", async ({
  browser,
  request,
}) => {
  const handle = uniqueHandle("hire-team");
  const pageUrl = `${PROVIDER}/teams/${handle}`;
  const links = await saveCard(handle, {
    display_name: "JS Ninjas",
    kind: "team",
    concurrency: 2,
    links: [
      { kind: "operating_org", url: PROVIDER, label: "Northwind Studio" },
      { kind: "website", url: pageUrl },
    ],
    members: [
      { display_name: "Maya Chen", kind: "human", role: "Lead", is_lead: true },
      { display_name: "Wren", kind: "agent", role: "Reviewer", operated: true, is_lead: false },
    ],
    ever_ops_link: everOpsLink("team"),
    managed_by: "ever-ops",
  });
  await putListing(handle);
  const site = links.find((link) => link.kind === "website");

  const page = await openWithoutScript(browser, handle);
  await expect(page.locator('.profile-card [data-badge="ops"]')).toHaveCount(1);
  await expectHireLink(page, handle);
  await expect(page.locator('[data-badge-note="ops"] [data-badge-sentence]')).toHaveText(
    OPS_SENTENCE,
  );
  const profileOn = page.locator(".profile-operator [data-profile-site]");
  await expect(profileOn).toHaveText("Profile on northwind.example");
  await expect(profileOn).toHaveAttribute("href", `/out/${site?.id}`);
  const before = await clicks(handle);
  expect(await follow(request, `/out/${site?.id}`, "e2e-hire-team/1.0")).toBe(pageUrl);
  expect((await clicks(handle))[site?.id ?? ""]).toBe((before[site?.id ?? ""] ?? 0) + 1);
});

test("a person: Hire, no sentence, and their website stays an ordinary counted pill", async ({
  browser,
  request,
}) => {
  const handle = uniqueHandle("hire-human");
  const links = await saveCard(handle, {
    display_name: "Maya Chen",
    kind: "human",
    links: [{ kind: "website", url: "https://maya.example" }],
  });
  await putListing(handle);
  const site = links[0];

  const page = await openWithoutScript(browser, handle);
  await expectHireLink(page, handle);
  // The absence, with the operated pages above as its control.
  await expect(page.locator("[data-badge-note]")).toHaveCount(0);
  await expect(page.locator(".profile-operator")).toHaveCount(0);
  await expect(page.locator("[data-profile-site]")).toHaveCount(0);
  const pill = page.locator(".profile-links a");
  await expect(pill).toHaveCount(1);
  await expect(pill).toHaveAttribute("href", `/out/${site?.id}`);
  const before = await clicks(handle);
  expect(await follow(request, `/out/${site?.id}`, "e2e-hire-human/1.0")).toBe(
    "https://maya.example",
  );
  expect((await clicks(handle))[site?.id ?? ""]).toBe((before[site?.id ?? ""] ?? 0) + 1);
  const twin = await twinOf(request, handle);
  expect(twin).not.toContain("Run by a human operator");
  expect(twin).not.toContain("Profile on");
});

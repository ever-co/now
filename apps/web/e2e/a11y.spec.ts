// SPDX-License-Identifier: Apache-2.0
/**
 * The axe-core accessibility gate (ruling D74 §2.18, unblocked by D69 — MPL-2.0 is allowed for
 * test tooling). Every public page class is scanned in its real rendered state; a violation
 * fails the suite, so the gate starts green and stays load-bearing.
 *
 * WCAG tags only: axe's "best-practice" rules churn between releases and a gate that flakes on
 * an upgrade gets deleted, which is worse than a narrower gate that holds.
 *
 * # The level is 2.2, because that is what the ruling says
 *
 * D74 §2.18 rules **WCAG 2.2 AA**, "gated in CI — the level the tooling actually checks, which is
 * why it is the level that stays true". This list ran 2.1 for as long as the gate has existed, so
 * the four rules 2.2 AA adds over 2.1 AA (focus not obscured, dragging movements, target size,
 * consistent help) were ruled and never checked. `wcag22aa` is an axe-core tag; adding it is the
 * whole fix.
 *
 * # Every page a seller can reach is scanned, and the scan proves the page was THERE
 *
 * Axe reports no violations for markup that is not in the DOM, so a page that failed to render —
 * or a strip that renders only in a state this account is not in — would "pass" silently. Each
 * signed-in scan below therefore asserts a locator unique to the region it is scanning BEFORE it
 * calls axe. That assertion is the control, and without it the scan is a formality.
 */

import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import { API, accountBid, gotoDashboard, postClaim, putListing, uniqueHandle } from "./helpers";

const TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];

async function expectNoViolations(page: import("@playwright/test").Page) {
  const results = await new AxeBuilder({ page }).withTags(TAGS).analyze();
  expect(results.violations.map((v) => `${v.id}: ${v.help} (${v.nodes.length} nodes)`)).toEqual([]);
}

test("the seller market page passes axe in buy-now mode", async ({ page }) => {
  const handle = uniqueHandle("e2e-axe-buy");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6000 });
  await page.goto(`/@${handle}`);
  await expect(page.locator("[data-market]")).toHaveAttribute("data-mode", "buy_now");
  await expectNoViolations(page);
});

test("the seller market page passes axe in live-auction mode", async ({ page }) => {
  // "e2e-axe-auc", not "-auction": handles now live at the root and cap at 30 characters
  // (`src/reserved.ts`); prefix + timestamp + entropy must stay inside that.
  const handle = uniqueHandle("e2e-axe-auc");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6000 });
  // A buy-now sale opens the rolling auction; the page then renders the auction surface.
  await accountBid(handle, {
    as: "axe-opener",
    amountMinor: 6000,
    idempotencyKey: uniqueHandle("axe-key"),
  });
  await page.goto(`/@${handle}`);
  await expect(page.locator("[data-market]")).toHaveAttribute("data-mode", "auction");
  await expectNoViolations(page);
});

test("the tag board passes axe", async ({ page }) => {
  // The board reads REAL claims now (the scaffold's seed-corpus read is gone), so the spec
  // makes its own board exist the way any seller would: by claiming on it.
  const seller = uniqueHandle("e2e-axe-tag");
  const tag = uniqueHandle("axe-board");
  await postClaim({ seller, tag, amountMinor: 700 });
  await page.goto(`/tag/${tag}`);
  await expect(page.locator(".board-list")).toBeVisible();
  await expectNoViolations(page);
});

test("the unclaimed-tag page passes axe", async ({ page }) => {
  // The 404-with-claim-CTA state is a public page class of its own.
  await page.goto(`/tag/${uniqueHandle("axe-nobody")}`);
  await expect(page.locator("h1")).toBeVisible();
  await expectNoViolations(page);
});

for (const [name, path] of [
  ["home board", "/"],
  ["today", "/today"],
  ["search", "/search?q=design"],
  ["everyone for hire", "/hire"],
  ["tag index", "/tags"],
  ["daily archive", "/daily"],
  ["empty day", "/daily/1999-01-01"],
  ["day that is not a date", "/daily/not-a-date"],
  ["stats", "/stats"],
  ["about", "/about"],
  ["docs hub", "/docs"],
  ["docs how-it-works", "/docs/how-it-works"],
  ["docs API", "/docs/api"],
  ["docs MCP", "/docs/mcp"],
  // Feature 025: the header pages, the seller's tag index, and the legal drafts — every new
  // page class, on the same gate as the old ones.
  ["sell", "/sell"],
  ["seller tag index", "/sell/tags"],
  ["pricing", "/pricing"],
  ["manifesto", "/manifesto"],
  ["get started", "/start"],
  ["get started, seller card", "/start?as=seller"],
  // Terms and Privacy were the two legal drafts this list never named — they were the two that
  // predated it — so four of the six were gated and two were not. Ruling 3 gives all six the same
  // rail, which makes the gap visible; it was a gap before that.
  ["terms", "/tos"],
  ["privacy", "/privacy"],
  ["cookies", "/cookies"],
  ["DPA", "/dpa"],
  ["sub-processors", "/subprocessors"],
  ["security", "/security"],
  ["acceptable use", "/aup"],
  ["refunds", "/refunds"],
  ["claim a rank", "/claim"],
  ["check your e-mail", "/login/check"],
  ["used sign-in link", "/login/verify?token=never-issued"],
  ["activation", "/activate"],
  ["payment return", "/pay/return"],
  ["missing receipt", "/receipts/01ARZ3NDEKTSV4RRFFQ69G5FAV"],
  ["poster of nobody", "/poster/axe-nobody-here"],
  ["not found", "/no-such-page-at-this-address"],
] as const) {
  test(`the ${name} page passes axe`, async ({ page }) => {
    await page.goto(path);
    await expect(page.locator("h1").first()).toBeVisible();
    await expectNoViolations(page);
  });
}

test("a seller's poster passes axe", async ({ page }) => {
  const handle = uniqueHandle("axe-poster");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6000 });
  await page.goto(`/poster/${handle}`);
  await expect(page.getByRole("heading", { level: 1, name: `@${handle}` })).toBeVisible();
  await expectNoViolations(page);
});

test("the login page passes axe", async ({ page }) => {
  await page.goto("/login");
  await expect(page.locator("h1").first()).toBeVisible();
  await expectNoViolations(page);
});

/**
 * A real session on a claimed handle, via the API's dev door (the pinned cookie contract).
 *
 * A dashboard scanned signed-out is a scan of the sign-in prompt, and a dashboard scanned without
 * a handle is a scan of half the page: the sell and tags panels — and with them the attention
 * strip — render only for a seller who has one.
 */
async function signedInSeller(
  context: import("@playwright/test").BrowserContext,
  label: string,
): Promise<{ handle: string; token: string }> {
  const email = `${uniqueHandle(label)}@example.test`;
  const login = await (
    await fetch(`${API}/v1/auth/login`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ email }),
    })
  ).json();
  const verify = await (
    await fetch(`${API}/v1/auth/verify`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ token: login.dev_token }),
    })
  ).json();
  // The cookie goes on the stack's OWN web origin (`E2E_WEB`), never a literal 8891 — the
  // checkout stack serves 8893, and a cookie set on the wrong origin is not sent, so every
  // signed-in scan would silently become a scan of the sign-in prompt.
  await context.addCookies([
    { name: "ever_now_session", value: verify.session_token, url: E2E_WEB },
  ]);
  const handle = uniqueHandle(label);
  const claimed = await fetch(`${API}/v1/handles/claim`, {
    method: "POST",
    headers: { "content-type": "application/json", "x-ever-now-session": verify.session_token },
    body: JSON.stringify({ handle }),
  });
  expect(claimed.ok).toBe(true);
  return { handle, token: verify.session_token };
}

test("the dashboard passes axe, signed in", async ({ page, context }) => {
  await signedInSeller(context, "axe-dash");

  await page.goto("/dashboard");
  await expect(page.locator("h1").first()).toBeVisible();
  // The scan's own control: the region under test is actually in the DOM being scanned. Axe
  // reports no violations for markup that is not there, so an unrendered strip would "pass".
  await expect(page.locator("[data-dash-attention]")).toBeVisible();
  await expectNoViolations(page);
});

test("the dashboard passes axe with a saved profile — avatar and the verify strip", async ({
  page,
  context,
}) => {
  // Some regions of `/dashboard` render only for a seller who has SAVED a profile: the avatar
  // control, the link rows, and the D58 verify strip. The scan above runs on an account that
  // claims a handle and saves nothing, so none of them is in the DOM it reads — and an ungated
  // surface is exactly the drift D74 §2.18's "gated in CI" prevents.
  const { token } = await signedInSeller(context, "axe-prof");
  const saved = await fetch(`${API}/v1/my/profile`, {
    method: "PUT",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({
      display_name: "Maya Chen",
      bio: "I fix Rust.",
      kind: "human",
      links: [{ kind: "github", url: "https://github.com/maya", label: null }],
    }),
  });
  expect(saved.ok).toBe(true);

  await gotoDashboard(page, "profile");
  // Two controls, one per region, because axe is silent about markup that is not there.
  await expect(page.locator("[data-dash-profile]")).toBeVisible();
  await expect(page.locator("[data-dash-verify]").first()).toBeVisible();
  await expectNoViolations(page);
});

test("the settings page passes axe — the ladder, the locks and the explanations", async ({
  page,
  context,
}) => {
  // `/dashboard/settings` is a whole page of its own: a radio ladder where some rungs are disabled
  // and carry a reason, four explained fieldsets, and a `role="status"` lock line. Every one of
  // those is an accessibility question, and no other scan reaches them.
  const { handle, token } = await signedInSeller(context, "axe-set");
  // $5.00/hour exactly, so the page renders BOTH states of a rung — available, and greyed with a
  // reason. A rate that cleared everything would leave the disabled half unscanned.
  await putListing(handle, { blockMinutes: 60, floorMinor: 500 }, token);

  await page.goto("/dashboard/settings");
  await expect(page.locator("[data-ladder]")).toBeVisible();
  await expect(page.locator("[data-rung-reason]").first()).toBeVisible();
  await expect(page.locator("[data-explain=block]")).toBeVisible();
  await expectNoViolations(page);
});

// SPDX-License-Identifier: Apache-2.0
/**
 * The tag index (`/tags`) and the site shell around it.
 *
 * The index's promises are HTTP-level — every row server-rendered, the filter a plain GET — so
 * most assertions here read raw responses the way `agent-readable.spec.ts` does, not a hydrated
 * DOM: a check that needs JavaScript to pass would be measuring the wrong guarantee. The one
 * browser test drives the shell, whose promise is the opposite: plain links that navigate.
 */

import { expect, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import { API, gotoDashboard, postClaim, sellerSession, uniqueHandle } from "./helpers";

// The stack under test, from the one place that decides it. A copied literal here is what
// pointed this file at a stack that was not running the moment a second posture existed.
const WEB = E2E_WEB;

/** The response body with SSR's comment markers removed — streaming interleaves them between
 *  text nodes (`1<!--!$--> of…`), and every assertion here is about the visible text. */
async function visibleText(path: string): Promise<string> {
  const raw = await (await fetch(`${WEB}${path}`)).text();
  return raw.replace(/<!--[^>]*?-->/g, "");
}

/**
 * Just the A–Z block of a `/tags` response.
 *
 * The page carries the same tag twice — once in the busiest list, once as a chip — so a
 * whole-document assertion cannot say anything about the GRID. The first draft of the cursor test
 * below asserted on the whole page and failed for exactly that reason: the tag it expected the
 * cursor to have moved past was still sitting in the ranking above it, which is correct.
 */
function grid(html: string): string {
  const start = html.indexOf('id="all-tags"');
  if (start === -1) return "";
  const end = html.indexOf("</section>", start);
  return html.slice(start, end === -1 ? undefined : end);
}

/**
 * Seeds a rank claim through the public API — the same call the product will make. A claim on a
 * tag that does not exist yet mints its board, which is exactly the behaviour the first test
 * leans on: the tag under test is unique per run, so it provably did not exist before this POST.
 */
async function placeClaim(tag: string, seller: string, amountMinor: number): Promise<void> {
  // Delegates to the shared helper so the CREDENTIAL lives in one place. This was a copy of that
  // helper’s fetch, in two spec files, which is why one missing session showed up as eight
  // failures under the launch posture rather than as one.
  await postClaim({ seller, tag, amountMinor });
}

test("a fresh claim mints its tag onto /tags in the initial HTML", async () => {
  const slug = uniqueHandle("e2e-tags");
  // Seconds-since-epoch as the amount: the e2e database is never reset and /tags shows the
  // busiest 100 by money, so a fixed $7 claim sinks below a hundred accumulated runs' tags
  // (this spec found that the day the page capped at 100). Each run strictly outranks every
  // earlier one — the suite's established idiom (see home-and-daily.spec.ts).
  await placeClaim(slug, uniqueHandle("e2e-tagger"), Math.floor(Date.now() / 1000));

  // Raw response, no browser: the row must be in the HTML the server sends, because that is the
  // SSR guarantee — a crawler or an agent never runs the hydration that could paper over its
  // absence. (The index shows the busiest 100; the escalating amount above guarantees a place.)
  const response = await fetch(`${WEB}/tags`);
  expect(response.status).toBe(200);
  const html = await response.text();
  expect(html).toContain(`/tag/${slug}`);
  // The ordering disclosure ships with the list it explains, not only in the footer.
  expect(html).toContain("what sellers paid");
});

test("the filter narrows server-side from the query param", async () => {
  const slug = uniqueHandle("e2e-tagq");
  // Seconds-since-epoch as the amount: the e2e database is never reset and /tags shows the
  // busiest 100 by money, so a fixed $7 claim sinks below a hundred accumulated runs' tags
  // (this spec found that the day the page capped at 100). Each run strictly outranks every
  // earlier one — the suite's established idiom (see home-and-daily.spec.ts).
  await placeClaim(slug, uniqueHandle("e2e-tagger"), Math.floor(Date.now() / 1000));

  // A filtered URL is ordinary server HTML: the unique slug matches exactly one tag, and the
  // page says so with both numbers — "1 of M" — in the response body itself. Streaming SSR
  // interleaves comment markers BETWEEN text nodes (`1<!--!$--> of…`), so the raw body is
  // stripped of comments before matching — the visible text is what the assertion is about.
  const raw = await (await fetch(`${WEB}/tags?q=${encodeURIComponent(slug)}`)).text();
  const hit = raw.replace(/<!--[^>]*?-->/g, "");
  expect(hit).toContain(`/tag/${slug}`);
  expect(hit).toMatch(/1 of [\d,]+ tags/);

  // The control: a query nothing contains excludes our tag and renders the honest empty state.
  // Without this, "the filter narrows" could pass on a filter that ignores its input.
  const miss = await (await fetch(`${WEB}/tags?q=zzz-none-${Date.now()}`)).text();
  expect(miss).not.toContain(`/tag/${slug}`);
  expect(miss).toContain("No tags match");
});

test("the A–Z index reaches a tag by cursor, and the cursor is exclusive", async () => {
  const slug = uniqueHandle("e2e-tagaz");
  // $7 is enough: the A–Z grid is name-ordered, so unlike the busiest list it does not care how
  // much was paid — which is half of why the grid exists.
  await placeClaim(slug, uniqueHandle("e2e-tagger"), 700);

  // The slug minus its last character sorts immediately below the slug itself (a proper prefix
  // precedes its extensions), so this is the alphabetical page the tag falls on — without the
  // test having to walk twenty pages of a database that is shared and never reset.
  const justBefore = slug.slice(0, -1);
  const onIt = grid(await visibleText(`/tags?from=${encodeURIComponent(justBefore)}`));
  expect(onIt).toContain(`/tag/${slug}`);

  // The control, and the property a cursor lives or dies by: starting AT the tag must not serve
  // it again. Without this, "the grid found my tag" would pass on a cursor that ignores its input
  // or includes its own boundary — the second of which silently duplicates a row across pages.
  const past = grid(await visibleText(`/tags?from=${encodeURIComponent(slug)}`));
  expect(past).not.toContain(`/tag/${slug}`);
  // …and the grid was actually rendered, so the control above cannot pass by being empty for the
  // wrong reason (a missing block contains nothing, including the thing under test).
  expect(past).toContain("All tags, A–Z");
});

/**
 * 🔴 The ruling: `/tags` shows ONE market, Humans unless the URL names agents,
 * and the number beside a tag is that market's ranks claimed, the same number the tag's own board
 * shows ("plumbing shows 3 but /tag/plumbing shows 2" was both markets against one). Every tag link
 * carries the market, so the click lands on the board the number counted.
 */
test("/tags counts one market, the same number the tag's board shows", async () => {
  const slug = uniqueHandle("e2e-tagmkt");
  // Two human ranks (two sellers: one seller's second claim adds to the first) and one agent rank
  // on the same tag, so a count over both markets (3) and the human board's count (2) differ.
  await placeClaim(slug, uniqueHandle("e2e-tagmkt-h"), 700);
  await placeClaim(slug, uniqueHandle("e2e-tagmkt-h"), 700);
  await postClaim({
    seller: uniqueHandle("e2e-tagmkt-a"),
    tag: slug,
    amountMinor: 700,
    market: "agent",
  });

  // The A–Z chip's count, on the alphabetical page the tag falls on (see the cursor test above).
  const chipCount = (html: string) =>
    new RegExp(
      `href="/tag/${slug}(?:\\?market=agents)?"[^>]*>[\\s\\S]*?class="tag-chip-count">([\\d,]+)`,
    ).exec(grid(html))?.[1];
  const from = encodeURIComponent(slug.slice(0, -1));

  const humans = await visibleText(`/tags?from=${from}`);
  expect(grid(humans)).toContain(`href="/tag/${slug}"`);
  expect(chipCount(humans), "the Humans index counts the human ranks only").toBe("2");
  // The chip's number is labelled, so a reader knows what it counts.
  expect(grid(humans)).toContain("ranks claimed today on each tag's Humans board");

  const agents = await visibleText(`/tags?market=agents&from=${from}`);
  expect(grid(agents), "the agent index links the agent board").toContain(
    `href="/tag/${slug}?market=agents"`,
  );
  expect(chipCount(agents), "the Agents index counts the agent rank only").toBe("1");
  // The switch says which market the page is showing.
  expect(agents).toMatch(/<a[^>]*aria-current="page"[^>]*>Agents<\/a>/);

  // And the tag's own boards say the same numbers.
  const tile = (html: string) =>
    /class="counter-value">([\d,]+)<\/span>\s*<span class="counter-label">ranks? claimed/.exec(
      html,
    )?.[1];
  expect(tile(await visibleText(`/tag/${slug}`))).toBe("2");
  expect(tile(await visibleText(`/tag/${slug}?market=agents`))).toBe("1");
});

test("the count beside the A–Z page is the population, not the page", async () => {
  // Two tags of our own, so the population is provably larger than the tail this test looks at.
  const seller = uniqueHandle("e2e-tagpop");
  await placeClaim(uniqueHandle("e2e-tagpop-a"), seller, 700);
  await placeClaim(uniqueHandle("e2e-tagpop-b"), seller, 700);

  // The field itself, at the smallest page there is. This is the assertion that does not depend
  // on how many tags the database happens to hold: one row back, and a total that is not one.
  // A total derived from the rows returned answers "1" here, always.
  const one = (await (await fetch(`${API}/v1/tags?limit=1`)).json()) as {
    tags: unknown[];
    total: number;
  };
  expect(one.tags).toHaveLength(1);
  expect(one.total).toBeGreaterThan(1);

  // And the page prints a population rather than its own row count. A cursor deliberately near the
  // END of the index, so the block is SMALL while the number beside it is not — this page would
  // otherwise read "2 of 2 tags" on a market with thousands.
  const named = (await (await fetch(`${API}/v1/tags?order=name&limit=500`)).json()) as {
    tags: { tag: string }[];
    total: number;
  };
  expect(named.total).toBeGreaterThan(2);
  const cursor = named.tags[named.tags.length - 3]?.tag;
  expect(cursor, "the index must hold at least three tags for a tail to exist").toBeTruthy();

  const html = grid(await visibleText(`/tags?from=${encodeURIComponent(cursor ?? "")}`));
  const chips = (html.match(/class="tag-chip"/g) ?? []).length;
  const printed = /([\d,]+) of ([\d,]+) tags, in name order/.exec(html);
  expect(printed, "the A–Z block states how much of the whole it is showing").not.toBeNull();

  const shown = Number((printed?.[1] ?? "").replace(/,/g, ""));
  const population = Number((printed?.[2] ?? "").replace(/,/g, ""));
  expect(shown).toBe(chips);
  expect(population).toBeGreaterThan(chips);
});

test("Start a new tag hands the slug to the claim form, prefilled", async ({ page, context }) => {
  // A seller with a handle: the dashboard's tags panel — and therefore the claim form the mint
  // block hands off to — exists only once an account has one.
  const handle = uniqueHandle("e2e-mint");
  const token = await sellerSession(handle);
  await context.addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);

  // Which claim form the mint door opens is a fact about the deployment, not about this test.
  // Where a checkout rail is installed it leads to `/claim`, which a signed-out seller can
  // finish; where there is none it leads to the dashboard's rank panel behind the sign-in door.
  // Asked of the stack, because the stack owns the answer — an environment variable here would be
  // a second source of truth about the very thing under test.
  const terms = (await (await fetch(`${API}/v1/checkout/terms`)).json()) as Record<string, unknown>;
  const element = terms.checkout === true && terms.tos !== "" && terms.privacy !== "";
  // The dashboard renders a different claim form per posture — it may not host a card box (its
  // CSP depends on shipping no framework script), so under a rail it carries the values one hop
  // to `/claim` instead, under its own ids.
  const dashTag = element ? "#claim-tag-checkout" : "#claim-tag";
  const dashAmount = element ? "#claim-amount-checkout" : "#claim-amount";

  // The empty control FIRST, so "the field holds the tag" cannot pass on a field that is simply
  // never empty.
  await gotoDashboard(page, "tags");
  await expect(page.locator(dashTag)).toHaveValue("");

  const slug = uniqueHandle("e2e-minted");
  // The mint block is the SELLER's (Feature 025): it lives on /sell/tags and never on the
  // buyer's /tags — asserted first, because a door that moved is a door that could have doubled.
  await page.goto("/tags");
  await expect(page.locator("#mint-tag")).toHaveCount(0);
  await page.goto("/sell/tags");
  await page.fill("#mint-tag", slug);
  await page.getByRole("button", { name: "Claim it" }).click();

  // A plain GET form: the tag travels in the URL, and the claim form opens holding it. The tag
  // rides under the bare `tag` on BOTH doors — `claimPrefill` and the dashboard both read it
  // under that name — which is why this hand-off did not have to change when the address did.
  await expect(page).toHaveURL(`${WEB}${element ? "/claim" : "/dashboard"}?tag=${slug}`);
  // The prefill arrives in the form the door opened, under that page's own field id.
  await expect(page.locator(element ? "[data-checkout-tag]" : dashTag)).toHaveValue(slug);
  // The amount is NOT prefilled — what a claim costs is the seller's decision, never a link's.
  await expect(page.locator(element ? "[data-checkout-amount-input]" : dashAmount)).toHaveValue("");
});

test("the shell's nav links a board page to /tags, and discloses on the way", async ({ page }) => {
  // tag-000000 has no CLAIMS since the board moved onto real data, so this lands on the
  // unclaimed-tag CTA page — which renders the full shell, which is all this test reads.
  await page.goto("/tag/tag-000000");

  // The skip link is in the shell on every page. Attachment and target are asserted — not
  // visibility, because it is deliberately off-screen until focused.
  const skip = page.locator("a.skip-link");
  await expect(skip).toHaveCount(1);
  await expect(skip).toHaveAttribute("href", "#main");

  // The tabs over the board are plain links; on this runtime-free page the click is a real navigation,
  // which is the shell's whole claim: it works identically with no JavaScript attached.
  const nav = page.getByRole("navigation", { name: "In this section" });
  await expect(nav.getByRole("link", { name: "Daily" })).toHaveAttribute("href", "/daily");
  await nav.getByRole("link", { name: "Tags" }).click();
  await expect(page).toHaveURL(`${WEB}/tags`);
  await expect(page.getByRole("heading", { level: 1, name: "Tags" })).toBeVisible();

  // The shell renders on the destination too — header and footer are site-wide. (The footer has
  // no standing "Ranked placement is always disclosed" line;
  // the boards carry D48's disclosure beside themselves.)
  await expect(page.getByRole("navigation", { name: "Sections" })).toHaveCount(1);
  await expect(
    page.locator("footer.site-foot").getByRole("navigation", { name: "Legal" }),
  ).toHaveCount(1);
  await expect(page.locator("footer.site-foot a[href='/llms.txt']")).toHaveCount(1);
});

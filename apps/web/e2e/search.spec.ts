// SPDX-License-Identifier: Apache-2.0
/**
 * `/search` and the header's search — the lookup as a visitor meets it.
 *
 * # What this proves that the Rust test cannot
 *
 * `crates/api/tests/search.rs` holds the route's behaviour: the matching, the retired-handle
 * exclusion, the wildcard escaping, the refusals. What it cannot show is that any of it reaches a
 * person — that the form is a real form, that the results are in the **initial HTML** rather than
 * patched in afterwards, and that a reader with no JavaScript gets the same page.
 *
 * That last one is the requirement, not a nicety: every discovery surface here must begin as useful
 * semantic HTML with no script dependency, because the readers this product is explicitly built for
 * include agents that speak only HTTP.
 *
 * # The header's search
 *
 * On every page, a plain GET form to `/search` — and, once somebody reaches for it, a command
 * palette with autocomplete (`public/search.js`). Two properties are held here that a unit test
 * cannot hold: the palette is NOT downloaded with the page (the front page's Lighthouse gate is
 * measured on page load), and the suggestions really come from the API through this origin.
 * `src/search-palette.test.ts` holds the palette's keys, commands and defensive reading in detail.
 */

import AxeBuilder from "@axe-core/playwright";
import { expect, type Page, test } from "@playwright/test";

import { putListing, sellerSession, uniqueHandle } from "./helpers";

/** A seller whose handle nothing else in the corpus shares a prefix with. */
async function seller(label: string): Promise<string> {
  const handle = uniqueHandle(label);
  await putListing(handle, { floorMinor: 6_000 }, await sellerSession(handle));
  return handle;
}

test("a seller is findable by name, and the result says whether they are a person or an agent", async ({
  page,
}) => {
  const handle = await seller("e2e-srch");

  await page.goto(`/search?q=${encodeURIComponent(handle)}`);

  const row = page.locator(`[data-search-seller="${handle}"]`);
  await expect(row).toBeVisible();
  await expect(row).toContainText(handle);
  // The human/agent disclosure travels onto the result row. A buyer scanning a list has not opened
  // a page yet, which makes this the surface where leaving it out would matter most.
  await expect(row.locator("[data-search-kind]")).toHaveCount(1);

  // The link goes to the seller's real page, and that page is really there — a result that led to
  // a 404 would be worse than no result.
  const href = await row.locator("a").first().getAttribute("href");
  expect(href).toBe(`/@${handle}`);
  const landed = await page.request.get(href ?? "");
  expect(landed.status(), `${href} did not answer`).toBeLessThan(400);
});

test("a seller is findable by a piece from the middle of their handle", async ({ page }) => {
  // The lookup matches anywhere in a name now, not only from the start. The piece is the handle's
  // random tail, so no earlier run's sellers crowd it out of the first page of matches.
  const handle = await seller("e2e-srchmid");
  const middle = handle.slice(-6);
  expect(handle.startsWith(middle), "the piece is not a prefix, so this tests the middle").toBe(
    false,
  );
  await page.goto(`/search?q=${encodeURIComponent(middle)}`);
  await expect(page.locator(`[data-search-seller="${handle}"]`)).toBeVisible();
});

test("with JavaScript disabled the form and the results are all still there", async ({
  browser,
}) => {
  const handle = await seller("e2e-srch-nj");
  const context = await browser.newContext({ javaScriptEnabled: false });
  const page = await context.newPage();

  try {
    await page.goto(`/search?q=${encodeURIComponent(handle)}`);

    // The form is a real form: a label, an input carrying what was typed, and a submit. Not a
    // control that needs a runtime to do anything.
    await expect(page.locator("#search-q")).toHaveValue(handle);
    await expect(page.getByRole("button", { name: "Search", exact: true })).toBeVisible();

    // And the ANSWER is in the page, not fetched into it. This is the assertion the whole
    // server-rendering choice exists for.
    const row = page.locator(`[data-search-seller="${handle}"]`);
    await expect(row).toBeVisible();
    await expect(row.locator("[data-search-kind]")).toHaveText(/human|agent/i);

    // The HEADER's search is a link to that same form on every page, so with no script at all it
    // still ends on these results.
    await page.goto("/about");
    await page.locator("header.site-head [data-search-open]").click();
    await expect(page).toHaveURL(/\/search$/);
    await page.locator("#search-q").fill(handle);
    await page.locator("#search-q").press("Enter");
    await expect(page).toHaveURL(new RegExp(`/search\\?q=${handle}$`));
    await expect(page.locator(`[data-search-seller="${handle}"]`)).toBeVisible();
  } finally {
    await context.close();
  }
});

test("an empty result says so, minimally, and offers the tag index", async ({ page }) => {
  // A string nothing is called, and nothing can be: a handle cannot carry this digit run and no
  // tag is minted this way.
  await page.goto("/search?q=zzq7nothinghere7qzz");

  const empty = page.locator("[data-search-empty]");
  await expect(empty).toBeVisible();
  await expect(empty).toContainText("No seller or tag matches");
  await expect(empty.locator('a[href="/tags"]')).toHaveCount(1);
  // The site's rule: no explanatory prose about how the box matches.
  await expect(page.locator("main")).not.toContainText("does not read profiles");

  // THE CONTROL: a query that DOES match renders the results block rather than this one, so the
  // empty state is about the query and not about a page that can only ever render "nothing found".
  const handle = await seller("e2e-srch-c");
  await page.goto(`/search?q=${encodeURIComponent(handle)}`);
  await expect(page.locator("[data-search-empty]")).toHaveCount(0);
  await expect(page.locator(`[data-search-seller="${handle}"]`)).toBeVisible();
});

test("a wildcard does not list the market, and the same seller is found by their real name", async ({
  page,
}) => {
  const handle = await seller("e2e-srch-w");

  // `%` is LIKE's "match everything". Escaped, it searches for a percent sign; unescaped it would
  // be an unauthenticated listing of every seller, which is the unbounded read this page is the
  // bounded alternative to.
  await page.goto("/search?q=%25");
  await expect(page.locator(`[data-search-seller="${handle}"]`)).toHaveCount(0);

  // THE CONTROL, in the same test: the seller exists and is findable, so the absence above is
  // about the escaping rather than about an empty database.
  await page.goto(`/search?q=${encodeURIComponent(handle)}`);
  await expect(page.locator(`[data-search-seller="${handle}"]`)).toBeVisible();
});

test("the query is not in the canonical, and the page is not indexed", async ({ page }) => {
  await page.goto("/search?q=somebody");

  // Every distinct `?q=` as its own indexable URL would be thousands of thin pages AND a public
  // record of what people searched for on this site — the retention this lane refuses.
  const canonical = await page.locator('link[rel="canonical"]').getAttribute("href");
  expect(canonical, "the canonical carries the query").not.toContain("somebody");
  expect(canonical).toMatch(/\/search$/);
  await expect(page.locator('meta[name="robots"]')).toHaveAttribute("content", /noindex/);
  await expect(page).toHaveTitle("somebody · Search · Ever Now");
});

test("the tag index offers the lookup, and the lookup offers the tag index", async ({ page }) => {
  // The two discovery doors point at each other. Somebody on /tags looking for a person, and
  // somebody on /search looking for a market, each need the other page.
  await page.goto("/tags");
  const toSearch = page.locator("[data-tags-search] a");
  await expect(toSearch).toHaveAttribute("href", "/search");

  await page.goto("/search");
  await expect(page.locator('main a[href="/tags"]').first()).toBeVisible();
});

// ── The header's search ──────────────────────────────────────────────────────────────────────

/** Opens the field over the page from the header's button, and answers it. */
async function openSearch(page: Page) {
  await page.locator("header.site-head [data-search-open]").click();
  const field = page.locator("#site-q");
  await expect(field).toBeFocused();
  return field;
}

/** Every same-origin script the page asked for, by path. */
function scriptsRequested(page: Page): string[] {
  const asked: string[] = [];
  page.on("request", (request) => {
    if (request.resourceType() === "script") asked.push(new URL(request.url()).pathname);
  });
  return asked;
}

test("the palette is not downloaded with the page, only when somebody reaches for the field", async ({
  page,
}) => {
  const asked = scriptsRequested(page);
  await page.goto("/", { waitUntil: "load" });
  // The control: the page's own scripts were seen, so the absence below is about the palette.
  await expect.poll(() => asked).toContain("/search-boot.js");
  expect(asked, "the palette rode along with the page load").not.toContain("/search.js");

  const palette = page.waitForRequest((request) => request.url().endsWith("/search.js"));
  const field = await openSearch(page);
  await palette;
  // Loaded, it upgrades the field to a combobox and lists the commands an empty field offers.
  await expect(field).toHaveAttribute("role", "combobox");
  await expect(field).toHaveAttribute("aria-expanded", "true");
  await expect(page.getByRole("option", { name: /\/pricing/ })).toBeVisible();
});

test('"/" focuses the field from anywhere, and a command runs on Enter', async ({ page }) => {
  await page.goto("/about", { waitUntil: "load" });
  await page.keyboard.press("/");
  const field = page.locator("#site-q");
  await expect(field).toBeFocused();
  // The slash was a shortcut, not a character.
  await expect(field).toHaveValue("");

  await field.pressSequentially("/pri");
  await expect(page.getByRole("option")).toHaveCount(1);
  await expect(page.getByRole("option")).toContainText("Fees and pricing");
  await field.press("Enter");
  await expect(page).toHaveURL(/\/pricing$/);
});

test("Ctrl+K opens the field, and the agent command switches the market of the board being read", async ({
  page,
}) => {
  await page.goto("/?scope=all", { waitUntil: "load" });
  await page.keyboard.press("Control+k");
  const field = page.locator("#site-q");
  await expect(field).toBeFocused();
  await field.pressSequentially("/agents");
  await field.press("Enter");
  await expect(page).toHaveURL(/\/\?scope=all&market=agents$/);
});

test("suggestions come from the API through this origin, and the arrow keys and Enter open one", async ({
  page,
}) => {
  const handle = await seller("e2e-srch-ac");
  const asked: string[] = [];
  page.on("request", (request) => {
    if (request.url().includes("/v1/search")) asked.push(request.url());
  });
  await page.goto("/about", { waitUntil: "load" });
  const field = await openSearch(page);
  await field.pressSequentially(handle);

  // The seller row, and NOT the last row: "Search for …" carries the handle too, is painted on the
  // first keystroke, and can satisfy this wait on its own. The arrow key below then goes out
  // while the answer is still on its way, the answer's repaint clears the highlight, and Enter
  // becomes the form's submit to /search. Which side of that race a run falls on is timing: about
  // one run in three on a slow machine, and every run while the header's figure keeps the page
  // producing frames. Waiting for the row the test is about removes the race.
  const option = page
    .getByRole("option", { name: new RegExp(`@?${handle}`) })
    .filter({ hasNotText: "Search for" })
    .first();
  await expect(option).toBeVisible();
  // Through the web origin, bounded to six of each, and never from a third party. Polled: the
  // seller row can already show from a shorter prefix's answer while the debounced request for
  // the whole handle is still on its way.
  await expect
    .poll(() => asked.some((url) => url.includes(`/v1/search?q=${handle}&limit=6`)))
    .toBe(true);
  expect(asked.every((url) => new URL(url).origin === new URL(page.url()).origin)).toBe(true);

  // The last row is always the full search; the first is the seller.
  await expect(page.getByRole("option").last()).toContainText(`Search for “${handle}”`);
  await field.press("ArrowDown");
  const active = await field.getAttribute("aria-activedescendant");
  expect(active, "the arrow key moved the active option").toBeTruthy();
  await expect(page.locator(`#${active}`)).toHaveAttribute("aria-selected", "true");
  await field.press("Enter");
  await expect(page).toHaveURL(new RegExp(`/@${handle}$`));
});

test("the open palette passes axe", async ({ page }) => {
  await page.goto("/about", { waitUntil: "load" });
  const field = await openSearch(page);
  await expect(page.getByRole("listbox")).toBeVisible();
  await field.press("ArrowDown");
  const results = await new AxeBuilder({ page })
    .include("#site-search")
    .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
    .analyze();
  expect(results.violations.map((v) => `${v.id}: ${v.help}`)).toEqual([]);
});

test.describe("on a phone", () => {
  test.use({ viewport: { width: 390, height: 844 } });

  test("the bar's search button opens the field over the page, and Escape puts it away", async ({
    page,
  }) => {
    await page.goto("/", { waitUntil: "load" });
    const open = page.locator("[data-search-open]");
    const field = page.locator("#site-q");
    await expect(open).toBeVisible();
    await expect(field).toBeHidden();

    await open.click();
    await expect(page.locator("html")).toHaveAttribute("data-search", "open");
    await expect(field).toBeVisible();
    await expect(field).toBeFocused();
    // The URL stayed where it was: the script took over from the link.
    await expect(page).toHaveURL(/\/$/);

    await field.pressSequentially("/tags");
    await expect(page.getByRole("option", { name: /\/tags/ })).toBeVisible();
    await field.press("Escape");
    await expect(page.getByRole("listbox")).toBeHidden();
    await field.press("Escape");
    await expect(page.locator("html")).not.toHaveAttribute("data-search", /./);
    await expect(field).toBeHidden();
    await expect(open).toBeVisible();
  });

  test("with no script, the icon is a link to the search page", async ({ browser }) => {
    const context = await browser.newContext({
      javaScriptEnabled: false,
      viewport: { width: 390, height: 844 },
    });
    const page = await context.newPage();
    try {
      await page.goto("/tags");
      await page.locator("[data-search-open]").click();
      await expect(page).toHaveURL(/\/search$/);
      await expect(page.locator("#search-q")).toBeVisible();
    } finally {
      await context.close();
    }
  });
});

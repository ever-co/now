// SPDX-License-Identifier: Apache-2.0
/**
 * The row under the header (D128, and ruling 3's table of contents): the pages of this section as
 * tabs, and the sections of a long read in an "On this page" list.
 *
 * It is held in a browser rather than in a unit test because three of the four properties only exist
 * there: that a row's fragment finds a heading in the RENDERED page, that pressing it moves the reader
 * to it, and that the mark follows them as they scroll.
 *
 * # The no-JavaScript run is not a bonus case, it is the floor
 *
 * Every one of these pages is runtime-free (`routes-runtime.ts`): the row is server HTML and
 * `public/toc.js` only ever adds a mark to it. So the whole navigation contract is run once with
 * scripting disabled, and that run is the one that would catch a list quietly rebuilt out of handlers.
 *
 * # Axe at two widths, with the list open
 *
 * `a11y.spec.ts` scans these pages at the desktop default with the list closed. An open list covers
 * the page's first lines, and WCAG 2.2's target-size rule is a phone rule.
 */

import AxeBuilder from "@axe-core/playwright";
import { expect, type Page, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";

const TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];

/**
 * The long reads, and what each one's row must contain.
 *
 * `sections` and `first` are spelled out rather than read from `~/sections`, because a suite that
 * derives its expectation from the same table the page derives its list from proves only that one
 * module is self-consistent. These numbers came from reading the pages. `tabs` is the documents of
 * the set, written out so that adding one has to be said here too.
 */
const LONG_READS = [
  {
    path: "/manifesto",
    sections: 7,
    first: "Time is the only asset everyone owns and nobody can trade",
    tabs: 0,
  },
  { path: "/tos", sections: 9, first: "What Ever Now is", tabs: 8 },
  { path: "/aup", sections: 8, first: "What this policy covers", tabs: 8 },
  // /refunds has nine sections: the ninth is the buyer's cancellation before a block starts
  // (D74 §2.10), which the product performs.
  { path: "/refunds", sections: 9, first: "What this policy covers", tabs: 8 },
  { path: "/privacy", sections: 6, first: "What we store", tabs: 8 },
  { path: "/cookies", sections: 6, first: "What this policy covers", tabs: 8 },
  { path: "/dpa", sections: 10, first: "Who is who", tabs: 8 },
  { path: "/subprocessors", sections: 3, first: "Sub-processors", tabs: 8 },
  { path: "/security", sections: 5, first: "Identity", tabs: 8 },
] as const;

const list = (page: Page) => page.locator("details.page-toc");
const openList = (page: Page) => list(page).locator("summary").click();

/** Every section the list offers, as `{ href, label }`, in reading order. */
async function tocRows(page: Page) {
  return page.locator("a[data-toc]").evaluateAll((nodes) =>
    nodes.map((node) => ({
      href: node.getAttribute("href") ?? "",
      label: node.textContent?.trim() ?? "",
    })),
  );
}

for (const { path, sections, first, tabs } of LONG_READS) {
  test(`${path} lists its own sections, each a real heading, beside its set`, async ({ page }) => {
    await page.goto(path);
    // The control: the page rendered. An assertion against a 500 would otherwise read as "no list"
    // rather than "no page".
    await expect(page.locator("h1").first()).toBeVisible();
    const rows = await tocRows(page);
    expect(rows.length, `${path}: sections`).toBe(sections);
    expect(rows[0]?.label, `${path}: first section`).toBe(first);
    await expect(page.locator(".page-tabs a"), `${path}: its set`).toHaveCount(tabs);
    for (const { href, label } of rows) {
      expect(href.startsWith("#"), `${path}: ${label} → ${href}`).toBe(true);
      const target = page.locator(href);
      await expect(target, `${path}: ${href} has no heading`).toHaveCount(1);
      // The row's label is the heading's words, not a second wording of them. The heading carries a
      // permalink whose text is "#", so the check is containment.
      await expect(target, `${path}: ${href} says something else`).toContainText(label);
    }
  });
}

test("the list marks the section the reader is inside, and moves it as they scroll", async ({
  page,
}) => {
  await page.goto("/dpa");
  const marked = page.locator("a[data-toc][aria-current='location']");
  await expect(marked).toHaveCount(1);
  await expect(marked).toHaveAttribute("href", "#who-is-who");

  // Pressing a row is the reader's own action, the mark has to agree with it, and the list gets out
  // of the way of what they asked for.
  await openList(page);
  await page.locator("a[data-toc][href='#breach-notice']").click();
  await expect(marked).toHaveAttribute("href", "#breach-notice");
  await expect(list(page)).not.toHaveAttribute("open", /.*/);

  // A jump that is not a press, which is the case an IntersectionObserver band cannot see: the
  // heading moves from below the line to above it inside one frame, never intersecting.
  await page.evaluate(() => document.getElementById("transfers")?.scrollIntoView());
  await expect(marked).toHaveAttribute("href", "#transfers");

  // Exactly one, still, and the tab that says which PAGE this is has been left alone.
  await expect(marked).toHaveCount(1);
  await expect(page.locator(".page-tabs a[aria-current='page']")).toHaveAttribute("href", "/dpa");
  await page.evaluate(() => window.scrollTo(0, 0));
  await expect(marked).toHaveAttribute("href", "#who-is-who");
});

/**
 * The heading stops BELOW everything that stays on screen, the header and this row, rather than under
 * it: `anchors.css` sets that scroll-margin.
 */
test("a section scrolls into view clear of the header and of the row itself", async ({ page }) => {
  await page.goto("/tos");
  await openList(page);
  await page.locator("a[data-toc][href='#disputes']").click();
  await expect(page).toHaveURL(`${E2E_WEB}/tos#disputes`);
  const clearance = await page.evaluate(() => {
    const top = document.getElementById("disputes")?.getBoundingClientRect().top ?? -1;
    const bottoms = ["header.site-head .site-bar", ".page-row"].map(
      (part) => document.querySelector(part)?.getBoundingClientRect().bottom ?? 9999,
    );
    return top - Math.max(...bottoms);
  });
  expect(clearance, "the heading is on screen and under nothing").toBeGreaterThan(0);
  await expect(page.locator("#disputes")).toBeInViewport();
});

test("the row works with scripting disabled", async ({ browser }) => {
  const context = await browser.newContext({ javaScriptEnabled: false });
  const page = await context.newPage();
  await page.goto(`${E2E_WEB}/dpa`);
  expect((await tocRows(page)).length, "the list is server HTML").toBe(10);
  // Nothing is marked, and that is correct rather than broken: a fragment is not part of the URL the
  // server sees, so position is knowable only in a browser that is running the script.
  await expect(page.locator("a[data-toc][aria-current]")).toHaveCount(0);
  await openList(page);
  await page.locator("a[data-toc][href='#transfers']").click();
  await expect(page).toHaveURL(`${E2E_WEB}/dpa#transfers`);
  await expect(page.locator("#transfers")).toBeInViewport();
  await page.locator(".page-tabs a[href='/subprocessors']").click();
  await expect(page).toHaveURL(`${E2E_WEB}/subprocessors`);
  await context.close();
});

test("on a phone the list opens over the page, inside the window, and its rows are tappable", async ({
  browser,
}) => {
  const context = await browser.newContext({ viewport: { width: 390, height: 844 } });
  const page = await context.newPage();
  await page.goto(`${E2E_WEB}/dpa`);
  await openList(page);
  const boxes = await page.locator("a[data-toc]").evaluateAll((nodes) =>
    nodes.map((node) => {
      const box = node.getBoundingClientRect();
      return { height: box.height, left: box.left, right: box.right };
    }),
  );
  expect(boxes).toHaveLength(10);
  for (const box of boxes) {
    expect(box.height, "a row, in CSS pixels").toBeGreaterThanOrEqual(24);
    expect(box.left).toBeGreaterThanOrEqual(0);
    expect(box.right).toBeLessThanOrEqual(390);
  }
  await page.locator("a[data-toc]").nth(5).click();
  await expect(page).toHaveURL(`${E2E_WEB}/dpa#breach-notice`);
  await expect(page.locator("#breach-notice")).toBeInViewport();
  await context.close();
});

for (const { path } of [...LONG_READS, { path: "/start" }]) {
  for (const viewport of [
    { width: 1440, height: 900 },
    { width: 390, height: 844 },
  ]) {
    test(`${path} passes axe at ${viewport.width}px, with the list open`, async ({ browser }) => {
      // Two of these are the longest documents on the site, and axe reads every node of them.
      test.slow();
      const context = await browser.newContext({ viewport });
      const page = await context.newPage();
      await page.goto(`${E2E_WEB}${path}`);
      if (path !== "/start") {
        await openList(page);
        // The control: the open list is IN what is scanned.
        await expect(page.locator("a[data-toc]").first()).toBeVisible();
      }
      const results = await new AxeBuilder({ page }).withTags(TAGS).analyze();
      expect(
        results.violations.map((v) => `${v.id}: ${v.help} (${v.nodes.length} nodes)`),
        `${path} at ${viewport.width}`,
      ).toEqual([]);
      await context.close();
    });
  }
}

/**
 * `toc.js` is served to the pages that have a list and to no others: the whole reason it is a
 * separate bundle rather than more lines in `shell.js`.
 */
test("the position script is sent only where there is something to mark", async ({ page }) => {
  const loads = async (path: string) => {
    const response = await page.request.get(`${E2E_WEB}${path}`);
    // 200, or the 401 the dashboard answers a signed-out request with, which is still a page.
    expect([200, 401], path).toContain(response.status());
    return (await response.text()).includes('src="/toc.js"');
  };
  for (const path of ["/tos", "/dpa", "/manifesto", "/docs", "/docs/api"]) {
    expect(await loads(path), `${path} has a list`).toBe(true);
  }
  for (const path of [
    "/",
    "/tags",
    "/pricing",
    "/sell",
    "/about",
    "/start",
    "/login",
    "/dashboard",
  ]) {
    expect(await loads(path), `${path} has none`).toBe(false);
  }
});

// SPDX-License-Identifier: Apache-2.0
/**
 * The website's frame (ruling D128, docs/architecture/ui-shell-and-theme.md §2): the header and its
 * menus, the page row, the footer, the theme, the skip link, and the menu on a phone. The app's frame,
 * which only a signed-in person sees, is `app-shell.spec.ts`.
 *
 * A signed-out page carries NONE of the app: no markup, no script, no styles (D105 §7). It is
 * asserted here on every page class, and the test at the end injects the panel and must go red.
 *
 * Everything asserted here is server HTML plus a 1 KB plain script; nothing depends on the
 * framework runtime, and the runtime-free pages are used on purpose where the property is "this
 * works with no framework at all".
 */

import { expect, type Page, test } from "@playwright/test";

import { frameTracesIn } from "./frame";
import { E2E_HOME, E2E_WEB } from "./global-setup";
import { signInBrowser, uniqueHandle } from "./helpers";

const MARKET = ["Hire", "Today", "All-time", "Daily", "Tags", "Stats"];
const DOCS = ["How it works", "Docs", "API", "MCP", "About"];

/**
 * One page of each rendering class, with the row under the header each one gets: the pages of its
 * section as tabs, and how many sections its "On this page" list has. Both are functions of the URL
 * (src/shell/nav.ts). The two pages that open with the prompt have no tabs: the home page and the
 * selling page. What the list says is `page-toc.spec.ts`'s; here it is only counted.
 */
const PAGES: readonly { path: string; tabs: readonly string[]; toc: number }[] = [
  { path: "/", tabs: [], toc: 0 },
  { path: "/today", tabs: MARKET, toc: 0 },
  { path: "/?market=agents", tabs: MARKET, toc: 0 },
  { path: "/tags", tabs: MARKET, toc: 0 },
  { path: "/daily", tabs: MARKET, toc: 0 },
  { path: "/about", tabs: DOCS, toc: 0 },
  { path: "/docs", tabs: DOCS, toc: 4 },
  { path: "/sell", tabs: [], toc: 0 },
  {
    path: "/sell/tags",
    tabs: [
      "How selling works",
      "Claim your rank",
      "Start a new tag",
      "Tags for sellers",
      "Pricing for sellers",
    ],
    toc: 0,
  },
  { path: "/pricing", tabs: [], toc: 0 },
  { path: "/login", tabs: [], toc: 0 },
  // An ERROR route, signed out: "every route a signed-out visitor loads" includes the one a crawler
  // probing dead links loads most (D105).
  { path: "/foo/bar", tabs: [], toc: 0 },
];

const HEADER = ["Buy", "Sell", "Pricing", "Docs", "Manifesto"] as const;

/** How much of the window the page itself has, and whether anything stands beside it. */
function columnsBeside(page: Page) {
  return page.evaluate(() => {
    const canvas = (document.querySelector(".canvas") as Element).getBoundingClientRect();
    return { left: canvas.left, width: canvas.width, window: document.body.clientWidth };
  });
}

test("signed out: the header, the page row and the footer, and no side column, on every page class", async ({
  page,
}) => {
  // Every page class in one test: a load, the frame's assertions and a raw fetch for each. Each
  // assertion keeps its own 10 s `expect` timeout.
  test.setTimeout(PAGES.length * 10_000);
  for (const { path, tabs, toc } of PAGES) {
    await page.goto(path);
    const head = page.locator("header.site-head");
    await expect(head).toBeVisible();
    const sections = page.getByRole("navigation", { name: "Sections" });
    for (const label of HEADER) {
      await expect(
        sections.locator("a.nav-flat", { hasText: new RegExp(`^${label}$`) }),
        `${path}: ${label}`,
      ).toBeVisible();
    }
    // THE PAGE HAS THE WINDOW'S WHOLE WIDTH. The left column and the assistant's strip are what D128
    // took away, so it is the geometry that is asserted, not the absence of two class names.
    const beside = await columnsBeside(page);
    expect(beside.left, `${path}: nothing to the left of the page`).toBe(0);
    expect(beside.width, `${path}: nothing to the right of the page`).toBe(beside.window);

    // The row under the header: this section's pages, and this page's sections.
    const row = page.getByRole("navigation", { name: "In this section" });
    await expect(row.getByRole("link"), `${path}: tabs`).toHaveText([...tabs]);
    await expect(page.locator("a[data-toc]"), `${path}: sections`).toHaveCount(toc);

    await expect(head.locator(".site-bar").getByRole("link", { name: "Sign in" })).toBeVisible();
    await expect(head.getByRole("link", { name: "Get Started" })).toHaveAttribute("href", "/start");

    // …and none of the app, in the raw response: markup, script or styles.
    const served = await (await page.request.get(path)).text();
    expect(frameTracesIn(served), `${path}: the app's traces in the raw HTML`).toEqual([]);

    await expect(page.locator("a.skip-link")).toHaveAttribute("href", "#main");
    await expect(page.locator("#main")).toHaveCount(1);
    // Search is a link to its own page, so it works with no script; `search.spec.ts` drives the field.
    await expect(head.getByRole("link", { name: "Search", exact: true })).toHaveAttribute(
      "href",
      "/search",
    );
    const legal = page.getByRole("navigation", { name: "Legal" });
    for (const label of [
      "Terms",
      "Acceptable use",
      "Refunds",
      "Privacy",
      "Cookies",
      "DPA",
      "Sub-processors",
      "Security",
      "Cookie preferences",
    ]) {
      await expect(
        legal.getByRole("link", { name: label, exact: true }),
        `${path}: ${label}`,
      ).toBeVisible();
    }
    const footer = page.locator("footer.site-foot");
    await expect(footer).toContainText("© 2026 Ever Co. LTD All rights reserved.");
    // Ever's other products, each once for a reader: the row's second copy is out of the tree.
    const products = page.getByRole("region", { name: "Ever products" }).getByRole("link");
    const names = await products.evaluateAll((all) => all.map((a) => a.textContent));
    expect(names.length, `${path}: Ever's products`).toBeGreaterThan(10);
    expect(new Set(names).size, `${path}: each product once`).toBe(names.length);

    // The footer's brand row (Ever's own): the figure and
    // "ever®" alone, as every Ever product's footer draws them (docs/brand/ever-logo-lockup.md),
    // never the product's word. Asserted as SIZE rather than as presence: an SVG that rendered
    // at 0 is present in the DOM and invisible on the page, which is the failure worth catching
    // — and this figure draws the HEADER's star through `<use>`, so a broken reference is
    // exactly that failure. One wordmark, because two would mean the header's had been
    // duplicated into the footer.
    const lockup = page.locator("footer.site-foot .foot-lockup");
    await expect(lockup, `${path}: footer wordmark`).toHaveCount(1);
    await expect(lockup).toHaveAttribute("data-logo", "ever");
    const drawn = await lockup.evaluate((el) => {
      const box = el.getBoundingClientRect();
      return { h: Math.round(box.height), w: Math.round(box.width) };
    });
    expect(drawn.h, `${path}: the footer wordmark's drawn height`).toBe(18);
    expect(drawn.w, `${path}: the footer wordmark's drawn width`).toBe(80);
    const footFigure = page.locator("footer.site-foot [data-logo='ever-figure']");
    await expect(footFigure, `${path}: footer figure`).toHaveCount(1);
    const star = await footFigure.evaluate((el) => {
      // The LAID-OUT box, from the computed style: the figure is turning, and a turning box's
      // bounding rectangle is whatever its corners sweep at that instant (32 to 45px).
      const style = getComputedStyle(el);
      // The star the two <use> elements resolve to: a reference that found nothing has no box.
      const ink = (el.querySelector("use") as SVGGraphicsElement).getBBox();
      return { box: [style.width, style.height], ink: Math.round(ink.width) };
    });
    expect(star.box, `${path}: the footer figure's box`).toEqual(["32px", "32px"]);
    expect(star.ink, `${path}: the footer figure draws the header's star`).toBe(40);
    // It leads to Ever's home, and the two drawings are inside that one link. `/home`, not the
    // apex written out: check-canonical-origin.mjs forbids naming a public origin here.
    const footBrand = page.locator("footer.site-foot a:has(> .foot-lockup)");
    await expect(footBrand, `${path}: the footer brand's link`).toHaveCount(1);
    await expect(footBrand).toHaveAttribute("href", "/home");
    await expect(footBrand).toHaveAccessibleName("Ever home");
    // The product's word is NOT in the footer's brand row: the header carries it.
    await expect(page.locator("footer.site-foot [data-logo='ever-now']")).toHaveCount(0);
    await expect(footer.locator(".foot-brand")).toContainText("Born in Ever Labs.");
    await expect(footer.locator(".foot-brand")).toContainText("the open market for time");
    // The whole sentence, the same as NOTICE and TRADEMARKS.md, so a drift shows.
    await expect(footer.locator(".site-foot-tm")).toHaveText(
      "Ever® and Ever Now™ are trademarks of Ever Co. LTD.",
      { useInnerText: true },
    );
  }
});

test("the section and the current page are marked with aria-current, and only those", async ({
  page,
}) => {
  const section = page.locator("a.nav-flat[aria-current='page']");
  const tab = page.locator(".page-tabs a[aria-current='page']");
  for (const [path, inHeader, inTabs] of [
    // Nobody has chosen anything on the home page; on today's board, they have.
    ["/", [], []],
    ["/hire", ["Buy"], ["Hire"]],
    ["/today", ["Buy"], ["Today"]],
    ["/tags", ["Buy"], ["Tags"]],
    ["/?scope=all", ["Buy"], ["All-time"]],
    ["/sell", ["Sell"], []],
    ["/sell/tags", ["Sell"], ["Tags for sellers"]],
    ["/docs/api", ["Docs"], ["API"]],
    // A seller page belongs to the buyer's section and to no view in it: nothing is falsely current.
    [`/@${uniqueHandle("shell-nobody")}`, ["Buy"], []],
    ["/login", [], []],
  ] as const) {
    await page.goto(path);
    await expect(section, `${path}: header`).toHaveText([...inHeader]);
    await expect(tab, `${path}: tabs`).toHaveText([...inTabs]);
  }
});

test("the header's menus and links go where they say, and the lockup is Ever's", async ({
  page,
}) => {
  await page.goto("/about");
  const sections = page.getByRole("navigation", { name: "Sections" });
  // A label leads where it says. "Buy" is today's board; the all-time view keeps its own name.
  const door = (label: string) =>
    sections.locator("a.nav-flat", { hasText: new RegExp(`^${label}$`) });
  for (const [label, href] of [
    ["Buy", "/today"],
    ["Sell", "/sell"],
    ["Pricing", "/pricing"],
    ["Manifesto", "/manifesto"],
  ] as const) {
    await expect(door(label)).toHaveAttribute("href", href);
  }
  // A menu opens under a pointer and under the keyboard's focus, and is out of reach otherwise.
  const allTime = sections.getByRole("link", { name: "All-time", exact: true });
  await expect(allTime).toBeHidden();
  await door("Buy").hover();
  await expect(allTime).toBeVisible();
  await expect(allTime).toHaveAttribute("href", "/?scope=all");
  await page.mouse.move(5, 700);
  await expect(allTime).toBeHidden();
  await door("Buy").focus();
  await expect(allTime).toBeVisible();

  // THE LOCKUP, at the family's numbers (docs/brand/ever-logo-lockup.md): sizes, not presence.
  const figure = page.locator("header.site-head .launcher .ever-mark");
  const wordmark = page.locator("header.site-head a.brand-word [data-logo='ever-now']");
  // The LAID-OUT sizes, from the computed style: the figure is turning, and a turning box's
  // bounding rectangle is whatever its corners sweep at that instant (32 to 45px).
  const sizeOf = (el: Element) => {
    const style = getComputedStyle(el);
    return [style.width, style.height].map((px) => Math.round(Number.parseFloat(px) * 10) / 10);
  };
  expect(await figure.evaluate(sizeOf), "the figure's 32px box").toEqual([32, 32]);
  expect(await wordmark.evaluate(sizeOf), "the wordmark at 1 unit = 1px").toEqual([115.4, 21.5]);
  const row = await page.locator("header.site-head .lockup").evaluate((el) => {
    const boxOf = (part: string) => (el.querySelector(part) as Element).getBoundingClientRect();
    const [mark, word] = [boxOf(".ever-sw-trigger"), boxOf("a.brand-word")];
    return {
      heights: [mark.height, word.height],
      gap: Math.round((word.left - mark.right) * 10) / 10,
      off: Math.abs(mark.top + mark.height / 2 - (word.top + word.height / 2)),
    };
  });
  expect(row.gap, "figure to wordmark").toBe(8);
  expect(row.off, "figure and wordmark share a middle line").toBeLessThanOrEqual(0.5);
  for (const height of row.heights)
    expect(height, "a target a thumb can take").toBeGreaterThanOrEqual(32);
  // The figure turns once in 9s without end, as on every Ever site...
  expect(
    await figure.evaluate((el) => {
      const style = getComputedStyle(el);
      return [style.animationName, style.animationDuration, style.animationIterationCount];
    }),
  ).toEqual(["ever-mark-spin", "9s", "infinite"]);
  // ...and stands still for a reader who asked their system to stop motion.
  await page.emulateMedia({ reducedMotion: "reduce" });
  expect(await figure.evaluate((el) => getComputedStyle(el).animationName)).toBe("none");
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await expect(page.locator("header.site-head a.brand-word")).toHaveAttribute("href", "/");
  await expect(page.locator("header.site-head a.brand-word")).toHaveAccessibleName("Ever Now home");

  // AND THE ROUTE ACTUALLY LEAVES. Asserting the href alone would be WEAKER than what this
  // test checked before: it would prove the mark points at a route without proving the route
  // goes anywhere - a test that passes by absence. maxRedirects:0 so the redirect itself is the
  // observation; the destination is another property this suite cannot reach.
  const hop = await page.request.get("/home", { maxRedirects: 0 });
  expect(hop.status(), "/home redirects rather than rendering").toBe(308);
  const dest = hop.headers().location ?? "";
  // AND IT IS THE CONFIGURED ORIGIN, not the fallback. A `resolveHome()` that tests a property
  // `normaliseOrigin` never returns falls through to DEFAULT_ORIGIN every time and never reads
  // the configured value — in production, sending every reader who clicks the wordmark to
  // `http://127.0.0.1:8991` — and a weaker form of this line, asking only that the destination be
  // http(s) and not the market, passes on that loopback default. Compared exactly, with the
  // trailing slash tolerated, because the property is "the configured value came back" and
  // nothing weaker distinguishes the defect.
  expect(dest.replace(/\/$/, ""), "/home resolves EVER_NOW_HOME_URL").toBe(E2E_HOME);
  // The two icons carry names, not alt text on an image, and make no third-party request.
  const head = page.locator("header.site-head .site-bar");
  await expect(head.getByRole("link", { name: "Ever Now on GitHub" })).toHaveAttribute(
    "href",
    "https://github.com/ever-co/now",
  );
  await expect(head.getByRole("link", { name: "Ever on Discord" })).toHaveAttribute(
    "href",
    "https://discord.gg/msqRJ4w",
  );
  await expect(page.locator("header.site-head img")).toHaveCount(0);
  await door("Buy").click();
  await expect(page).toHaveURL(`${E2E_WEB}/today`);
  // Choosing "Buy" is what brings the boards' row; the brand leads back to the page without it.
  const pages = page.getByRole("navigation", { name: "In this section" });
  await expect(pages.locator("a[aria-current='page']")).toHaveText("Today");
  await page.getByRole("link", { name: "Ever Now home" }).first().click();
  await expect(page).toHaveURL(`${E2E_WEB}/`);
  await expect(page.locator(".ask")).toBeVisible();
  await expect(pages).toHaveCount(0);
});

test("the figure opens Ever's app launcher, which lists the other products and closes on Escape", async ({
  page,
}) => {
  await page.goto("/pricing");
  const figure = page.locator("header.site-head").getByRole("button", {
    name: "Switch to another Ever platform or app",
  });
  await expect(figure).toHaveAttribute("aria-expanded", "false");
  // Nothing of the list is fetched on arrival: it is not what the page was opened for.
  await page.waitForLoadState("networkidle");
  const fetched = () =>
    page.evaluate(
      () =>
        performance.getEntriesByType("resource").filter((entry) => /switcher/.test(entry.name))
          .length,
    );
  expect(await fetched(), "the switcher's files before anybody moved").toBe(0);
  // Nor by what a browser does on its own: a scroll and a focus with no hand behind them.
  await page.evaluate(() => {
    scrollTo(0, 200);
    document.querySelector<HTMLElement>("footer a")?.focus();
  });
  await page.waitForTimeout(300);
  expect(await fetched(), "the switcher's files after a scroll nobody made").toBe(0);
  // One press is enough, although the list is only fetched now: the press is kept for it.
  await figure.click();
  const panel = page.getByRole("dialog");
  await expect(panel).toBeVisible();
  expect(await fetched()).toBeGreaterThan(0);
  await expect(panel).toContainText("Works");
  await expect(panel).toContainText("Teams");
  await page.keyboard.press("Escape");
  await expect(panel).toHaveCount(0);

  // A mouse that travels is a person, before any press.
  await page.goto("/about");
  await page.mouse.move(600, 400);
  await page.mouse.move(700, 500);
  await expect.poll(fetched).toBeGreaterThan(0);
});

test("signed in, on a page of the website: the header has the person's way into the app", async ({
  page,
  context,
}) => {
  await signInBrowser(context, uniqueHandle("shell-in"));
  // The website's own pages stay the website for everybody: this one belongs to no app.
  await page.goto("/about");
  const bar = page.locator("header.site-head .site-bar");
  const door = bar.getByRole("link", { name: /Dashboard, signed in as/ });
  await expect(door).toHaveAttribute("href", "/dashboard");
  await expect(bar.getByRole("link", { name: "Sign in" })).toHaveCount(0);
  await expect(bar.locator(".avatar")).toHaveAttribute("aria-hidden", "true");
  await door.click();
  await expect(page.locator(".app-side")).toBeVisible();
  await expect(page.locator("header.site-head")).toHaveCount(0);
});

test("the theme toggle pins a theme on <html>, persists it, and survives a reload", async ({
  page,
}) => {
  await page.goto("/");
  const html = page.locator("html");
  const toggle = page.locator(".site-bar [data-theme-toggle]");
  await expect(toggle).toBeVisible();
  // Nothing stored: dark is the ground state (Feature 025), and the server says so.
  await expect(html).toHaveAttribute("data-theme", "dark");
  await expect(toggle).toHaveAttribute("aria-pressed", "true");

  await toggle.click();
  await expect(html).toHaveAttribute("data-theme", "light");
  await expect(toggle).toHaveAttribute("aria-pressed", "false");
  expect(await page.evaluate(() => localStorage.getItem("ever-theme"))).toBe("light");

  // The pin is applied BEFORE first paint on the next page: it is there on the raw document
  // state right after navigation, not after a script caught up.
  await page.goto("/tags");
  await expect(html).toHaveAttribute("data-theme", "light");
  await expect(toggle).toHaveAttribute("aria-pressed", "false");

  await toggle.click();
  await expect(html).toHaveAttribute("data-theme", "dark");
  expect(await page.evaluate(() => localStorage.getItem("ever-theme"))).toBe("dark");
});

test("with no script the page is dark whatever the OS says, and the toggle is not offered", async ({
  browser,
}) => {
  const context = await browser.newContext({
    javaScriptEnabled: false,
    colorScheme: "light",
  });
  const page = await context.newPage();
  await page.goto(`${E2E_WEB}/about`);
  // No pre-paint script ran, so no `data-js` and no pin — and the stylesheet consults no OS query.
  await expect(page.locator("html")).not.toHaveAttribute("data-js", /.*/);
  await expect(page.locator(".site-bar [data-theme-toggle]")).toBeHidden();
  // The dark tokens are in force: the page background is the Ever design's ground.
  const bg = await page.evaluate(() => getComputedStyle(document.body).backgroundColor);
  expect(bg).toBe("rgb(10, 10, 11)");
  await context.close();
});

test("the skip link is the first tab stop and moves focus into the canvas", async ({ page }) => {
  await page.goto("/tags");
  await page.keyboard.press("Tab");
  const skip = page.locator("a.skip-link");
  await expect(skip).toBeFocused();
  // Visible once focused — it is moved off-screen, never display:none.
  await expect(skip).toBeVisible();
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/#main$/);
  // The next Tab lands INSIDE the canvas, past the header and its menus.
  await page.keyboard.press("Tab");
  const insideMain = await page.evaluate(() => Boolean(document.activeElement?.closest("#main")));
  expect(insideMain).toBe(true);
});

test("on a phone: one menu holds everything the header does, and closes on Escape", async ({
  browser,
}) => {
  const context = await browser.newContext({ viewport: { width: 390, height: 844 } });
  const page = await context.newPage();
  await page.goto(`${E2E_WEB}/`);

  const menu = page.locator("[data-drawer-toggle]");
  const drawer = page.locator("#site-drawer");
  const nav = page.getByRole("navigation", { name: "Site" });
  await expect(menu).toBeVisible();
  await expect(menu).toHaveAttribute("aria-expanded", "false");
  await expect(page.getByRole("navigation", { name: "Sections" })).toBeHidden();
  await expect(page.getByRole("link", { name: "Search", exact: true })).toBeVisible();
  // Closed: off-canvas AND out of the accessibility tree (visibility: hidden).
  await expect(drawer).toBeHidden();

  await menu.click();
  await expect(menu).toHaveAttribute("aria-expanded", "true");
  await expect(drawer).toBeVisible();
  for (const label of HEADER) {
    await expect(nav.locator(".drawer-head", { hasText: new RegExp(`^${label}$`) })).toBeVisible();
  }
  await expect(nav.getByRole("link", { name: "Tags", exact: true })).toBeVisible();
  await expect(drawer.getByRole("link", { name: "Sign in" })).toHaveAttribute(
    "href",
    "/login?next=%2F",
  );
  // The theme is here in words, because the bar has no room for its button.
  const theme = drawer.getByRole("button", { name: /^Theme/ });
  await theme.click();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  // Focus moved into the menu, and the URL stayed clean: the script took over from `:target`.
  await expect(page).toHaveURL(`${E2E_WEB}/`);
  await page.keyboard.press("Escape");
  await expect(menu).toHaveAttribute("aria-expanded", "false");
  await expect(drawer).toBeHidden();
  await expect(menu).toBeFocused();
  await context.close();
});

/**
 * The narrow bar keeps the brand and drops the rest: the product's word and the theme first, then
 * Get Started. The figure and "ever®" stay on every width, as on Ever's other sites.
 */
test("on a narrow phone: the figure and ever® stay in the bar, and nothing covers anything", async ({
  browser,
}) => {
  const context = await browser.newContext({ viewport: { width: 360, height: 780 } });
  const page = await context.newPage();
  const wordmark = page.locator("header.site-head a.brand-word");
  const figure = page.locator("header.site-head .launcher .ever-mark");
  const menu = page.locator("[data-drawer-toggle]");

  /** Every drawn link and button of the bar that its own centre does not hit. */
  const covered = () =>
    page.evaluate(() => {
      const out: string[] = [];
      for (const el of document.querySelectorAll(".site-bar a, .site-bar button")) {
        const box = el.getBoundingClientRect();
        if (box.width === 0 || getComputedStyle(el).visibility === "hidden") continue;
        const hit = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2);
        if (hit === el || el.contains(hit)) continue;
        out.push((el.getAttribute("aria-label") ?? el.textContent ?? "").trim().slice(0, 30));
      }
      return out;
    });

  for (const width of [320, 360, 390]) {
    await page.setViewportSize({ width, height: 780 });
    await page.goto(`${E2E_WEB}/`);
    await expect(figure, `${width}px: the figure`).toBeVisible();
    await expect(wordmark, `${width}px: ever®`).toBeVisible();
    // Cropped after the registered ring (72.6px of its 115.4), never scaled.
    const cut = await wordmark.evaluate((el) => {
      const drawing = (el.querySelector("svg") as Element).getBoundingClientRect();
      return [el.getBoundingClientRect().width, drawing.width].map((n) => Math.round(n * 10) / 10);
    });
    expect(cut, `${width}px: the crop and the drawing's own width`).toEqual([72.6, 115.4]);
    expect(await covered(), `${width}px: nothing in the bar is painted over`).toEqual([]);
    const right = await menu.evaluate((el) => el.getBoundingClientRect().right);
    expect(right, `${width}px: the bar fits`).toBeLessThanOrEqual(width - 8);
    await expect(page.locator(".site-bar [data-theme-toggle]")).toBeHidden();
  }
  // THE CONTROL: on a desktop the whole word and the toggle are in the bar, so the rows above
  // measured a rule and not a missing element.
  await page.setViewportSize({ width: 1280, height: 780 });
  await page.goto(`${E2E_WEB}/`);
  await expect(page.locator(".site-bar [data-theme-toggle]")).toBeVisible();
  expect(Math.round((await wordmark.boundingBox())?.width ?? 0)).toBe(115);
  await context.close();
});

test("the drawer opens with no script at all, through :target", async ({ browser }) => {
  const context = await browser.newContext({
    javaScriptEnabled: false,
    viewport: { width: 390, height: 844 },
  });
  const page = await context.newPage();
  await page.goto(`${E2E_WEB}/tags`);
  const nav = page.getByRole("navigation", { name: "Site" });
  await expect(nav.getByRole("link", { name: "Daily", exact: true })).toBeHidden();
  await page.locator("[data-drawer-toggle]").click();
  await expect(page).toHaveURL(/#site-drawer$/);
  await expect(nav.getByRole("link", { name: "Daily", exact: true })).toBeVisible();
  // The drawer has finished sliding in — Playwright refuses to click a moving target, and the
  // 200 ms transition is a moving target until it lands.
  await expect(page.locator("#site-drawer")).toHaveCSS("transform", "none");
  // And it is still a real navigation: the link works without a framework.
  await nav.getByRole("link", { name: "Daily", exact: true }).click();
  await expect(page).toHaveURL(`${E2E_WEB}/daily`);
  await context.close();
});

/**
 * The mirror of the first test (D105 constraint 3 as D128 carries it): an absence gate that has
 * never been shown a presence is a gate nobody knows can fail. The app is put into a signed-out
 * response, by its markup and by each kind of rule, and the gate must say what came back.
 */
test("the app injected into a signed-out page turns the gate red", async ({ page }) => {
  const served = await (await page.request.get("/foo/bar")).text();
  expect(frameTracesIn(served)).toEqual([]);

  const withPanel = served
    .replace("</head>", "<style>.si-head{color:red}</style></head>")
    .replace("</body>", '<aside class="si" id="ever-si" aria-label="Ever SI"></aside></body>');
  expect(frameTracesIn(withPanel)).toEqual([
    "the Ever SI landmark",
    "1 selector(s) of the app in the inlined CSS, e.g. .si-head",
  ]);
  for (const [rule, selector] of [
    [".app-side{position:sticky;top:0}", ".app-side"],
    ["body:has(.app-side){padding:0}", "body:has(.app-side)"],
    ["@media (max-width:63.99em){.si{position:fixed}}", ".si"],
  ] as const) {
    const dirty = served.replace("</head>", `<style>${rule}</style></head>`);
    expect(frameTracesIn(dirty), rule).toEqual([
      `1 selector(s) of the app in the inlined CSS, e.g. ${selector}`,
    ]);
  }
});

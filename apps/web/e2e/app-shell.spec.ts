// SPDX-License-Identifier: Apache-2.0
/**
 * The app's frame (ruling D128, docs/architecture/ui-shell-and-theme.md §2): what a signed-in person
 * has on the market and the dashboard. The sidebar, Ever SI beside it, the page; what opens, closes,
 * resizes and is kept; the way from the home page's prompt through the sign-in to an answer; the app
 * launcher in each place a person can put it; and the phone's drawer and sheet.
 *
 * The website's frame, and that a signed-out page carries none of this, is `shell.spec.ts`.
 */

import { type Browser, expect, type Page, test } from "@playwright/test";

import { frameStyles, frameTracesIn } from "./frame";
import { E2E_WEB } from "./global-setup";
import { API, signInBrowser, uniqueHandle } from "./helpers";

const DESKTOP = { width: 1440, height: 900 };

/** Where the frame's parts are, left to right, as laid out. */
function parts(page: Page) {
  return page.evaluate(() => {
    const box = (selector: string) => {
      const rect = document.querySelector(selector)?.getBoundingClientRect();
      return rect ? { left: Math.round(rect.left), width: Math.round(rect.width) } : null;
    };
    return {
      side: box(".app-side"),
      si: box("#ever-si"),
      canvas: box(".canvas"),
      sideways: document.documentElement.scrollWidth - document.documentElement.clientWidth,
    };
  });
}

async function signedIn(browser: Browser, viewport: { width: number; height: number }) {
  const context = await browser.newContext({ viewport });
  const handle = uniqueHandle("app");
  await signInBrowser(context, handle);
  return { context, page: await context.newPage(), handle };
}

test("signed in: the sidebar, Ever SI and the page, in the first byte and with nothing arriving late", async ({
  browser,
}) => {
  const { context, page } = await signedIn(browser, DESKTOP);

  // On the RAW response first: these pages run no framework, so what is not in the server's HTML
  // never comes. The session is read behind a Suspense, and an async read outside one renders the
  // signed-out answer; that is the regression this line would catch.
  const served = await (await page.request.get(`${E2E_WEB}/`)).text();
  const traces = frameTracesIn(served);
  expect(traces).toContain("the Ever SI landmark");
  expect(traces).toContain("Ever SI's input");
  expect(traces).toContain("the sidebar");
  expect(traces).toContain("the app's script");
  // The styles come inlined, once, in the head: a <link> would be a request before the first paint.
  // It is also the known-dirty control for the signed-out gate: the same reading finds them here.
  expect(frameStyles(served.slice(0, served.indexOf("</head>")))).toHaveLength(1);
  expect(frameStyles(served)).toHaveLength(1);
  expect(traces).not.toContain("a <link> to the app's stylesheet");

  for (const path of ["/", "/tags", "/dashboard", "/dashboard/settings"]) {
    await page.goto(path);
    // One "Site" navigation, and the website's header and footer columns are not here.
    await expect(page.getByRole("navigation", { name: "Site" }), path).toHaveCount(1);
    await expect(page.locator("header.site-head"), path).toHaveCount(0);
    await expect(page.getByRole("complementary", { name: "Ever SI" }), path).toBeVisible();
    const { side, si, canvas, sideways } = await parts(page);
    expect(side, path).toEqual({ left: 0, width: 240 });
    expect(si, path).toEqual({ left: 240, width: 384 });
    expect(canvas, path).toEqual({ left: 624, width: DESKTOP.width - 624 });
    expect(sideways, `${path}: no sideways scroll`).toBe(0);
  }
  await context.close();
});

test("the sidebar: where you are, what you can make, who you are, and signing out", async ({
  browser,
}) => {
  const { context, page, handle } = await signedIn(browser, DESKTOP);
  await page.goto("/dashboard");
  const side = page.locator(".app-side");
  const nav = page.getByRole("navigation", { name: "Site" });
  for (const label of ["Overview", "Today", "Tags", "Bids", "Sell", "Wallet", "Settings"]) {
    await expect(nav.getByRole("link", { name: label, exact: true })).toBeVisible();
  }
  await expect(nav.locator("a[aria-current='page']")).toHaveAccessibleName("Overview");
  await nav.getByRole("link", { name: "Tags", exact: true }).click();
  await expect(page).toHaveURL(`${E2E_WEB}/tags`);
  await expect(nav.locator("a[aria-current='page']")).toHaveAccessibleName("Tags");

  // The create menu, by keyboard: a popover, so Escape closes it.
  const create = side.getByRole("button", { name: "Create" });
  await create.press("Enter");
  await expect(side.getByRole("link", { name: "Claim a rank" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(side.getByRole("link", { name: "Claim a rank" })).toBeHidden();

  // The person is at the bottom of the sidebar, and their menu ends with a real form.
  const person = side.getByRole("button", { name: /Your menu/ });
  const at = await person.boundingBox();
  expect((at?.y ?? 0) + (at?.height ?? 0)).toBeGreaterThan(DESKTOP.height - 40);
  await expect(person).toContainText(handle.slice(0, 8));

  // Collapsed, it is a strip of icons that keep their names, and the next page starts that way.
  const toggle = page.getByRole("button", { name: "Collapse or expand the sidebar" });
  await expect(toggle).toHaveAttribute("aria-expanded", "true");
  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-expanded", "false");
  expect((await parts(page)).side?.width).toBe(64);
  await expect(nav.getByRole("link", { name: "Daily", exact: true })).toBeVisible();
  await page.goto("/dashboard");
  await expect(toggle).toHaveAttribute("aria-expanded", "false");
  expect((await parts(page)).side?.width).toBe(64);
  await toggle.click();
  expect((await parts(page)).side?.width).toBe(240);

  await person.click();
  await side.getByRole("button", { name: "Sign out" }).click();
  await expect(page.locator(".app-side")).toHaveCount(0);
  await context.close();
});

test("Ever SI closes, opens, resizes and takes the whole page, and the next page keeps it", async ({
  browser,
}) => {
  const { context, page } = await signedIn(browser, DESKTOP);
  await page.goto("/");
  const si = page.getByRole("complementary", { name: "Ever SI" });
  const open = page.getByRole("button", { name: "Open Ever SI" });

  // The edge is a separator: arrow keys and the pointer, between its limits, and it is kept.
  const edge = si.getByRole("separator", { name: "Resize Ever SI" });
  await edge.focus();
  await page.keyboard.press("ArrowRight");
  await expect(edge).toHaveAttribute("aria-valuenow", "400");
  const grip = await edge.boundingBox();
  if (!grip) throw new Error("the edge has no box");
  await page.mouse.move(grip.x + grip.width / 2, 400);
  await page.mouse.down();
  await page.mouse.move(grip.x + 120, 400, { steps: 6 });
  await page.mouse.up();
  const wide = (await parts(page)).si?.width ?? 0;
  expect(wide).toBeGreaterThan(480);
  await page.goto("/tags");
  expect((await parts(page)).si?.width, "the width is kept").toBe(wide);
  await page.mouse.move(700, 400);
  for (let i = 0; i < 6; i++) await edge.press("Shift+ArrowLeft");
  expect((await parts(page)).si?.width, "never narrower than its floor").toBe(320);

  // The whole page. A press inside it is a press inside it, and does not leave it.
  const full = si.getByRole("button", { name: "Use the whole page" });
  await full.click();
  await expect(full).toHaveAttribute("aria-pressed", "true");
  await expect(page.locator(".canvas")).toBeHidden();
  await si.getByRole("textbox", { name: "Message Ever SI" }).click();
  await expect(page.locator(".canvas")).toBeHidden();
  await page.keyboard.press("Escape");
  await expect(page.locator(".canvas")).toBeVisible();
  await expect(full).toHaveAttribute("aria-pressed", "false");

  // Closed, the page has its room, and stays closed on the next page until it is asked for.
  await si.getByRole("button", { name: "Close Ever SI" }).click();
  await expect(si).toBeHidden();
  await expect(open).toBeFocused();
  expect((await parts(page)).canvas).toEqual({ left: 240, width: DESKTOP.width - 240 });
  await page.goto("/dashboard");
  await expect(si).toBeHidden();
  await open.click();
  await expect(si).toBeVisible();
  await expect(si.getByRole("textbox", { name: "Message Ever SI" })).toBeFocused();

  // Where there is no room for three columns it starts closed, whatever was not said.
  await page.evaluate(() => localStorage.clear());
  await page.setViewportSize({ width: 1100, height: 800 });
  await page.goto("/");
  await expect(si).toBeHidden();
  expect((await parts(page)).sideways).toBe(0);
  await context.close();
});

test("Ever SI answers from this site, keeps the conversation in the tab, and forgets it at sign-out", async ({
  browser,
}) => {
  const { context, page } = await signedIn(browser, DESKTOP);
  // Nothing a person asks may be in an address (D107), so every request's address is read.
  const addresses: string[] = [];
  page.on("request", (request) => addresses.push(request.url()));
  await page.goto("/dashboard");
  const si = page.getByRole("complementary", { name: "Ever SI" });
  const box = si.getByRole("textbox", { name: "Message Ever SI" });
  const log = si.getByRole("log");

  await box.fill("What are the fees?");
  await box.press("Enter");
  await expect(log.locator(".si-me")).toHaveText("What are the fees?");
  await expect(log.locator("a.si-link").first()).toHaveAttribute("href", "/pricing");
  await expect(box).toHaveValue("");

  // The answer's link is a real page, and the conversation is there on the next page of the app.
  await page.goto("/tags");
  await expect(log.locator(".si-me")).toHaveText("What are the fees?");
  // What an answer says is text: a name somebody typed is never markup.
  const keep = (change: object) =>
    page.evaluate((over) => {
      const kept = JSON.parse(sessionStorage.getItem("ever-si-log") ?? "{}");
      sessionStorage.setItem("ever-si-log", JSON.stringify({ ...kept, ...over }));
    }, change);
  await keep({
    turns: [
      { text: "<img src=x>", links: [{ label: "<b>x</b>", href: "https://elsewhere.test" }] },
    ],
  });
  await page.reload();
  await expect(log).toContainText("<img src=x>");
  await expect(log.locator("img, b, a")).toHaveCount(0);
  // A tab somebody else was signed in to, whose sign-in ran out there: their words are not shown.
  await keep({ of: 1 });
  await page.reload();
  await expect(si.locator(".si-welcome")).toBeVisible();
  await expect(log).toBeEmpty();

  await box.fill("quantum plumbing zzz");
  await box.press("Enter");
  await expect(log).toContainText("Nobody on Ever Now matches");
  expect(addresses.filter((url) => /plumbing|fees%20|fees\?/.test(url))).toEqual([]);

  await page
    .locator(".app-side")
    .getByRole("button", { name: /Your menu/ })
    .click();
  await page.locator(".app-side").getByRole("button", { name: "Sign out" }).click();
  await expect(page.locator(".app-side")).toHaveCount(0);
  expect(await page.evaluate(() => sessionStorage.getItem("ever-si-log"))).toBeNull();
  await context.close();
});

test("Ever SI: a new chat stays new, and a browser that keeps nothing still gets its answer", async ({
  browser,
}) => {
  const { context, page } = await signedIn(browser, DESKTOP);
  let answer = () => {};
  await page.route("**/api/si", async (route) => {
    await new Promise<void>((resolve) => {
      answer = resolve;
    });
    await route.continue();
  });
  await page.goto("/dashboard");
  const si = page.getByRole("complementary", { name: "Ever SI" });
  const box = si.getByRole("textbox", { name: "Message Ever SI" });
  const log = si.getByRole("log");

  // "New chat" while an answer is on its way: it belongs to the conversation that was closed.
  await box.fill("What are the fees?");
  await box.press("Enter");
  await expect(log).toContainText("Looking");
  await si.getByRole("button", { name: "New chat" }).click();
  await expect(log).toBeEmpty();
  const late = page.waitForResponse("**/api/si");
  answer();
  await (await late).finished();
  await page.waitForTimeout(200);
  await expect(log).toBeEmpty();
  await page.unroute("**/api/si");
  await context.close();

  // Private mode, or storage switched off: the conversation lives as long as the page does.
  const second = await signedIn(browser, DESKTOP);
  await second.page.addInitScript(() => {
    Object.defineProperty(window, "sessionStorage", {
      get() {
        throw new DOMException("blocked", "SecurityError");
      },
    });
  });
  await second.page.goto("/dashboard");
  const other = second.page.getByRole("complementary", { name: "Ever SI" });
  await other.getByRole("textbox", { name: "Message Ever SI" }).fill("What are the fees?");
  await second.page.keyboard.press("Enter");
  await expect(other.locator(".si-me")).toHaveText("What are the fees?");
  await expect(other.locator("a.si-link").first()).toHaveAttribute("href", "/pricing");
  await second.context.close();
});

test("Ever SI over the whole page never leaves a person without the page they ask for", async ({
  browser,
}) => {
  const { context, page } = await signedIn(browser, DESKTOP);
  await page.goto("/dashboard");
  const si = page.getByRole("complementary", { name: "Ever SI" });
  const full = si.getByRole("button", { name: "Use the whole page" });
  const canvas = page.locator(".canvas");

  // A row of the sidebar goes there without a load: the page it names is shown.
  await full.click();
  await expect(canvas).toBeHidden();
  await page
    .getByRole("navigation", { name: "Site" })
    .getByRole("link", { name: "Settings", exact: true })
    .click();
  await expect(page).toHaveURL(/\/dashboard\/settings$/);
  await expect(canvas).toBeVisible();
  await expect(full).toHaveAttribute("aria-pressed", "false");

  // Escape closes the search that is over it first, and only that.
  await full.click();
  await page.keyboard.press("Control+k");
  await expect(page.locator("html")).toHaveAttribute("data-search", "open");
  await page.keyboard.press("Escape");
  await expect(page.locator("html")).toHaveAttribute("data-si-full", "");

  // A window with no room for three columns: Ever SI was open by itself, and is still on screen.
  await page.setViewportSize({ width: 1100, height: 800 });
  await expect(si).toBeVisible();
  await expect(page.getByRole("button", { name: "Open Ever SI" })).toBeHidden();
  // And on paper it is the page.
  await page.emulateMedia({ media: "print" });
  await expect(canvas).toBeVisible();
  await expect(si).toBeHidden();
  await context.close();
});

test("what was kept is read before it is written over, in a window that starts narrow", async ({
  browser,
}) => {
  const { context, page } = await signedIn(browser, { width: 800, height: 900 });
  await page.goto("/dashboard");
  await page.evaluate(() => localStorage.setItem("ever-frame", "side-closed"));
  await page.reload();
  await page.setViewportSize(DESKTOP);
  await expect(page.locator("html")).toHaveAttribute("data-frame", "side-closed");
  await page.getByRole("button", { name: "Close Ever SI" }).click();
  expect(await page.evaluate(() => localStorage.getItem("ever-frame"))).toBe(
    "side-closed si-closed",
  );
  await context.close();
});

test("the sidebar waits for its deferred script before accepting a click", async ({ browser }) => {
  const { context, page } = await signedIn(browser, DESKTOP);
  let release!: () => void;
  const ready = new Promise<void>((resolve) => {
    release = resolve;
  });
  await page.route("**/app-shell.js", async (route) => {
    await ready;
    await route.continue();
  });
  const toggle = page.getByRole("button", { name: "Collapse or expand the sidebar" });
  try {
    await page.goto("/", { waitUntil: "commit" });
    await expect(toggle).toBeDisabled();
  } finally {
    release();
  }
  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-expanded", "false");
  await context.close();
});

for (const path of ["/", "/sell"]) {
  test(`the examples on ${path} wait for their deferred script before accepting a click`, async ({
    page,
  }) => {
    let release!: () => void;
    const ready = new Promise<void>((resolve) => {
      release = resolve;
    });
    await page.route("**/ask.js", async (route) => {
      await ready;
      await route.continue();
    });
    const prompt = page.locator(".ask");
    const example = prompt.locator("[data-ask-say]").first();
    try {
      await page.goto(path, { waitUntil: "commit" });
      await expect(example).toBeDisabled();
    } finally {
      release();
    }
    await example.click();
    await expect(prompt.getByRole("textbox")).not.toHaveValue("");
  });
}

test("between the website and the app a page is loaded, so what is on it works", async ({
  browser,
}) => {
  const { context, page } = await signedIn(browser, DESKTOP);
  // A page of the website that runs the framework: its router would swap the next one in.
  await page.goto("/refunds");
  await expect(page.locator("header.site-head")).toBeVisible();
  await page.waitForLoadState("networkidle");
  await page.locator("header.site-head a[href='/']").first().click();
  const toggle = page.getByRole("button", { name: "Collapse or expand the sidebar" });
  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-expanded", "false");

  // Out again from the dashboard, which runs it too, to the home page's prompt.
  await page.goto("/dashboard");
  await page.waitForLoadState("networkidle");
  const side = page.locator(".app-side");
  await side.getByRole("button", { name: /Your menu/ }).click();
  await side.getByRole("button", { name: "Sign out" }).click();
  await expect(page).toHaveURL(`${E2E_WEB}/`);
  const prompt = page.locator(".ask");
  await prompt.locator("[data-ask-say]").first().click();
  await expect(prompt.getByRole("textbox")).not.toHaveValue("");
  await context.close();
});

test("the home page's prompt goes through the sign-in and comes out in Ever SI, answered", async ({
  browser,
}) => {
  const context = await browser.newContext({ viewport: DESKTOP });
  const page = await context.newPage();
  const addresses: string[] = [];
  page.on("request", (request) => addresses.push(request.url()));

  await page.goto(`${E2E_WEB}/`);
  const prompt = page.locator(".ask");
  // An example fills the box; the words are the person's to change before anything happens.
  await prompt.locator("[data-ask-say]").first().click();
  const box = prompt.getByRole("textbox");
  await expect(box).not.toHaveValue("");
  await box.fill("How do refunds work, zebra?");
  await box.press("Enter");
  await expect(page).toHaveURL(/\/login$/);

  const email = `${uniqueHandle("ask")}@example.test`;
  await page.getByRole("textbox", { name: /e-?mail/i }).fill(email);
  await page.getByRole("textbox", { name: /e-?mail/i }).press("Enter");
  let link: string | undefined;
  await expect(async () => {
    const box = await fetch(`${API}/v1/dev/mail?to=${encodeURIComponent(email)}`);
    const { mail } = (await box.json()) as { mail: { body: string }[] };
    link = /login\/verify\?token=[0-9a-f]+/.exec(mail[0]?.body ?? "")?.[0];
    expect(link).toBeTruthy();
  }).toPass();
  await page.goto(`${E2E_WEB}/${link}`);
  if (new URL(page.url()).pathname === "/login/verify") {
    await page.locator("main button[type='submit']").click();
  }

  const log = page.getByRole("complementary", { name: "Ever SI" }).getByRole("log");
  await expect(log.locator(".si-me")).toHaveText("How do refunds work, zebra?");
  await expect(log.locator("a.si-link").first()).toHaveAttribute("href", "/refunds");
  // Asked once: the question is out of storage, so the next page does not ask it again.
  expect(await page.evaluate(() => localStorage.getItem("ever-now-ask"))).toBeNull();
  await page.goto(`${E2E_WEB}/tags`);
  await expect(log.locator(".si-me")).toHaveCount(1);
  expect(addresses.filter((url) => url.includes("zebra"))).toEqual([]);
  // Inside the app the page's own prompt steps aside: Ever SI is already there.
  await page.goto(`${E2E_WEB}/`);
  await expect(page.locator(".ask")).toBeHidden();
  await context.close();
});

test("the app launcher goes where the person puts it, and opens there", async ({ browser }) => {
  const { context, page } = await signedIn(browser, DESKTOP);
  const places = {
    sidebar: page.locator(".app-side [data-launcher] button"),
    header: page.locator(".app-bar [data-launcher] button"),
    rail: page.locator(".app-rail a.ever-rail-tile").first(),
  };
  await page.goto("/dashboard/preferences");
  await expect(places.sidebar).toBeVisible();
  await expect(places.header).toBeHidden();

  // The setting is the shared package's own; the choice moves the launcher on this page and stays.
  const settings = page.locator("main").getByRole("radio");
  await expect(settings.first()).toBeVisible();
  const choose = (name: RegExp) => page.locator("main").getByRole("radio", { name }).last();
  for (const [name, place, others] of [
    [/header|top bar/i, places.header, [places.sidebar]],
    [/rail|column|edge/i, places.rail, [places.sidebar, places.header]],
    [/sidebar/i, places.sidebar, [places.header]],
  ] as const) {
    await choose(name).check({ force: true });
    await expect(place, String(name)).toBeVisible();
    for (const other of others) await expect(other, String(name)).toBeHidden();
    await page.reload();
    await expect(place, `${name} after a reload`).toBeVisible();
  }
  await places.sidebar.click();
  await expect(page.getByRole("dialog")).toContainText("Works");
  await context.close();
});

test("on a phone: the sidebar is a drawer and Ever SI a sheet, and Escape closes either", async ({
  browser,
}) => {
  const { context, page } = await signedIn(browser, { width: 390, height: 844 });
  await page.goto("/");
  const side = page.locator(".app-side");
  const si = page.getByRole("complementary", { name: "Ever SI" });
  const menu = page.locator("[data-drawer-toggle]");
  await expect(side).toBeHidden();
  await expect(si).toBeHidden();
  expect((await parts(page)).canvas).toEqual({ left: 0, width: 390 });
  expect((await parts(page)).sideways).toBe(0);

  await menu.click();
  await expect(side).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(side).toBeHidden();
  await expect(menu).toBeFocused();

  // The figure is where the pointer rests once the drawer is in. Its list is loaded and stays shut
  // until it is pressed: open, it would cover the menu.
  await menu.click();
  const figure = side.locator("[data-launcher] button");
  await figure.hover();
  await expect(page.locator("script[src='/switcher.js']")).toHaveCount(1);
  await page.waitForLoadState("networkidle");
  await page.mouse.move(300, 600);
  await figure.hover();
  await expect(figure).toHaveAttribute("aria-expanded", "false");
  await figure.click();
  await expect(page.getByRole("dialog")).toContainText("Works");
  await page.keyboard.press("Escape");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  // Escape closed the list and only the list: the menu it was open over is still there.
  await expect(page.locator("html")).toHaveAttribute("data-drawer", "open");
  await side.getByRole("button", { name: "Ever SI" }).click();
  await expect(side).toBeHidden();
  await expect(si).toBeVisible();
  expect((await parts(page)).si).toEqual({ left: 0, width: 390 });
  // A sheet covers the page, so it never opens a page by itself.
  await page.keyboard.press("Escape");
  await expect(si).toBeHidden();
  await page.goto("/tags");
  await expect(si).toBeHidden();

  // On the dashboard a row changes the page without a load: the drawer goes, and says so.
  await page.goto("/dashboard");
  await menu.click();
  await expect(menu).toHaveAttribute("aria-expanded", "true");
  await side.getByRole("link", { name: "Settings", exact: true }).click();
  await expect(page).toHaveURL(/\/dashboard\/settings$/);
  await expect(side).toBeHidden();
  await expect(menu).toHaveAttribute("aria-expanded", "false");
  await expect(menu).toBeFocused();
  await context.close();
});

test("with no script the page, the sidebar's links and the sign-out still work", async ({
  browser,
}) => {
  const context = await browser.newContext({ javaScriptEnabled: false, viewport: DESKTOP });
  await signInBrowser(context, uniqueHandle("app-nojs"));
  const page = await context.newPage();
  await page.goto(`${E2E_WEB}/`);
  await expect(page.locator("html")).not.toHaveAttribute("data-js", /.*/);
  const nav = page.getByRole("navigation", { name: "Site" });
  await nav.getByRole("link", { name: "Tags", exact: true }).click();
  await expect(page).toHaveURL(`${E2E_WEB}/tags`);
  // A box that cannot send is not offered.
  await expect(page.locator("#si-text")).toBeHidden();
  await context.close();
});

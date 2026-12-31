// SPDX-License-Identifier: Apache-2.0
/**
 * The shell on a phone: one column, nothing off-screen.
 *
 * Regression guard for a layout the desktop-viewport suites cannot see and the phone drawer test
 * did not catch: below 64rem the shell grid collapses to one column, and a `.canvas` that keeps
 * its desktop `grid-column: 3` lands in a 0px implicit column — the page renders one word per
 * line off the right edge, with the Menu link pushed past the viewport (found in a real mobile
 * browser, where review had called it impossible).
 * The facts held here are geometric, not visual: the document does not scroll sideways, the canvas
 * is as wide as the viewport, and the header's last control is inside it.
 */

import { expect, test } from "@playwright/test";

import { E2E_WEB } from "./global-setup";
import { postClaim, putProfile, uniqueHandle } from "./helpers";

const PAGES = [
  "/",
  "/sell",
  "/sell/tags",
  "/pricing",
  "/manifesto",
  "/start",
  "/hire",
  "/tags",
  "/daily",
  "/stats",
  "/cookies",
];

test.use({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true });

for (const path of PAGES) {
  test(`${path} on a phone: one column, no sideways scroll, Menu within reach`, async ({
    page,
  }) => {
    await page.goto(`${E2E_WEB}${path}`);
    const geometry = await page.evaluate(() => {
      const canvas = document.querySelector(".canvas");
      const menu = document.querySelector(".bar-btn");
      const cols = getComputedStyle(
        document.querySelector(".shell") as Element,
      ).gridTemplateColumns;
      return {
        viewport: document.documentElement.clientWidth,
        scrollWidth: document.documentElement.scrollWidth,
        canvasWidth: canvas ? canvas.getBoundingClientRect().width : -1,
        canvasLeft: canvas ? canvas.getBoundingClientRect().left : -1,
        menuRight: menu ? menu.getBoundingClientRect().right : -1,
        cols,
      };
    });
    // 390 is the phone's own width. A page wider than that makes a mobile browser lay the whole page
    // out wider and zoom out, so comparing the page with `clientWidth` alone would agree with itself.
    expect(geometry.viewport, `${path}: laid out wider than the phone`).toBe(390);
    expect(geometry.scrollWidth, `${path}: scrollWidth ${JSON.stringify(geometry)}`).toBe(
      geometry.viewport,
    );
    expect(geometry.canvasLeft).toBe(0);
    expect(geometry.canvasWidth).toBe(geometry.viewport);
    expect(geometry.menuRight).toBeLessThanOrEqual(geometry.viewport);
    expect(geometry.cols.split(" ").length, `${path}: grid columns ${geometry.cols}`).toBe(1);
  });
}

/**
 * The cookie notice, on a phone: a bar that leaves the page room, and does not steal the
 * drawer's controls.
 *
 * Two facts, one page, because they are the same defect seen twice — a bottom bar bigger and
 * higher than it has any business being. Both are measured at 390x844 against the production
 * build, not reasoned about.
 *
 * ## 1. It does not take the drawer's controls
 *
 * The notice is `position: fixed` at the bottom of the viewport; the off-canvas drawer is fixed
 * all the way down to it. The two boxes overlap by construction, so the only question is which
 * one is on top. With the bar above the header, whose menu this is, a reader can open the menu and
 * then neither use nor close it: controls of this page's drawer, "Close menu" among them, return `.cookie-notice` (or a child of it) from
 * `document.elementFromPoint` at their own centres.
 *
 * A HIT TEST, not a geometry assertion, and that is the point: every one of those controls keeps a
 * correct, on-screen, non-zero rectangle either way, so `toBeVisible()` passes on all of them even
 * while they are untappable. `elementFromPoint` at the centre is the question a finger asks.
 *
 * 🛑 AN OVERLAP TEST NEEDS AN OVERLAP, or its green means nothing: with no bar rendered (a
 * browser that had already acknowledged it), or with a drawer short enough that no control ever
 * reaches the bar's strip of screen, "nothing is blocked" is true and vacuous. So the fixture is
 * asserted rather than assumed — the bar is present, and at least one drawer control's centre
 * really does land inside the bar's rectangle. `/cookies` is the page for this deliberately: its
 * drawer carries a table of contents AND the legal section list, which is what makes it long
 * enough to reach the bar at all.
 *
 * ## 2. It is a bar, not a panel
 *
 * At FIVE lines the bar is 186px — 22% of an 844px viewport, and enough to cover the footer's
 * legal row. The copy runs to three lines and 141px (16.7%).
 *
 * The fact asserted is the LINE COUNT, not a pixel height, and that is deliberate. Where a
 * sentence wraps is a property of the font, and the font here is `system-ui` — Segoe on the
 * Windows machine these numbers were measured on, something else on the Ubuntu runner this
 * executes on. A pixel ceiling tight enough to catch a 186px bar would be one font substitution
 * away from a red CI on a change nobody made. Line count survives the substitution and still
 * catches the regression: five lines fails, four passes, and the copy is at three with a line of
 * headroom. The lower bound is that assertion's own control — "at most four lines" is satisfied
 * perfectly by a bar that rendered no copy at all.
 */
test("the cookie notice is a bar on a phone, and the drawer's controls stay tappable", async ({
  page,
}) => {
  await page.goto(`${E2E_WEB}/cookies`);
  const notice = page.locator(".cookie-notice");
  await expect(notice).toBeVisible();

  const shape = await page.evaluate(() => {
    const copy = document.querySelector(".cookie-notice-copy") as HTMLElement;
    const bar = document.querySelector(".cookie-notice") as HTMLElement;
    const lineHeight = Number.parseFloat(getComputedStyle(copy).lineHeight);
    return {
      lines: Math.round(copy.getBoundingClientRect().height / lineHeight),
      barHeight: Math.round(bar.getBoundingClientRect().height),
      viewport: window.innerHeight,
    };
  });
  expect(shape.lines, `the notice copy wrapped to ${JSON.stringify(shape)}`).toBeLessThanOrEqual(4);
  expect(shape.lines, "the notice rendered no copy at all").toBeGreaterThanOrEqual(1);

  await page.locator("[data-drawer-toggle]").click();
  const drawer = page.locator("#site-drawer");
  await expect(drawer).toBeVisible();
  // Playwright refuses to click a moving target and elementFromPoint has no such scruples, so the
  // 200 ms slide is waited out here rather than measured through.
  await expect(drawer).toHaveCSS("transform", "none");

  const hits = await page.evaluate(() => {
    const panel = document.querySelector("#site-drawer") as HTMLElement;
    const notice = document.querySelector(".cookie-notice") as HTMLElement;
    const bar = notice.getBoundingClientRect();
    // Two sweeps, because the drawer scrolls and its last rows start below the fold: the top of
    // its list and the bottom of it. A control is judged only in the sweep where its centre is
    // inside the viewport — a point off-screen returns null, and null is not a blocked control,
    // it is a point nobody can press.
    const reachable = new Map<string, boolean>();
    let overTheBar = 0;
    for (const top of [0, panel.scrollHeight]) {
      panel.scrollTop = top;
      for (const el of [...panel.querySelectorAll("a[href], button")]) {
        const box = el.getBoundingClientRect();
        if (box.width === 0 || box.height === 0) continue;
        const cx = Math.round(box.left + box.width / 2);
        const cy = Math.round(box.top + box.height / 2);
        if (cx < 0 || cx >= window.innerWidth || cy < 0 || cy >= window.innerHeight) continue;
        if (cx >= bar.left && cx <= bar.right && cy >= bar.top && cy <= bar.bottom) overTheBar++;
        const hit = document.elementFromPoint(cx, cy);
        const reaches = Boolean(hit && (hit === el || el.contains(hit) || hit.contains(el)));
        const label = (el.textContent ?? "").trim().slice(0, 32) || "(unnamed)";
        reachable.set(label, (reachable.get(label) ?? false) || reaches);
      }
    }
    panel.scrollTop = 0;
    return {
      judged: reachable.size,
      overTheBar,
      unreachable: [...reachable].filter(([, reaches]) => !reaches).map(([label]) => label),
    };
  });
  // The fixture, asserted before the verdict it is the fixture for.
  expect(hits.judged, "no drawer control was judged at all").toBeGreaterThan(0);
  expect(
    hits.overTheBar,
    "no drawer control's centre lands inside the notice, so this page cannot see the defect",
  ).toBeGreaterThan(0);
  expect(hits.unreachable, "drawer controls the notice is painting over").toEqual([]);
});

/**
 * The activity feed's rows, at phone width, with a handle long enough to be the real case.
 *
 * The ten tests above measure the SHELL — the document does not scroll sideways, the canvas is as
 * wide as the viewport, the header's last control is reachable — and every one of them can pass
 * while the feed on the page they load is visibly broken. That is the gap this closes: a page can
 * satisfy every fact about its outer frame and still have a block inside it whose rows overflow
 * their own boxes and collide with the rows below.
 *
 * So the facts here are about the ROWS, and they are the two an overflowing box cannot satisfy:
 * `scrollHeight` no larger than `clientHeight` and `scrollWidth` no larger than `clientWidth`,
 * on EVERY row, with 1px of slack for the sub-pixel rounding a fractional line box produces.
 *
 * 🛑 THE FIXTURE IS THE TEST. A feed of six-character handles is a feed that fits, and asserting
 * on one proves nothing about the page a real marketplace renders. The seeded handle is 25
 * characters — inside the namespace's 30-character ceiling (`crates/core/src/handle.rs`) and the
 * length at which the defect stops being a squeeze and becomes a third line of content in a
 * two-line box. Against a row box too short for that third line these assertions fail on 5 of 5
 * rows at 390x844: `clientHeight` 39-40 against `scrollHeight` 47, and 59 on the rows carrying a
 * handle this long. The length is asserted below rather than trusted, because a future edit that
 * shortens the name to something tidier would leave a test that still passes and no longer looks.
 */
test("the activity feed on a phone: every row fits the box it draws", async ({ page }) => {
  // A plausible seller, not a stress string: a real person's compound name with the short
  // disambiguating tail handles grow when the plain name is taken. Uniqueness is what lets this
  // run against a database previous runs have already written to.
  const handle = `jean-baptiste-moreau-${Math.random().toString(36).slice(2, 6)}`;
  const tag = uniqueHandle("advice");
  expect(
    handle.length,
    `the fixture handle "${handle}" is ${handle.length} characters — under about 25 the row fits ` +
      "and this test passes without looking at anything",
  ).toBeGreaterThanOrEqual(25);

  await postClaim({ seller: handle, tag, amountMinor: 4200 });
  // A team's row has one more word in it ("Team" before the handle), so it is the one that wraps.
  const team = `jean-baptiste-moreau-${Math.random().toString(36).slice(2, 6)}`;
  await putProfile(team, { display_name: "Moreau Crew", kind: "team" });
  await postClaim({ seller: team, tag, amountMinor: 4300, market: "team" });

  // The feed carries the newest ten events in the whole marketplace and the rest of this suite is
  // seeding claims in parallel, so "my claim is on the page" is a race to win rather than assume.
  // Reload until it is there; failing here says the fixture never landed, which is a different
  // and much less confusing failure than an assertion that quietly measured somebody else's rows.
  await expect
    .poll(
      async () => {
        await page.goto("/");
        const feed = page.locator(".activity-item .handle");
        return Math.min(
          await feed.filter({ hasText: handle }).count(),
          await feed.filter({ hasText: team }).count(),
        );
      },
      {
        timeout: 20_000,
        message: `the seeded claims by ${handle} and ${team} never reached the feed`,
      },
    )
    .toBeGreaterThan(0);

  await page.locator(".activity").scrollIntoViewIfNeeded();
  const rows = await page.evaluate(() =>
    [...document.querySelectorAll(".activity-item")].map((row) => {
      const handleCell = row.querySelector(".handle");
      return {
        handle: handleCell?.textContent ?? "(no handle cell)",
        clientHeight: row.clientHeight,
        scrollHeight: row.scrollHeight,
        clientWidth: row.clientWidth,
        scrollWidth: row.scrollWidth,
        handleClientWidth: handleCell ? handleCell.clientWidth : -1,
        handleScrollWidth: handleCell ? handleCell.scrollWidth : -1,
      };
    }),
  );
  // The controls, and they are not ceremony: both of the assertions below are satisfied by an
  // empty list, and one of them by a feed of short handles that never shows the case under test.
  const table = rows
    .map(
      (row) =>
        `    ${row.clientHeight}/${row.scrollHeight}h ${row.clientWidth}/${row.scrollWidth}w  ` +
        `"${row.handle}"`,
    )
    .join("\n");
  expect(
    rows.length,
    "the feed rendered no rows at all, so every assertion below is vacuous",
  ).toBeGreaterThan(0);
  expect(
    rows.map((row) => row.handle),
    `the seeded ${handle.length}-character handle is not among the rows measured:\n${table}`,
  ).toContain(handle);

  for (const row of rows) {
    expect(
      row.scrollHeight,
      `"${row.handle}" is taller than the row that draws it — content escapes the row's own ` +
        `overflow box and collides with the rows below.\n  every row (client/scroll):\n${table}`,
    ).toBeLessThanOrEqual(row.clientHeight + 1);
    expect(
      row.scrollWidth,
      `"${row.handle}" is wider than the row that draws it.\n  every row:\n${table}`,
    ).toBeLessThanOrEqual(row.clientWidth + 1);
  }

  // The standing rule, as a measurement rather than a comment: the handle is the FACT and
  // does not truncate, so the sentence beside it is what gives way. A "fix" that bought the row's
  // height by ellipsising the name would satisfy every assertion above and fail here.
  //
  // Scoped to the row this test seeded, on purpose. Room for the handle is a CAPACITY, not a
  // promise about every string the namespace admits — thirty `m`s measure 369px against the
  // 294px a 360px viewport gives the cell, and would legitimately ellipsise. Asserting on rows
  // whose handles some other spec chose would be asserting on a fixture this test does not own,
  // and it would fail for a reason that has nothing to do with the layout under test.
  const seeded = rows.find((row) => row.handle === handle);
  expect(
    seeded,
    `the seeded row vanished between two reads of the page:
${table}`,
  ).toBeDefined();
  expect(
    seeded?.handleScrollWidth,
    `"${handle}" is truncated: the handle cell is ${seeded?.handleClientWidth}px wide and the ` +
      `name needs ${seeded?.handleScrollWidth}px. The handle is the fact — the sentence gives way first.`,
  ).toBeLessThanOrEqual((seeded?.handleClientWidth ?? 0) + 1);
});

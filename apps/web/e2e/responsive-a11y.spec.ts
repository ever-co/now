// SPDX-License-Identifier: Apache-2.0
/**
 * The responsive and accessibility gate: every route, five widths, both themes.
 *
 * # Why this exists as a SWEEP rather than as more per-page specs
 *
 * Three layout defects were found by measuring every public route and every
 * dashboard view at 1440, 1280, 1024, 768 and 390 against a real stack. All three had survived
 * every existing spec, and they had survived for one reason: the suite measured the SHELL on a
 * phone (`phone-layout.spec.ts`, ten public paths at 390) and measured everything else only at
 * Playwright's desktop default. Nothing in the product was ever asked a geometric question at
 * 1024, at 768, or on the dashboard at any width at all — and the dashboard is where two of the
 * three lived.
 *
 * The other thing all three shared is the shape to keep looking for: each was a rule keyed on the
 * WIDTH OF THE WINDOW governing content drawn in a much narrower box. `/dashboard`'s canvas is
 * 648 px inside a 1440 px viewport, because the sidebar and Ever SI are spent before
 * the panel gets any width. A `@media (max-width: 40em)` rule cannot fire there however cramped
 * the panel is, so a phone fix written as a media query leaves the desktop's narrow canvas exactly
 * as broken as it found it. `.canvas` declares `container-type: inline-size` for precisely this
 * reason and two route sheets already band off it.
 *
 * # What these tests measure, and what makes them able to fail
 *
 * Geometry, never appearance: `documentElement.scrollWidth` against `clientWidth`, an element's
 * painted rectangle against its container's, `scrollWidth` against `clientWidth` on a box that
 * does not scroll. A screenshot diff would catch these and would also catch every deliberate
 * change anybody makes for the next year, so it would be switched off within a month.
 *
 * Every test states a CONTROL before it measures: the page rendered, the row carries the seeded
 * fixture, the figure is the wide one. Without those, a page that failed to render passes all of
 * them — an empty document scrolls nowhere, and a missing element overflows nothing.
 */

import AxeBuilder from "@axe-core/playwright";
import { expect, type Page, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import { API, postClaim, putListing, sellerSession, sessionBid, uniqueHandle } from "./helpers";

/**
 * The seven widths, and none of them is decoration.
 *
 * 1440 and 1280 are the desktop sizes where the dashboard's canvas is 648 px — the band the figure
 * tiles collided in. 1024 is the `min-width: 64em` boundary itself, where the shell still has its
 * sidebar column and the canvas is at its narrowest (432 px measured). 768 is the tablet width
 * just below it, where the sidebar becomes a drawer and the canvas becomes the whole viewport.
 * 390 is the phone.
 *
 * # 640 and 320 are ZOOM, not two more devices (spec 017 CHK063)
 *
 * A browser's zoom control does not scale pixels: it changes how many CSS pixels the viewport is,
 * which is why WCAG 1.4.10 is written in CSS pixels and not in percentages. So a CSS viewport of
 * **640** is exactly what a reader gets when they zoom the 1280 desktop above to **200%**, and
 * **320** is that same desktop at **400%** — the width 1.4.10 names outright. Halving the viewport
 * is not an approximation of zoom; it is the same measurement the browser is making.
 *
 * That is why they are entries in this list rather than a separate test with its own mechanism. A
 * zoom test that scrolled sideways would be the identical defect the five widths above already
 * refuse, discovered a second way, and it should read the same in the report: "no route scrolls
 * sideways at 320px" is the reflow failure, named at the width the guideline names.
 *
 * 320 is the floor and not a suggestion: below it 1.4.10 stops asking, and above it every phone in
 * the fixture list is already covered by 390.
 *
 * Spec 016 FR-068 states the same floor for the public half of the site: *"Every owned route
 * MUST be usable at 320 CSS pixels and 400% zoom with no hidden disclosure, inaccessible
 * horizontal overflow, or pointer-only action."* So the width answers two specs at once, and a
 * route that scrolls sideways here fails a conformance claim rather than a preference.
 */
const WIDTHS = [1440, 1280, 1024, 768, 640, 390, 320] as const;

/** Every public page class the site serves, including the two error-shaped ones. */
const PUBLIC_ROUTES = [
  "/",
  "/today",
  "/search?q=design",
  "/hire",
  "/tags",
  "/daily",
  "/stats",
  "/about",
  "/docs",
  "/docs/how-it-works",
  "/docs/api",
  "/docs/mcp",
  "/sell",
  "/sell/tags",
  "/pricing",
  "/manifesto",
  "/start",
  "/start?as=seller",
  "/tos",
  "/aup",
  "/refunds",
  "/privacy",
  "/cookies",
  "/dpa",
  "/subprocessors",
  "/security",
  "/login",
  // The unclaimed-tag page and the 404 are page classes of their own, and both render chrome.
  "/tag/e2e-rwa-nobody-here",
  "/no-such-page-at-this-address",
] as const;

/**
 * Every dashboard view, by URL.
 *
 * One panel is on screen at a time, so `/dashboard` alone measures the overview and nothing else —
 * which is how a form that pushed the page 21 px sideways went unmeasured on a route the suite
 * already visited.
 */
const DASH_ROUTES = [
  "/dashboard",
  "/dashboard?view=sell",
  "/dashboard?view=tags",
  "/dashboard?view=profile",
  "/dashboard?view=sales",
  "/dashboard?view=wallet",
  "/dashboard?view=purchases",
  "/dashboard?view=bids",
  // The developers panel — the API-key desk and the webhook desk beside it. It is the dashboard
  // view made almost wholly of FORMS: two text inputs, four money fields and two submit buttons,
  // on the narrowest screen the product supports, checked for overflow and for a label an
  // assistive reader can find.
  "/dashboard?view=developers",
  "/dashboard?view=claim",
  "/dashboard/settings",
  "/dashboard/payouts",
  "/dashboard/preferences",
  "/dashboard/workspace",
  "/dashboard/trial",
  "/pay/trial",
] as const;

/**
 * The seeded seller's published name, and its length is load-bearing.
 *
 * A six-character name fits any row, so a row built on one proves nothing about the row a
 * marketplace renders. Thirty characters is an ordinary compound name, well inside what the
 * profile accepts, and the length at which the tag board's seller line stopped fitting.
 */
const DISPLAY_NAME = "Jean-Baptiste Moreau-Delacroix";
/** $7,500.00 — the figure measured painting over the tile beside it at 1440 and 1280. */
const CLAIM_MINOR = 750_000;

type Seller = { handle: string; tag: string; token: string };

/**
 * A seller with a real corpus behind them: a claimed handle, a published listing, a profile with a
 * long name and three links, and a rank claim big enough to render a wide money figure.
 *
 * Every spec seeds its own, under a timestamped handle, which is what makes this file rerunnable
 * against a database previous runs have already written to.
 */
async function seedSeller(label: string): Promise<Seller> {
  const handle = uniqueHandle(label);
  const token = await sellerSession(handle);
  await putListing(handle, { blockMinutes: 60, floorMinor: 12_500 }, token);
  const saved = await fetch(`${API}/v1/my/profile`, {
    method: "PUT",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({
      display_name: DISPLAY_NAME,
      bio: "I rebuild payment rails other people are frightened of, and afterwards I write down what I did in words a lawyer can read.",
      kind: "human",
      links: [
        { kind: "github", url: "https://github.com/jean-baptiste-moreau-delacroix", label: null },
        {
          kind: "website",
          url: "https://jean-baptiste-moreau.example.com/consulting",
          label: null,
        },
        { kind: "x", url: "https://x.com/jbmoreaudelacroix", label: null },
      ],
    }),
  });
  expect(saved.ok, `saving the profile answered ${saved.status}`).toBe(true);
  const tag = uniqueHandle("rwa-board");
  await postClaim({ seller: handle, tag, amountMinor: CLAIM_MINOR });

  // A SALE and a PURCHASE, and they are not decoration — they are what makes the figure tiles
  // narrow enough for the defect they are about to be measured for to exist at all.
  //
  // `statTiles` is conditional: "Time sold" appears only once something has been sold, "Time
  // bought" only once something has been bought. A seller with a claim and nothing else gets TWO
  // tiles, and `repeat(auto-fit, …)` collapses the tracks it has no items for — so two tiles are
  // 269 px wide and every figure fits comfortably inside one. A fixture that stops there passes the
  // tile test against a broken stylesheet: a green that measures a case the product does not have.
  //
  // Four tiles is what a seller who has sold one hour and bought one has, which is the state the
  // defect shows in — three columns of 175 px on a 648 px canvas.
  const counterparty = uniqueHandle("rwa-cp");
  const counterpartyToken = await sellerSession(counterparty);
  await putListing(counterparty, { blockMinutes: 60, floorMinor: 6_000 }, counterpartyToken);
  await sessionBid(token, counterparty, {
    amountMinor: 6_000,
    idempotencyKey: uniqueHandle("rwa-buy"),
  });
  await sessionBid(counterpartyToken, handle, {
    amountMinor: 12_500,
    idempotencyKey: uniqueHandle("rwa-sell"),
  });
  return { handle, tag, token };
}

/** Puts the seeded seller's session in the browser, so the dashboard renders theirs. */
async function signIn(page: Page, token: string): Promise<void> {
  await page.context().addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);
}

/** Pins the theme before the first paint, the way the inlined pre-paint script reads it. */
async function useTheme(page: Page, theme: "dark" | "light"): Promise<void> {
  await page.addInitScript(
    ([key, value]) => {
      try {
        localStorage.setItem(key, value);
      } catch {
        /* a browser that refuses storage still gets the ground state, which is dark */
      }
    },
    ["ever-theme", theme] as const,
  );
}

/**
 * The one geometric fact a page may never break, plus the element to blame when it does.
 *
 * `position: fixed` boxes are excluded because a fixed overlay does not extend the scrollable
 * area, and boxes that start at or past the right edge are excluded because an off-canvas drawer
 * parked outside the viewport is how the drawer is supposed to wait.
 */
async function documentGeometry(page: Page) {
  return page.evaluate(() => {
    const viewport = document.documentElement.clientWidth;
    let widest = { el: "(nothing)", right: 0, text: "" };
    for (const el of document.querySelectorAll("body *")) {
      const style = getComputedStyle(el);
      if (style.display === "none" || style.visibility === "hidden") continue;
      if (style.position === "fixed") continue;
      const box = el.getBoundingClientRect();
      if (box.width === 0 && box.height === 0) continue;
      if (box.left >= viewport) continue;
      if (box.right > widest.right) {
        const classes =
          typeof el.className === "string" && el.className
            ? `.${el.className.trim().split(/\s+/).slice(0, 2).join(".")}`
            : "";
        widest = {
          el: `${el.tagName.toLowerCase()}${el.id ? `#${el.id}` : ""}${classes}`,
          right: Math.round(box.right),
          text: (el.textContent ?? "").replace(/\s+/g, " ").trim().slice(0, 60),
        };
      }
    }
    return { viewport, scrollWidth: document.documentElement.scrollWidth, widest };
  });
}

/**
 * No route scrolls sideways, at any of the five widths.
 *
 * One test per width, so a failure names the width in its own title and so the five run in
 * parallel; the routes inside one width share a page, because thirty-six navigations at ~200 ms is
 * the whole cost of this file and a fresh context per route would multiply it by five.
 *
 * THE CONTROL IS THE `<h1>`. `scrollWidth === clientWidth` is true of a document that rendered
 * nothing at all, so a route that answered 500 or shipped an empty shell would pass silently —
 * the exact failure this file exists to refuse. Asserting a visible heading first makes every
 * measurement below a measurement of a page that is really there.
 */
/**
 * Routes not yet held at 320 — the list is empty, and that is asserted rather than assumed.
 *
 * It existed for exactly one entry. `/docs/api` overflowed by **4 px** at 320 CSS pixels
 * (`scrollWidth 324 against a 320px viewport`, `div#app` the widest painted box) — invisible on
 * Windows, reproducible on an ubuntu runner, a font-metric difference between
 * the two. It is not excluded: `overflow-wrap: anywhere` on `.page-prose` fixes it at
 * the source. `anywhere` rather than `break-word` deliberately —
 * only `anywhere` lets the container's min-content width shrink, so the paragraph describing
 * `GET /out/{id}` stops demanding 304 px inside a 288 px box instead of merely spilling more
 * politely.
 *
 * The machinery stays, empty, because a list asserted empty is worth more than no list: the next
 * person to meet a 320 px overflow has an obvious place to record it, and putting a route there
 * turns the pin below red in a commit somebody reads — rather than a string appearing in an array
 * nothing watches, or the width being dropped altogether.
 */
const NOT_YET_AT_320: readonly string[] = [];

/**
 * Nothing is excepted from the 320 px sweep.
 *
 * The count assertion inside each sweep proves the skip fires only at 320; this one proves the skip
 * covers nothing at all. Together they are what keeps an exception from becoming a habit.
 */
test("no route is excepted from the 320px sweep", () => {
  expect(NOT_YET_AT_320).toEqual([]);
});

for (const width of WIDTHS) {
  test(`no route scrolls sideways at ${width}px`, async ({ page }) => {
    // Declared slow, with the numbers. This sweep navigates 37 routes, and its duration follows the
    // runner, not the code. On in-cluster CI runs these seven tests took 8.5-12.3 s at a runner
    // load of 9-17, 17-25 s at a load of 22-30, and on a busier runner every one of them was killed
    // at Playwright's 30 s default (33-40 s with teardown) — while the same code passed on other runs. A timeout
    // there is a verdict on the runner, not a route that scrolls sideways.
    //
    // `test.slow()` triples the budget to 90 s: three times the 30 s at which the loaded runs died
    // and about seven times the quiet run. Splitting per route is the other fix and costs more than
    // it saves for the reason the axe scans give — each of 37 tests would seed and sign in again.
    test.slow();
    const seller = await seedSeller("rwa-x");
    await signIn(page, seller.token);
    await page.setViewportSize({ width, height: width <= 430 ? 844 : 900 });

    const sideways: string[] = [];
    let measured = 0;
    const routes = [...PUBLIC_ROUTES, `/@${seller.handle}`, `/tag/${seller.tag}`, ...DASH_ROUTES];
    for (const route of routes) {
      if (width === 320 && NOT_YET_AT_320.includes(route)) continue;
      measured += 1;
      const response = await page.goto(route, { waitUntil: "load" });
      expect(response?.status() ?? 0, `${route} did not answer`).toBeLessThan(500);
      await expect(
        page.locator("h1").first(),
        `${route} rendered no h1 at ${width}px — every measurement after this would be vacuous`,
      ).toBeVisible();
      const geometry = await documentGeometry(page);
      if (geometry.scrollWidth > geometry.viewport) {
        sideways.push(
          `${route}: scrollWidth ${geometry.scrollWidth} against a ${geometry.viewport}px ` +
            `viewport (+${geometry.scrollWidth - geometry.viewport}px); widest painted box is ` +
            `${geometry.widest.el} ending at x${geometry.widest.right} "${geometry.widest.text}"`,
        );
      }
    }
    // The exclusion list is measured, not trusted. At 320 the sweep must have skipped exactly the
    // routes named — no more — and at every other width it must have skipped none, or an exception
    // written for one width would quietly widen to all of them.
    const expected =
      routes.length - (width === 320 ? routes.filter((r) => NOT_YET_AT_320.includes(r)).length : 0);
    expect(measured, `the sweep at ${width}px measured ${measured} of ${routes.length}`).toBe(
      expected,
    );
    expect(
      sideways,
      `these routes scroll sideways at ${width}px, which drags the shell and the header's own ` +
        "controls off screen with them",
    ).toEqual([]);
  });
}

/**
 * The light theme does not change the geometry — measured rather than assumed.
 *
 * Light is a palette swap on `:root[data-theme="light"]` and nothing in it touches a box, so
 * running all five widths twice would double this file's cost to re-measure a constant. 390 is
 * where a change would matter most if one ever crept in, because it is the width with the least
 * slack, so that is the width this holds.
 */
test("the light theme scrolls sideways nowhere at 390px either", async ({ page }) => {
  // The 390px sweep above, once more in light: 36 navigations and the same load-bound duration
  // (about 9 s on a fast machine, over 20 s on a loaded runner, past 30 s on a slow one), so the
  // same budget for the same reason.
  test.slow();
  const seller = await seedSeller("rwa-lt");
  await signIn(page, seller.token);
  await useTheme(page, "light");
  await page.setViewportSize({ width: 390, height: 844 });

  const sideways: string[] = [];
  for (const route of [...PUBLIC_ROUTES, `/@${seller.handle}`, ...DASH_ROUTES]) {
    await page.goto(route, { waitUntil: "load" });
    // The control for the theme itself: a light-theme test that silently ran in dark would pass
    // for the wrong reason and never say so.
    await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
    await expect(page.locator("h1").first(), `${route} rendered no h1`).toBeVisible();
    const geometry = await documentGeometry(page);
    if (geometry.scrollWidth > geometry.viewport) {
      sideways.push(
        `${route}: +${geometry.scrollWidth - geometry.viewport}px, widest is ${geometry.widest.el}`,
      );
    }
  }
  expect(sideways).toEqual([]);
});

/**
 * A figure never paints over the tile beside it.
 *
 * `.stat-value` is `--text-2xl` serif with `overflow: visible`, so a figure wider than its tile
 * does not ellipsise and does not wrap — it draws on top of its neighbour. That is invisible to a
 * document-level overflow check, because the tile's own box is the right size; only the painted
 * text escapes.
 *
 * Held at 1440 and 1280 because that is where the dashboard's canvas is 648 px and auto-fit packed
 * three tiles into it. The seeded $7,500.00 claim is the fixture that makes the question real, and
 * its presence is asserted before anything is measured — a dashboard with only `1h` and `3` on it
 * satisfies this test without ever showing the case it is about.
 */
for (const width of [1440, 1280] as const) {
  test(`no figure escapes its tile on the dashboard at ${width}px`, async ({ page }) => {
    const seller = await seedSeller("rwa-fig");
    await signIn(page, seller.token);
    await page.setViewportSize({ width, height: 900 });
    await page.goto("/dashboard");
    // The overview panel, not the attention strip: the strip renders only for an account that has
    // something outstanding, and this fixture deliberately has a listing and a saved profile — so
    // it is a control that reports "the dashboard did not render" for a dashboard that did.
    await expect(page.locator("#dash-overview")).toBeVisible();

    const tiles = await page.evaluate(() =>
      [...document.querySelectorAll(".stat-tile")].map((tile) => {
        const value = tile.querySelector(".stat-value");
        const tileBox = tile.getBoundingClientRect();
        const style = getComputedStyle(tile);
        return {
          text: (value?.textContent ?? "").trim(),
          // The tile's CONTENT edge, not its border edge: a figure that fills the padding is
          // already touching the tile beside it.
          contentRight: tileBox.right - Number.parseFloat(style.paddingRight || "0"),
          valueRight: value ? value.getBoundingClientRect().left + value.scrollWidth : 0,
          valueClient: value ? value.clientWidth : 0,
          valueScroll: value ? value.scrollWidth : 0,
        };
      }),
    );

    // Three controls, and the third is the easiest to miss.
    //
    // An empty dashboard passes without the first. A dashboard of narrow figures passes without
    // the second. And a dashboard of TWO tiles passes without the third, for a reason nothing on
    // screen would show you: `repeat(auto-fit, …)` collapses the tracks it has no items for, so
    // two tiles are 269px wide and no figure can overflow one. A fixture that seeds a claim and
    // nothing else produces exactly two tiles, and passes against a broken stylesheet — measuring a
    // case the product does not have.
    const table = tiles
      .map((t) => `    "${t.text}" ${t.valueClient}/${t.valueScroll}px`)
      .join("\n");
    expect(tiles.length, "the dashboard rendered no figure tiles at all").toBeGreaterThan(0);
    expect(
      tiles.map((t) => t.text),
      `the seeded $7,500.00 claim is not among the figures measured, so the wide case this test ` +
        `exists for was never on the page:\n${table}`,
    ).toContain("$7,500.00");
    expect(
      tiles.length,
      `only ${tiles.length} figure tiles rendered. auto-fit collapses the tracks it has no items ` +
        `for, so below three the tiles are wide enough that nothing can overflow one and this ` +
        `test is green about a layout the product never shows:\n${table}`,
    ).toBeGreaterThanOrEqual(3);

    for (const tile of tiles) {
      expect(
        Math.round(tile.valueRight),
        `"${tile.text}" is drawn ${Math.round(tile.valueRight - tile.contentRight)}px past its ` +
          `own tile's content edge — with \`overflow: visible\` that paints over the tile beside ` +
          `it rather than ellipsising.\n  every tile (client/scroll):\n${table}`,
      ).toBeLessThanOrEqual(Math.round(tile.contentRight) + 1);
    }
  });
}

/**
 * The tag board's seller line says all of what it says, on a phone — and every row keeps the one
 * height the live patcher depends on.
 *
 * A seller line that is one `overflow: hidden` flex line, moved under the figures by the
 * narrow-canvas band without widening, loses most of itself at 390 on this fixture: the name shows
 * 114 px of the 219 it needs, `ranked …` 38 of 73, `claimed …` 56 of 107, and the three link chips
 * are clipped flat at 79 px of 151 — with `text-overflow: clip` on the list, so the third chip is
 * not drawn and nothing says so. Two of those labels are dates, and a truncated date is not a
 * shorter date.
 *
 * The shared row (`board/rows.tsx`) keeps the same facts in three different places, so each is
 * held where it lives:
 *
 *  - the NAME and the badges beside it are `.seller-line`, which the narrow band stretches across
 *    both figure columns. The demoted `.row-handle` is built to give way first, so it is the one
 *    part of the line allowed to shrink; the name and every badge must be whole and inside it;
 *  - the two DATES are in the rank's tooltip now (`.tip-claimed`, `.tip-since`), which wraps inside
 *    a bounded width rather than cutting. It must still land inside its row: the row clips
 *    sideways (`overflow-x: clip` in `board/rows.css`), so a tip that ran past it would lose the
 *    very date it opened to show;
 *  - the LINKS are `.seller-links`, now deliberately a list that scrolls sideways. A chip past its
 *    edge is one swipe or one Tab away, which the clipped list's third chip was not — so what is
 *    held is that the list either fits or IS a scroller, and that its pills keep their borders.
 *
 * The height is held too, and deliberately: the row's height is FIXED because the live patcher
 * reorders these rows, and it can only do that without moving anything if every row reserves the
 * same space. A fix that let the line grow would have traded this defect for a jumping board. The
 * narrow layout's figure is 7.5rem (`board/rows.css`), and a second row whose seller wrote nothing
 * sits under the full one, because with a single row "every row is one height" is true of any
 * board at all.
 */
test("the tag board's seller line is whole at 390px, and its row height stays fixed", async ({
  page,
}) => {
  const seller = await seedSeller("rwa-row");
  // The height's control: no name, no bio, no links — the normal state of most sellers. Whatever
  // the full row reserves, this one has to reserve as well.
  const bare = uniqueHandle("rwa-bare");
  await putListing(bare);
  await postClaim({ seller: bare, tag: seller.tag, amountMinor: 1_000 });

  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(`/tag/${seller.tag}`);
  const board = page.locator('.board-list[data-live-market="human"]');
  await expect(board).toBeVisible();
  // The dates are measured OPEN, the way a keyboard reader opens them: the rank badge takes focus
  // and its tooltip shows on focus.
  await board.locator(`.board-row[data-handle="${seller.handle}"] .rank-badge`).focus();

  const measured = await page.evaluate((handle) => {
    const list = document.querySelector('.board-list[data-live-market="human"]');
    const row = list?.querySelector(`.board-row[data-handle="${handle}"]`);
    const measure = (el: Element | null | undefined) => {
      if (!el) return null;
      const box = el.getBoundingClientRect();
      return {
        text: (el.textContent ?? "").replace(/\s+/g, " ").trim(),
        left: box.left,
        right: box.right,
        top: box.top,
        bottom: box.bottom,
        height: box.height,
        client: el.clientWidth,
        scroll: el.scrollWidth,
        clientHeight: el.clientHeight,
        scrollHeight: el.scrollHeight,
      };
    };
    const line = row?.querySelector(".seller-line");
    const links = row?.querySelector(".seller-links");
    const tip = row?.querySelector(".rank-tip");
    return {
      rem: Number.parseFloat(getComputedStyle(document.documentElement).fontSize),
      viewport: document.documentElement.clientWidth,
      rows: [...(list?.querySelectorAll(".board-row") ?? [])].map((each) => ({
        handle: each.getAttribute("data-handle"),
        box: measure(each),
        // Every in-flow part of the row, each of which must sit inside the height it reserves.
        parts: [
          ".rank-badge",
          ".seller-line",
          ".seller-meta",
          ".seller-bio",
          ".sold",
          ".earned",
        ].map((selector) => ({ selector, box: measure(each.querySelector(selector)) })),
      })),
      row: measure(row),
      line: measure(line),
      lineParts: [...(line?.children ?? [])].map((part) => ({
        what: part.className || part.tagName.toLowerCase(),
        box: measure(part),
      })),
      name: measure(line?.querySelector(".handle")),
      rowHandle: measure(line?.querySelector(".row-handle")),
      sold: measure(row?.querySelector(".sold")),
      meta: measure(row?.querySelector(".seller-meta")),
      links: measure(links),
      linksOverflowX: links ? getComputedStyle(links).overflowX : null,
      linkChips: row?.querySelectorAll(".seller-links a").length ?? 0,
      tip: measure(tip),
      moments: [...(tip?.querySelectorAll(".tip-claimed time, .tip-since time") ?? [])].map(
        (moment) => ({ what: moment.parentElement?.className ?? "", box: measure(moment) }),
      ),
    };
  }, seller.handle);

  /** One box's extent on one axis, `[from, to]` in viewport pixels. */
  type Extent = readonly [number, number];
  /** `inner` lies within `outer`, to the pixel. */
  const within = (message: string, [from, to]: Extent, [start, end]: Extent) => {
    expect(from, message).toBeGreaterThanOrEqual(start - 1);
    expect(to, message).toBeLessThanOrEqual(end + 1);
  };
  const across = (box: { left: number; right: number } | null | undefined): Extent => [
    box?.left ?? 0,
    box?.right ?? 0,
  ];
  const down = (box: { top: number; bottom: number } | null | undefined): Extent => [
    box?.top ?? 0,
    box?.bottom ?? 0,
  ];
  const span = ([from, to]: Extent) => `${Math.round(from)}–${Math.round(to)}px`;

  // Controls first: both rows are there, the full one carries the long name with its handle
  // demoted beside it, all three links, and both of the board's moments in its tooltip.
  expect(
    measured.rows.map((each) => each.handle).sort(),
    "the tag board did not render the two seeded rows",
  ).toEqual([seller.handle, bare].sort());
  expect(measured.name?.text, "the seeded display name is not on the row").toBe(DISPLAY_NAME);
  expect(
    DISPLAY_NAME.length,
    "under about 25 characters the line fits and this test passes without looking at anything",
  ).toBeGreaterThanOrEqual(25);
  expect(measured.rowHandle?.text, "the demoted handle is not beside the name").toBe(seller.handle);
  expect(measured.linkChips, "the row carries fewer than the three seeded links").toBe(3);
  expect(
    measured.moments.map((moment) => moment.what),
    "the rank's tooltip does not carry both moments — claimed, then ranked since",
  ).toEqual(["tip-claimed", "tip-since"]);
  // And the layout under test is the narrow one: the figures sit UNDER the name's line. Beside it,
  // the canvas query did not fire and every number below would be measuring the wide grid.
  expect(
    measured.sold?.top ?? 0,
    "the figures sit beside the name, not under it — the narrow band is not in force at 390px",
  ).toBeGreaterThanOrEqual((measured.line?.bottom ?? Number.POSITIVE_INFINITY) - 1);

  // The name, whole. The row lets the demoted handle give way first and the name only after it, so
  // a name cut here means the line has no room left for an ordinary name on a phone.
  expect(
    measured.name?.scroll ?? 0,
    `the seller's name is cut: "${measured.name?.text}" needs ${measured.name?.scroll}px and has ` +
      `${measured.name?.client}px of a ${measured.line?.client}px line it shares with ` +
      measured.lineParts
        .map(
          (part) => `${part.what} ${Math.round((part.box?.right ?? 0) - (part.box?.left ?? 0))}px`,
        )
        .join(", "),
  ).toBeLessThanOrEqual((measured.name?.client ?? 0) + 1);
  // Nothing on the line is pushed past it: the row clips sideways, so a badge that overflowed the
  // line would be cut flat with nothing to say so.
  for (const part of measured.lineParts) {
    within(
      `${part.what} (${span(across(part.box))}) runs outside the seller line ` +
        `(${span(across(measured.line))})`,
      across(part.box),
      across(measured.line),
    );
  }
  expect(
    measured.line?.scroll ?? 0,
    `the seller line overflows sideways: ${measured.line?.scroll}px of content in ` +
      `${measured.line?.client}px`,
  ).toBeLessThanOrEqual((measured.line?.client ?? 0) + 1);
  expect(
    measured.line?.scrollHeight ?? 0,
    `the seller line overflows its height: ${measured.line?.scrollHeight}px of content in ` +
      `${measured.line?.clientHeight}px`,
  ).toBeLessThanOrEqual((measured.line?.clientHeight ?? 0) + 1);

  // The links: they fit, or the list scrolls — never clipped flat with no way to reach the rest.
  const linksFit = (measured.links?.scroll ?? 0) <= (measured.links?.client ?? 0) + 1;
  expect(
    linksFit || measured.linksOverflowX === "auto" || measured.linksOverflowX === "scroll",
    `the link list needs ${measured.links?.scroll}px, has ${measured.links?.client}px, and does ` +
      `not scroll (overflow-x: ${measured.linksOverflowX}) — the chips past its edge are unreachable`,
  ).toBe(true);
  within(
    `the link list (${span(across(measured.links))}) runs outside its line ` +
      `(${span(across(measured.meta))}), where the row's sideways clip cuts it`,
    across(measured.links),
    across(measured.meta),
  );
  expect(
    measured.links?.scrollHeight ?? 0,
    `the link pills are cut through: ${measured.links?.scrollHeight}px of pill in a ` +
      `${measured.links?.clientHeight}px list — a scroller clips both ways, and the pills lose ` +
      "their bottom border to it",
  ).toBeLessThanOrEqual((measured.links?.clientHeight ?? 0) + 1);

  // The dates, in the open tooltip: it wraps inside itself, and lands inside its row and the screen.
  const [rowLeft, rowRight] = across(measured.row);
  within(
    `the rank's tooltip (${span(across(measured.tip))}) runs outside its row ` +
      `(${span([rowLeft, rowRight])}) or the ${measured.viewport}px screen, and the row clips ` +
      "sideways — the dates in it would be cut",
    across(measured.tip),
    [Math.max(0, rowLeft), Math.min(measured.viewport, rowRight)],
  );
  expect(
    measured.tip?.scroll ?? 0,
    `the tooltip's text overflows it: ${measured.tip?.scroll}px in ${measured.tip?.client}px — ` +
      `"${measured.tip?.text}"`,
  ).toBeLessThanOrEqual((measured.tip?.client ?? 0) + 1);
  for (const moment of measured.moments) {
    within(
      `"${moment.box?.text}" (${moment.what}) is drawn outside its own tooltip. A truncated date ` +
        "is not a shorter date.",
      across(moment.box),
      across(measured.tip),
    );
  }

  // The constraint the whole row is built around: every row reserves the same space, or the live
  // patcher cannot reorder them without moving the page under the reader…
  const heights = measured.rows.map((each) => Math.round(each.box?.height ?? 0));
  expect(
    new Set(heights).size,
    `the board's rows are not all the same height: ${heights.join(", ")}`,
  ).toBe(1);
  // …and that space is the narrow layout's own fixed figure, with every line of the row inside
  // it. A box that held its height while its bio spilled out would shift nothing and still paint
  // over the row beneath it.
  const reserved = Math.round(7.5 * measured.rem);
  for (const each of measured.rows) {
    expect(
      Math.round(each.box?.height ?? 0),
      `${each.handle}'s row is not the narrow layout's fixed 7.5rem (${reserved}px)`,
    ).toBe(reserved);
    for (const part of each.parts) {
      expect(part.box, `${each.handle}'s row has no ${part.selector}`).not.toBeNull();
      within(
        `${each.handle}'s ${part.selector} (${span(down(part.box))}) spills out of its row ` +
          `(${span(down(each.box))})`,
        down(part.box),
        down(each.box),
      );
    }
  }
});

/**
 * A field's hint sits UNDER the control it explains, not beside it.
 *
 * `.field` is a `display: flex` row that does not wrap, so a `<small>` inside one was a flex item
 * on the input's own line — its `display: block` and `margin-top` applied to nothing. At 1440 the
 * input ended at x936 and the hint began at x936; at 390 the same row was 370 px wide inside a
 * 308 px form and pushed the whole document 21 px sideways.
 *
 * Both facts are held, at both widths, because they are one bug with two symptoms and either can
 * come back without the other. The width test above would catch the 390 half; nothing but this
 * would catch the hint quietly going back beside the input on a desktop.
 */
for (const width of [1440, 390] as const) {
  test(`the listing form's hints sit under their inputs at ${width}px`, async ({ page }) => {
    const seller = await seedSeller("rwa-hint");
    await signIn(page, seller.token);
    await page.setViewportSize({ width, height: width <= 430 ? 844 : 900 });
    await page.goto("/dashboard?view=sell");
    await expect(page.locator("#dash-sell")).toBeVisible();

    const hints = await page.evaluate(() =>
      [...document.querySelectorAll("#dash-sell .field-hint")].map((hint) => {
        const field = hint.closest(".field");
        const control = field?.querySelector("input, select, textarea");
        return {
          text: (hint.textContent ?? "").replace(/\s+/g, " ").trim().slice(0, 44),
          hintTop: hint.getBoundingClientRect().top,
          controlBottom: control ? control.getBoundingClientRect().bottom : null,
          inAField: !!field,
        };
      }),
    );

    // The control: this panel really renders hints inside fields. A markup change that moved them
    // out would leave nothing to measure, and an empty list satisfies every loop below.
    const inFields = hints.filter((h) => h.inAField && h.controlBottom !== null);
    expect(
      inFields.length,
      `#dash-sell rendered no \`.field-hint\` inside a \`.field\`, so this test measured nothing:\n` +
        `${JSON.stringify(hints)}`,
    ).toBeGreaterThan(0);

    for (const hint of inFields) {
      expect(
        Math.round(hint.hintTop),
        `"${hint.text}" is drawn BESIDE its control rather than under it — \`.field\` is a flex ` +
          "row, so a hint inside one is a flex item on the input's line unless the field wraps.",
      ).toBeGreaterThanOrEqual(Math.round(hint.controlBottom as number) - 1);
    }
  });
}

/**
 * The axe gate, at PHONE width.
 *
 * `a11y.spec.ts` scans every page class and has since D74 §2.18 — at Playwright's desktop default
 * and nowhere else. That leaves two classes of rule unchecked by construction. Target size (WCAG
 * 2.5.8, the rule `wcag22aa` added) is decided by the painted rectangle, and controls that are
 * comfortable on a desktop are the ones that shrink on a phone. And a breakpoint that swaps one
 * label for another — the header's "Get Started" for "Start", the board's columns for its two-line
 * layout — changes the accessible name of a control that the desktop scan already passed.
 *
 * So this is the same gate at 390, on the routes where a breakpoint actually swaps something, plus
 * the signed-in views the desktop scan reaches only at one width. `isMobile` is on: the phone
 * layout is a `hover: none` layout too, and `anchors.css` already bands off that.
 */
test.describe("axe at phone width", () => {
  test.use({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true });

  const TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];

  for (const route of [
    "/",
    "/hire",
    "/tags",
    "/stats",
    "/pricing",
    "/sell",
    "/docs/api",
    "/start",
  ] as const) {
    test(`${route} passes axe on a phone`, async ({ page }) => {
      await page.goto(route);
      await expect(page.locator("h1").first()).toBeVisible();
      const results = await new AxeBuilder({ page }).withTags(TAGS).analyze();
      expect(results.violations.map((v) => `${v.id}: ${v.help} (${v.nodes.length} nodes)`)).toEqual(
        [],
      );
    });
  }

  test("the tag board and the seller profile pass axe on a phone", async ({ page }) => {
    const seller = await seedSeller("rwa-axe");
    for (const route of [`/tag/${seller.tag}`, `/@${seller.handle}`]) {
      await page.goto(route);
      await expect(page.locator("h1").first()).toBeVisible();
      const results = await new AxeBuilder({ page }).withTags(TAGS).analyze();
      expect(
        results.violations.map((v) => `${route} — ${v.id}: ${v.help} (${v.nodes.length} nodes)`),
      ).toEqual([]);
    }
  });

  test("every dashboard view passes axe on a phone", async ({ page }) => {
    // Declared slow for the reason the 1440/1280/1024 scan below already is, and the arithmetic is
    // the same arithmetic: this is ELEVEN routes, each a navigation plus a full axe analysis, all
    // inside one test's budget. The sibling tests in this describe scan a single route each and
    // are nowhere near the 30 s default; this one and its 320px twin are the only two that pay for
    // the whole dashboard in one go.
    //
    // On the default budget this fails on `Test timeout of 30000ms exceeded` — a TIMEOUT, not a
    // violation: the scan is still working through the list when it runs out of clock, which is
    // the failure mode that looks like an accessibility regression and is not one.
    //
    // Measured rather than assumed: this test takes about 16 s on a fast machine, and so does its
    // 320px twin. That is the profile of the desktop scan — 15-17 s local, 29-33 s on CI's 2-vCPU
    // runner — so both phone scans sit right on the 30 s line.
    //
    // `test.slow()` triples it to 90 s, which is ~5.7x the measured local run rather than a number
    // picked to make a red go away. Splitting per route is the other fix and costs more than it
    // saves here for the reason the desktop scan gives — the fixture is a seeded seller plus a
    // sign-in, and eleven tests would each pay for it again.
    test.slow();
    const seller = await seedSeller("rwa-axed");
    await signIn(page, seller.token);
    const found: string[] = [];
    for (const route of DASH_ROUTES) {
      await page.goto(route);
      // The control, per view: this panel is in the DOM being scanned. Axe reports no violations
      // for markup that is not there, so a view that failed to render would "pass".
      await expect(page.locator("h1").first(), `${route} rendered no h1`).toBeVisible();
      const results = await new AxeBuilder({ page }).withTags(TAGS).analyze();
      for (const violation of results.violations) {
        found.push(`${route} — ${violation.id}: ${violation.help} (${violation.nodes.length})`);
      }
    }
    expect(found).toEqual([]);
  });
});

/**
 * The dashboard passes axe at the reflow floor — 320 CSS pixels (spec 017 CHK062/CHK063).
 *
 * # Why this is a second scan and not another route in the block above
 *
 * The 390 scan and this one are asking different questions, and the difference is why a reader who
 * zooms is not covered by a reader on a phone. At 390 the dashboard is a phone layout: the sidebar
 * is a drawer, the figure tiles stack, the header's controls collapse. At 320 it is that same
 * layout with **70 fewer pixels to do it in**, which is where a label wraps onto a control, a
 * touch target loses its padding, and a heading order that survived one reflow stops surviving the
 * next.
 *
 * 320 is where WCAG 1.4.10 sets its floor, and it is what the 1280 desktop becomes at 400% zoom —
 * see `WIDTHS`. So this is the accessibility half of the geometry those two entries measure: the
 * width test proves nothing is pushed off-screen, and this proves what remains on screen is still
 * operable.
 *
 * `isMobile` and `hasTouch` are on for the same reason the 390 block sets them: a 320 viewport
 * that reported a mouse would be scanning a hover layout no reader at this width will ever get.
 *
 * The per-view `h1` assertion is the control, exactly as above — axe reports no violations for
 * markup that is not there, so a view that failed to render would otherwise pass this silently.
 */
test.describe("axe at the 320px reflow floor", () => {
  test.use({ viewport: { width: 320, height: 844 }, isMobile: true, hasTouch: true });

  test("every dashboard view passes axe at 320px", async ({ page }) => {
    // The 390 scan's twin, and slow for the identical reason: eleven routes, one axe analysis
    // each, one test budget. It has not timed out yet, which is not the same as having room — it
    // does the same work as the scan that did, on a narrower viewport that reflows more of it.
    // Fixing only the one that went red would leave the other sitting on the same edge waiting for
    // a slower runner, and a latent timeout reads as an accessibility regression when it lands.
    test.slow();
    const TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];
    const seller = await seedSeller("rwa-axe320");
    await signIn(page, seller.token);
    const found: string[] = [];
    for (const route of DASH_ROUTES) {
      await page.goto(route);
      await expect(page.locator("h1").first(), `${route} rendered no h1 at 320px`).toBeVisible();
      const results = await new AxeBuilder({ page }).withTags(TAGS).analyze();
      for (const violation of results.violations) {
        found.push(`${route} — ${violation.id}: ${violation.help} (${violation.nodes.length})`);
      }
    }
    expect(
      found,
      "the dashboard is operable at 390 and not at 320, which is the width a reader who zooms to " +
        "400% is actually reading it at",
    ).toEqual([]);
  });
});

/**
 * A reader who asked their operating system to stop motion gets a still page — and there really is
 * motion to stop.
 *
 * `app.css` answers `prefers-reduced-motion: reduce` with `animation: none !important` and
 * `transition: none !important` on `*`, `*::before` and `*::after`, which is the one place the
 * flag is right: a reduced-motion preference is not a styling suggestion, and without the flag the
 * rule is just another declaration for a more specific selector to outrank.
 *
 * A test that only asserted stillness under `reduce` would be satisfied by a site with no motion
 * in it at all, by a stylesheet that failed to load, and by a page that did not render — three
 * ways to be green about nothing. So this measures BOTH postures against the same routes and
 * asserts on the difference: motion exists without the preference, and none survives with it.
 *
 * `transition-property: all` is counted too. It reads as "none" nowhere and is the shape most
 * likely to be added by a later edit that does not think about this rule.
 */
test("reduced motion stops every animation and transition, and there is motion to stop", async ({
  browser,
}) => {
  const ROUTES = ["/", "/about", "/pricing", "/manifesto", "/sell", "/tag/e2e-rwa-nobody-here"];

  const movingElements = async (reducedMotion: "reduce" | "no-preference") => {
    const context = await browser.newContext({
      viewport: { width: 1280, height: 900 },
      reducedMotion,
    });
    const page = await context.newPage();
    const found = new Set<string>();
    for (const route of ROUTES) {
      await page.goto(route, { waitUntil: "load" });
      await expect(page.locator("h1").first(), `${route} rendered no h1`).toBeVisible();
      for (const row of await page.evaluate(() => {
        const moving: string[] = [];
        for (const el of document.querySelectorAll("html, body, body *")) {
          const style = getComputedStyle(el);
          const animates = style.animationName !== "none" && style.animationDuration !== "0s";
          const transitions =
            style.transitionProperty !== "none" && style.transitionDuration !== "0s";
          // `scroll-behavior: smooth` is motion the `animation`/`transition` reset does not reach,
          // so it is asked for by name rather than assumed absent.
          const scrolls = style.scrollBehavior === "smooth";
          if (animates || transitions || scrolls) {
            const classes =
              typeof el.className === "string" && el.className
                ? `.${el.className.trim().split(/\s+/)[0]}`
                : "";
            moving.push(
              `${el.tagName.toLowerCase()}${classes} ` +
                `animation=${style.animationName}/${style.animationDuration} ` +
                `transition=${style.transitionProperty}/${style.transitionDuration} ` +
                `scroll-behavior=${style.scrollBehavior}`,
            );
          }
        }
        return [...new Set(moving)];
      })) {
        found.add(row);
      }
    }
    await context.close();
    return [...found];
  };

  // The control, and it is the whole test: without it, "nothing moves under reduce" is a sentence
  // about a page that never moved, never loaded, or never rendered.
  const withMotion = await movingElements("no-preference");
  expect(
    withMotion.length,
    "no element on any of these routes animates or transitions even WITHOUT the reduced-motion " +
      "preference, so the assertion below would pass against a site with no motion, a stylesheet " +
      "that failed to load, and a page that did not render",
  ).toBeGreaterThan(5);

  const reduced = await movingElements("reduce");
  expect(
    reduced,
    `these keep moving for a reader who asked their system to stop motion, while ` +
      `${withMotion.length} elements move without the preference`,
  ).toEqual([]);
});

/**
 * ─────────────────────────────────────────────────────────────────────────────
 * The nav-under-account rule and the dots-overflow rule: two geometric rules this sweep could not see.
 *
 * Both defects are invisible to the file above, and for a REASON worth writing down, because the
 * reason is the same shape twice: an exclusion that is correct as an optimisation and wrong as a
 * rule.
 *
 *  - `documentGeometry` skips `position: fixed`, on the true observation that a fixed box does not
 *    extend the scrollable area. `div.dots` is fixed, can run from x=-2 to x=docWidth+2 on five
 *    marketing pages at every width, and is therefore invisible to a gate whose subject is
 *    exactly "does anything stick out".
 *  - The file above does not measure whether a control that IS inside the viewport can be
 *    clicked. A menu painted underneath the buttons to its right makes `document.elementFromPoint`
 *    at the link's centre return somebody else's element. `documentElement.scrollWidth` is
 *    identical either way.
 *
 * The two tests below are those two rules, and each carries a CONTROL that reverts the fix inside
 * the page and asserts the probe goes red. A geometric assertion that has never been seen to fail
 * is indistinguishable from one measuring the wrong thing.
 * ─────────────────────────────────────────────────────────────────────────────
 */

/** Reverts both fixes in the page, so a probe can be watched failing before it is believed. */
const UNFIX = `.nav-right { margin-left: -200px; }
.dots { inset: -2px; overflow: visible; }`;

/**
 * Every painted box, fixed included, against the viewport — unless it sits inside a box that
 * scrolls or clips.
 *
 * The exception is what makes this rule survivable: `/cookies` and `/subprocessors` deliberately
 * put a 576px table inside a 358px `section.table-scroll`, and that is correct. So the question is
 * not "is anything wider than the viewport" but "is anything wider than the viewport with nowhere
 * to go", which passes the legal tables and fails a full-bleed decorative layer.
 */
async function escapedBoxes(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const viewport = document.documentElement.clientWidth;
    const out = new Set<string>();
    for (const el of document.querySelectorAll("body *")) {
      const style = getComputedStyle(el);
      if (style.display === "none" || style.visibility === "hidden") continue;
      const box = el.getBoundingClientRect();
      if (box.width === 0 && box.height === 0) continue;
      let contained = false;
      for (let parent = el.parentElement; parent; parent = parent.parentElement) {
        const ps = getComputedStyle(parent);
        if (ps.overflowX === "auto" || ps.overflowX === "scroll" || ps.overflow === "hidden") {
          contained = true;
          break;
        }
      }
      if (contained) continue;
      if (box.right > viewport + 0.5 || box.left < -0.5) {
        const classes =
          typeof el.className === "string" && el.className
            ? `.${el.className.trim().split(/\s+/).slice(0, 2).join(".")}`
            : "";
        out.add(
          `${el.tagName.toLowerCase()}${classes}[${Math.round(box.left)}..${Math.round(box.right)}] against a ${viewport}px viewport`,
        );
      }
    }
    return [...out];
  });
}

/**
 * Header controls whose own centre point does not resolve to themselves.
 *
 * The website's bar and the app's, whichever this page has. Controls taller than the bar are
 * skipped, and that is not a loophole: an item that wraps a dropdown covers the menu as well as the
 * trigger, so its "centre" is a point in the page below. Its TRIGGER is a separate element inside the
 * bar and is measured like everything else.
 */
async function obscuredHeaderControls(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const head = document.querySelector("#site-head");
    if (!head) return ["no bar rendered at all"];
    const bar = head.getBoundingClientRect();
    const out: string[] = [];
    for (const control of head.querySelectorAll("a, button")) {
      const box = control.getBoundingClientRect();
      if (box.width === 0 || box.height === 0) continue;
      if (box.bottom > bar.bottom + 1 || box.top < bar.top - 1) continue;
      const hit = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2);
      if (!hit) continue;
      if (hit === control || control.contains(hit) || hit.contains(control)) continue;
      const classes =
        typeof hit.className === "string" ? hit.className.trim().split(/\s+/)[0] : "(svg)";
      out.push(
        `"${(control.textContent ?? "").trim().slice(0, 24)}" at x${Math.round(box.left)} is covered by ${hit.tagName.toLowerCase()}.${classes}`,
      );
    }
    return out;
  });
}

test("no element escapes the viewport, including the fixed decorative layer", async ({ page }) => {
  // Forty-two navigations (six routes at seven widths) plus the control: about 10 s on a fast
  // machine, 23-29 s on a loaded runner, past 30 s on a slow one. Slow for the reason the sideways
  // sweeps give.
  test.slow();
  const seller = await seedSeller("rwa-esc");
  await signIn(page, seller.token);
  const escaped: string[] = [];
  for (const width of WIDTHS) {
    await page.setViewportSize({ width, height: width <= 430 ? 844 : 900 });
    for (const route of ["/sell", "/pricing", "/manifesto", "/start", "/cookies", "/"] as const) {
      await page.goto(route, { waitUntil: "load" });
      // The control, per page: an empty document has no boxes to escape, so a route that failed
      // to render would satisfy every assertion below without rendering anything.
      await expect(
        page.locator("h1").first(),
        `${route} rendered no h1 at ${width}px`,
      ).toBeVisible();
      for (const box of await escapedBoxes(page)) escaped.push(`${width}px ${route}: ${box}`);
    }
  }
  expect(
    escaped,
    "these boxes are wider than the viewport and are not inside anything that scrolls or clips",
  ).toEqual([]);

  // THE CONTROL. `div.dots` is put back the way it was — fixed, inset -2px, unclipped — and the
  // probe must convict it. Without this, a probe pointed at the wrong property passes for ever.
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/manifesto", { waitUntil: "load" });
  await page.addStyleTag({ content: UNFIX });
  const convicted = await escapedBoxes(page);
  expect(
    convicted.join(" | "),
    "the control did not reproduce the overflow it exists to prove",
  ).toContain("div.dots");
});

test("no header control is painted underneath another, at any width or handle length", async ({
  page,
}) => {
  // Three pages at eleven widths, each loaded for real.
  test.slow();
  // A MAXIMUM-LENGTH handle: the app's bar names the seller's own page by it, and a fixture with a
  // short name would pass against a bar that lets a long one push its controls out.
  const seller = await seedSeller("rwa-hdr-longnm");
  expect(
    seller.handle.length,
    "this fixture must exercise the longest handle the namespace allows",
  ).toBe(30);
  await signIn(page, seller.token);

  const covered: string[] = [];
  // Three pages, for the two bars there are: the website's on /pricing, the app's on the rest.
  for (const width of [1920, 1600, 1440, 1280, 1152, 1100, 1024, 768, 390, 375, 360]) {
    await page.setViewportSize({ width, height: width <= 430 ? 844 : 900 });
    for (const route of ["/pricing", "/dashboard", `/@${seller.handle}`]) {
      await page.goto(route, { waitUntil: "load" });
      // The control: the bar rendered and has controls in it, so an empty list below means
      // "nothing is covered" rather than "nothing was measured".
      await expect(
        page.locator("#site-head a, #site-head button").first(),
        `${route} rendered no header controls at ${width}px`,
      ).toBeAttached();
      for (const hit of await obscuredHeaderControls(page)) {
        covered.push(`${width}px ${route}: ${hit}`);
      }
    }
  }
  expect(
    covered,
    "these header controls cannot be clicked at their own centre — SC 2.5.8 fails on an obscured target",
  ).toEqual([]);

  // THE CONTROL: with the buttons on the right pulled over the menus, the menus are under them.
  await page.setViewportSize({ width: 1100, height: 900 });
  await page.goto("/pricing", { waitUntil: "load" });
  await page.addStyleTag({ content: UNFIX });
  const convicted = await obscuredHeaderControls(page);
  expect(
    convicted.join(" | "),
    "the control did not reproduce the overlap it exists to prove",
  ).toContain("is covered by");
});

/**
 * The axe gate, SIGNED IN, across the desktop band — the combination the suite has never run.
 *
 * `a11y.spec.ts` scans signed out at Playwright's default width; the describe above scans at 390.
 * Between them sits the case where the header carries the most: a signed-in reader on a desktop,
 * where the account strip, the crumb and the primary nav all want the same row. The nav-under-account
 * defect lives exactly there, and no configuration of the existing gate could look at it.
 *
 * 1024 is in the list because it is the `min-width: 64em` boundary itself — the narrowest width at
 * which the desktop header is still the desktop header.
 */
test.describe("axe signed in, across the desktop band", () => {
  const TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];

  for (const width of [1440, 1280, 1024] as const) {
    test(`every surface passes axe signed in at ${width}px`, async ({ page }) => {
      // Budgeted per route, like the shell's page walk: this test seeds a seller and then
      // navigates every route below, running a full axe analysis on each, and a busy 2-vCPU CI
      // runner takes up to 7 s a route. A fixed budget fails on a timeout, not a violation, as
      // soon as the runner is slower or a route is added. Splitting per route would cost more
      // than it saves: the fixture is six API calls, and every test would pay for it again.
      const routes = ["/", "/stats", "/pricing", "/manifesto", ...DASH_ROUTES];
      test.setTimeout(routes.length * 10_000);
      const seller = await seedSeller("rwa-axe-in");
      await signIn(page, seller.token);
      await page.setViewportSize({ width, height: 900 });
      const found: string[] = [];
      for (const route of routes) {
        await page.goto(route, { waitUntil: "load" });
        // The per-route control, for the reason the phone describe states: axe reports no
        // violations for markup that is not there.
        await expect(page.locator("h1").first(), `${route} rendered no h1`).toBeVisible();
        const results = await new AxeBuilder({ page }).withTags(TAGS).analyze();
        for (const violation of results.violations) {
          found.push(`${route} — ${violation.id}: ${violation.help} (${violation.nodes.length})`);
        }
      }
      expect(found).toEqual([]);
    });
  }
});

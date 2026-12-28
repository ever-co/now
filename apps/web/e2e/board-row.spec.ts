// SPDX-License-Identifier: Apache-2.0
/**
 * The board ROW: the one cell a buyer is actually reading, and the identity beside it.
 *
 * Four properties, every one of them MEASURED on a laid-out board rather than eyeballed, and
 * every absence assertion ("not truncated") carrying a control on the SAME board, in the SAME
 * band, that must clip.
 *
 *  1. **The seller column gets the surplus.** A 15-character handle must not be ellipsised at
 *     1280px on the agent tag board, the tightest cell in the product. Every board is the front
 *     page's FOUR tracks — `#` | Seller | Time sold | Earned, no BLOCK column and no "Paid today"
 *     (the amount rides in the rank's tooltip) — and a signed-out page reserves no assistant
 *     column (D105: the assistant is for signed-in accounts only), so at 1280 the browser resolves
 *     the grid as `52px 648px 76px 84px`. Those numbers follow the board and its CANVAS, which is
 *     the whole of property 2 — so nothing below asserts any of them as a constant.
 *  2. **The row layout follows the CANVAS, not the viewport** — see the numbers below.
 *  3. **Every row carries an identity mark**, and it costs the row no height.
 *  4. **Every row carries the seller's card** — name, tags, links, bio, always shown (the row has
 *     no "See details" to open) — and a seller who wrote none leaves a row of exactly the same
 *     height. That last clause is the property, not a nicety: it is what lets the live patcher
 *     reorder rows without moving the page.
 *
 * ## Why no handle here is random, and why the realistic name is never registered
 *
 * This file does not build its handles from `Math.random().toString(36)`. That is the wrong tool for
 * a width assertion, twice over. A random 15-character base36 handle renders anywhere between 98px
 * and 156px in this cell's font, so against a box inside that range a share of draws overflow and
 * fail a test whose message reads like a CSS regression — with `retries: 0` (deliberate) that is
 * a red run every few hundred, which nobody can then reproduce. Worse, the randomness hides the
 * real answer: a 15-character handle is **not** universally safe here. Fourteen `m`s measure
 * 196.48px, which a wide name box swallows whole and a narrow one ellipsises, and that is what the
 * ellipsis is for. The honest property is a CAPACITY at a stated width, with a stated margin —
 * never "a length always fits", and never at one width only.
 *
 * So the halves are separated, because they want opposite things from a handle:
 *
 * - **The rows on the board carry generated handles whose WIDTH is bounded** — drawn from narrow
 *   glyphs only (`NARROW`), so the widest string the generator can emit still clears the box by
 *   ~57px and no draw can ever be the flake. They stay unique per run, which they must be: a
 *   handle is an account (`sessionFor` logs in as `<handle>@e2e.test`), and a magic-link identity
 *   has a small login budget, so a FIXED handle passes once and then fails the next run on the
 *   same database with "auth/login returned no dev_token". That is measured, not guessed.
 * - **The realistic 15-character name is a string, not a seller.** `REFERENCE_15` is never
 *   registered and never rendered; it is measured with `measureText` in the cell's own resolved
 *   font, against the box the board really gave a name. That keeps the claim this file exists
 *   for — "a 15-character handle fits" — measured rather than assumed, and costs no account at all.
 * - **The desktop control is a DISPLAY NAME, not a handle** (`CONTROL_NAME`). On the four-column
 *   board the name's box at a 1280px viewport is wider than the widest handle a seller may legally
 *   hold (30 `m`s, 420.74px), and at 1024px only a handle spending 23 or more of its 30 characters
 *   on `m` might clip it — a control that cannot be built from an account. A display name caps at
 *   60 characters (`validate_profile`), 60 `m`s is ~842px of ink, and the anchor on the row shows
 *   the display name when there is one; no board width seats it. The account under it is an
 *   ordinary narrow, unique handle, and a display name need not be unique, so one fixed string
 *   costs no login budget at all.
 *
 * ## The canvas numbers, with the assistant's column as D105 files it
 *
 * The shell is a five-track grid — gutter, sidebar, assistant, canvas, gutter — and on a signed-out
 * page D105 drops the assistant's track to **0px**, so the browser reports the shell as
 * `44px 224px 0px 968px 44px` at 1280 and `24px 224px 0px 752px 24px` at 1024. The gutter is
 * `max(space-5, (100% − 1240px) / 2 + space-5)`, which is why the canvas is `viewport − 272px`
 * between 1024 and 1240 and then stops growing:
 *
 * | Viewport | Canvas | Board grid | Why that canvas |
 * |---|---|---|---|
 * | 1440px | **968px** | four tracks | capped — `--frame-max: 1240px`, the gutters take the surplus |
 * | 1280px | **968px** | four tracks | same cap; this is the widest the board is ever drawn |
 * | 1024px | **752px** | four tracks | the narrowest canvas the three-zone shell can produce |
 * | 1023px | **1023px** | four tracks | the sidebar became a drawer, so the canvas IS the viewport |
 * | 657px | **657px** | four tracks | one pixel above the board's own threshold |
 * | 656px | **656px** | three tracks | `@container canvas (max-width: 41rem)` — 656px exactly |
 * | 390px | **390px** | three tracks | |
 *
 * "Four tracks" is `#` | Seller | Time sold | Earned; "three" is the narrow re-flow — the rank's
 * gutter, then two equal columns that the name spans on line one and the two figures split on line
 * two (`board/rows.css`). On the wide grid the seller track is `canvas − 320px`: exact at both
 * canvases measured (`648px` at 968, `337px` at 657), because everything else
 * in that sum — the frame's padding, the row's, three gaps and the three fixed tracks — is a
 * length, not a share.
 *
 * The inversion this file exists for is the pair in the middle. **1023px of viewport gives the board
 * a 1023px canvas; 1024px of viewport gives it 752px.** The canvas gets 271px NARROWER as the
 * viewport gets 1px WIDER, because that is where the sidebar stops being a drawer. No viewport media
 * query can express that — it would call the wider viewport the roomier one, every time, and so
 * hand the two-line phone layout to a wide screen. A container query asks the width the ROW has,
 * which is the only width that decides anything. Measured with viewport queries in its place, the
 * seller track collapses to **0px** and the document scrolls wider than the viewport it is in.
 *
 * ## The measuring face is not a runner variable
 *
 * This file does not hedge widths against "CI runs `ubuntu-latest`, whose `system-ui` is not
 * this machine's". That hazard does not arise: `--font-sans` resolves to **Geist Sans**, a
 * self-hosted latin-subset woff2 (the `@font-face` block in `app.css`) with a metric-matched
 * fallback whose `size-adjust` comes from Geist's own metrics, and it is loaded before the
 * board is measured — `document.fonts.check` on the cell's own resolved font returns true. So `m`
 * is 14.27px and `alex-rivera-dev` 116.53px on the runner too, and the only residual is the
 * `font-display: swap` window, where the metric-matched fallback is within 7%. Every assertion below
 * still re-measures in the face the browser actually resolved, because that costs nothing and it is
 * what keeps the claim honest if the stack ever swaps the face — but no margin here hinges on it.
 *
 * ## The band just above the switch
 *
 * At canvas 657 — one pixel above the switch — the seller track is 337px (measured, above), and
 * the name's box is that track less the mark, two gaps and the agent badge — roughly 240px, by the
 * stylesheet's own lengths, against the 116.53px `alex-rivera-dev` needs. So the narrow test
 * ASSERTS that band — non-truncation one pixel above the switch, with a control in the same band —
 * instead of stepping around it. 41rem is early rather than late, which is the safe direction for
 * a threshold to be wrong in. The ~240px is derived rather than measured: the test prints the box
 * it actually found.
 */

import { expect, type Page, test } from "@playwright/test";
import { postClaim, putProfile, sellerSession, signInBrowser, uniqueHandle } from "./helpers";

/**
 * The realistic 15-character name whose width is the actual claim — measured, never registered.
 *
 * **116.53px** at 16px/600 in Geist Sans, the face this board resolves and self-hosts, and 108.99px
 * in its metric-matched fallback if the swap window is ever visible. On the four-track board the
 * slack is in the hundreds both at a 1280px viewport and at 1024px, the desktop shell's narrowest.
 * The test does not trust any of those numbers: it re-measures in whatever face the browser
 * resolved and prints the margin it found.
 */
const REFERENCE_15 = "alex-rivera-dev";

/**
 * The board's own switch: `@container canvas (max-width: 41rem)` — 656px, at the root 16px.
 *
 * This is the board's ONE container query (`board/rows.css`), and it is the number every layout
 * assertion below is expressed against. It is not a viewport width and must never be compared to
 * one: the whole point of the rule is that the board asks its container, and between 1023px and
 * 1024px of viewport that container changes by 271px in the wrong direction.
 */
const CONTAINER_THRESHOLD = 656;

/** The wide grid: `#` | Seller | Time sold | Earned — four tracks. */
const WIDE_TRACKS = 4;
/** The narrow re-flow: the rank's gutter, then two equal columns (`board/rows.css`). */
const NARROW_TRACKS = 3;

/**
 * The tracks a board on a `canvas`-px container must resolve — the COUPLE every layout test holds.
 *
 * It says the grid the board landed on is the one its own container implies, and it goes red
 * whichever of the two moved. It cannot go vacuous the way a floor can, because it fails when the
 * pair merely disagree.
 */
function tracksFor(canvas: number): number {
  return canvas > CONTAINER_THRESHOLD ? WIDE_TRACKS : NARROW_TRACKS;
}

/**
 * The agent market's section on a tag page.
 *
 * The agent board is the one these width tests want — the tightest cell in the product, because
 * the "agent" badge shares the name's line — and every board page shows ONE market now, Humans
 * unless the URL names agents, with a Humans/Agents switch beside the title.
 * So the agent board is only on `agentTagPage(tag)`, and the readings are still scoped to its
 * section rather than to the page: a reading names the board it is about, and a page that fell
 * open to Humans then has no such section to read, instead of a Humans grid to be mistaken for it.
 */
const AGENT_BOARD = 'section[aria-labelledby="board-agent"]';

/**
 * The agent board's own address on a tag: the URL the switch's "Agents" link generates.
 *
 * The bare `/tag/{tag}` is the Humans board, and a tag only agents ranked on is still a 200 there —
 * the Humans empty-state sentence, no grid — so a test that dropped the query string would read an
 * empty page rather than fail to load one. `agents` is the spelling the page itself writes
 * (`marketParam`); the singular is read too, but a test should follow the link a reader is given.
 */
function agentTagPage(tag: string): string {
  return `/tag/${tag}?market=agents`;
}

/**
 * The desktop bands' truncation CONTROL: a display name no board width can seat.
 *
 * 60 is the display name's own cap (`validate_profile` in the profiles plugin), and 60 `m`s is
 * ~842px of ink against a name box of roughly 550px at the widest board this shell draws. A
 * display name, not a handle — see the top of this file for why no handle can be the control on
 * the four-track desktop board. Fixed rather than unique: a display name is not an account.
 */
const CONTROL_NAME = "m".repeat(60);

/**
 * Glyphs no wider than `r` (6.23px at 16px/600 in the widest fallback face, 4.45px for `i`/`l`/`j`).
 *
 * A handle built from these cannot be the reason a width assertion fails, which is the entire
 * requirement: the row's identity has to be disposable and unique, and its width has to be
 * irrelevant. It reads as nonsense, and that is the trade — a name that looks real but is drawn at
 * random is the flake this avoids.
 */
const NARROW = "filjrt";
/** The widest glyph in the font, for the controls that must clip no matter which face CI resolves. */
const WIDE_GLYPH = "m";

/** `n` narrow characters of entropy, unique per run: time first, so two runs never collide. */
function narrowRun(n: number): string {
  const pick = (value: number, count: number) => {
    let out = "";
    let left = value;
    for (let i = 0; i < count; i += 1) {
      out += NARROW[left % NARROW.length];
      left = Math.floor(left / NARROW.length);
    }
    return out;
  };
  const half = Math.floor(n / 2);
  return pick(Date.now(), n - half) + pick(Math.floor(Math.random() * 6 ** half), half);
}

/**
 * A 15-character handle that always FITS: `rift-` and ten narrow glyphs, **86.57px at its very
 * widest** — `f`, at 6.86px, is the widest thing `NARROW` can draw, so no draw is wider than that.
 *
 * On the four-track board the tightest box it meets is the 390px phone's on the agent board —
 * the name's line there is the canvas less 108px (the frame's padding, the row's, the rank's
 * gutter and a gap), less the mark, two gaps and the badge: roughly 185px, which it clears by
 * ~100px. That margin is what makes it safe to assert it is never cut in any band this file
 * measures. Unique per run, because it is an account.
 */
function fittingHandle(): string {
  return `rift-${narrowRun(10)}`;
}

/**
 * A handle that must CLIP in the band named, built from `m` runs rather than from more characters
 * so the width survives any face — `m` advances 14.03px in Geist Sans and 14.23px in Arial.
 *
 * The bands on the four-track agent board, and what `clippingHandle(22)` — 340-351px, the range
 * being the unique suffix's draw — does in each. The name's box is the seller track (wide grid) or
 * the name's line (narrow) less 40px for the mark and two gaps and the agent badge's own width;
 * the boxes below are derived from the stylesheet's lengths, not measured, and every assertion
 * that leans on one prints the box it actually found:
 *
 * | Where | Name's box | `clippingHandle(22)` |
 * |---|---|---|
 * | 1280px viewport, canvas 968, wide | ~550px | fits — the desktop control is `CONTROL_NAME` |
 * | 1024px viewport, canvas 752, wide | ~335px | marginal — never used as a control here |
 * | 657px canvas, wide | ~240px | clips by ≥100px |
 * | 656px canvas, narrow | ~450px | fits — the name has the whole row |
 * | 390px canvas, narrow | ~185px | clips by ≥150px |
 *
 * Read the desktop rows twice: 30 `m`s (the handle cap, `crates/core/src/handle.rs`) fit the
 * four-track board's box at 1280, and no handle built here can reliably clip at 1024 either — so
 * the desktop control is a display name, and this generator serves the two bands where a handle
 * can: one pixel above the switch, and the phone. A control that cannot be built is not a control
 * that should be faked.
 */
function clippingHandle(glyphs: number): string {
  return `${WIDE_GLYPH.repeat(glyphs)}-${narrowRun(6)}`;
}

/**
 * Every name on `board`, with the geometry that decides whether it was cut.
 *
 * Keyed by the row's HANDLE rather than by the anchor's text: the anchor shows the display name
 * when the seller wrote one (`CONTROL_NAME`, here), so the text is not what identifies the row.
 */
function handleCells(page: Page, board: string) {
  return page.evaluate(
    (scope) =>
      [...document.querySelectorAll(`${scope} .board-row .handle`)].map((element) => {
        const cell = element as HTMLElement;
        return {
          handle: cell.closest(".board-row")?.getAttribute("data-handle") ?? "",
          text: cell.textContent ?? "",
          clientWidth: cell.clientWidth,
          scrollWidth: cell.scrollWidth,
          truncated: cell.scrollWidth > cell.clientWidth + 1,
        };
      }),
    board,
  );
}

/**
 * The board's grid beside the canvas that decided it, and the page's own width beside the viewport.
 *
 * All of it in ONE `evaluate` deliberately. The property these tests hold is a RELATIONSHIP — the
 * tracks the board resolved are the ones its container implies — and two separate reads could be
 * taken either side of a resize or a re-layout and still agree with each other while the page never
 * held both at once.
 */
function boardGrid(page: Page, board: string) {
  return page.evaluate((scope) => {
    const section = document.querySelector(scope) as HTMLElement;
    const row = section.querySelector(".board-row") as HTMLElement;
    // The name's LINE: the whole seller track on the wide grid, and on the narrow one the two
    // columns the name spans (the seller block is unboxed there, so the line is what has a width).
    const seller = row.querySelector(".seller-line") as HTMLElement;
    const columns = getComputedStyle(
      section.querySelector(".board-cols") as Element,
    ).gridTemplateColumns;
    return {
      columns,
      /** Four on the wide grid, three on the narrow re-flow. The thing the query actually changes. */
      tracks: columns.split(" ").length,
      canvas: Math.round(
        (document.querySelector(".canvas") as HTMLElement).getBoundingClientRect().width,
      ),
      seller: Math.round(seller.getBoundingClientRect().width),
      documentWidth: document.documentElement.scrollWidth,
      viewport: window.innerWidth,
    };
  }, board);
}

/**
 * The width of `text` in the exact font `board` resolved for a name — not an assumed stack.
 *
 * Measured with `measureText` rather than by rendering a row, so the realistic name it measures
 * never has to be an account (see `REFERENCE_15`).
 */
function inkWidth(page: Page, board: string, text: string) {
  return page.evaluate(
    ({ scope, sample }) => {
      const cell = document.querySelector(`${scope} .board-row .handle`) as HTMLElement;
      const context = document.createElement("canvas").getContext("2d") as CanvasRenderingContext2D;
      context.font = getComputedStyle(cell).font;
      return {
        width: Math.round(context.measureText(sample).width * 10) / 10,
        font: getComputedStyle(cell).font,
      };
    },
    { scope: board, sample: text },
  );
}

test("the agent tag board seats a realistic handle at both ends of the desktop shell — with a control that clips", async ({
  page,
}) => {
  const tag = uniqueHandle("row-tag");
  const fits = fittingHandle();
  const control = fittingHandle();
  await sellerSession(fits);
  // The control's NAME is what clips, not its handle — see `CONTROL_NAME`. `kind: "agent"` so the
  // control's line carries the same badge as the row it is the control for.
  await putProfile(control, { display_name: CONTROL_NAME, kind: "agent" });
  // The agent board, deliberately: it is the tightest cell in the product — the "agent" badge
  // shares the name's line.
  await postClaim({ seller: control, tag, amountMinor: 2_000, market: "agent" });
  await postClaim({ seller: fits, tag, amountMinor: 1_000, market: "agent" });

  // ── The widest the board is ever drawn: a 1280px viewport, canvas 968px ──────────────────────
  await page.setViewportSize({ width: 1280, height: 800 });
  // The agent board's own URL — the bare tag page is the Humans board (see `agentTagPage`).
  await page.goto(agentTagPage(tag));
  // The premise, asserted rather than assumed: the page is SHOWING the market the URL named. The
  // query falls open to Humans on anything it does not read, so a spelling it stopped reading
  // would land on the Humans empty state, and this says that in those words instead of leaving it
  // to a missing row below.
  await expect(
    page.locator('.board-headline nav.market-pick a[aria-current="page"]'),
    "`?market=agents` must put the switch on Agents — the page is showing the board it names",
  ).toHaveText("Agents");
  await expect(page.locator(`${AGENT_BOARD} .board-row[data-handle="${fits}"]`)).toBeVisible();
  // The control is only a control if the row really shows the name it was given. A display name
  // that did not publish leaves the anchor showing the handle — narrow, uncut — and every "the
  // control clips" below would then be read off a different string; this says so in those words.
  await expect(
    page.locator(`${AGENT_BOARD} .board-row[data-handle="${control}"] .handle`),
    "the control row must show the display name it was given, or it is not the control",
  ).toHaveText(CONTROL_NAME);

  const wide = await boardGrid(page, AGENT_BOARD);
  // THE assertion this file exists for: a desktop reader gets the DESKTOP board.
  //
  // Stated as the grid the board landed on rather than as a canvas width, because a canvas width
  // is really a fact about the shell's CHROME: insetting the frame, or a signed-out page not
  // reserving the assistant's column (D105), moves it without the board being wrong about
  // anything. The wide grid's track count is what "a buyer sees the desktop board" means; a width
  // is a proxy for it, and a proxy is the thing that goes quietly wrong. (Four tracks — the count
  // moves only when the BOARD changes, which is the one reason it is allowed to.)
  expect(
    wide.tracks,
    `a 1280px desktop must be on the wide board: canvas ${wide.canvas}px, template "${wide.columns}"`,
  ).toBe(WIDE_TRACKS);
  // …and the canvas is what put it there, rather than the query having quietly stopped matching.
  // This is a COUPLE, not a second threshold — see `tracksFor`.
  expect(
    wide.tracks,
    `the board follows its CANVAS: ${wide.canvas}px against the 41rem/${CONTAINER_THRESHOLD}px container threshold, and the board resolved ${wide.tracks} tracks`,
  ).toBe(tracksFor(wide.canvas));
  expect(
    wide.seller,
    `the seller track must keep the surplus the numeric columns gave up: 172px before the rebalance, ${wide.seller}px now`,
  ).toBeGreaterThanOrEqual(240);

  // The CONTROL, and the box, in one reading. The control row is one the real server rendered: a
  // 60-character display name of `m` is ~842px of ink, and no width this board is drawn at seats
  // it. A cell that IS overflowing reports the width it was given, so its `clientWidth` is the
  // name's true box — which a cell whose name fits cannot report, since `.handle` shrink-wraps its
  // text. Without the control, everything below would be a measurement of a board that might not
  // be constrained at all.
  const wideCells = await handleCells(page, AGENT_BOARD);
  const wideControl = wideCells.find((cell) => cell.handle === control);
  expect(wideControl, "the control row must be on the agent board").toBeDefined();
  expect(
    wideControl?.truncated,
    `CONTROL: ${wideControl?.scrollWidth}px of text must not fit the ${wideControl?.clientWidth}px name box — if it does, nothing measured at 1280 is being constrained by the layout`,
  ).toBe(true);
  // The box is read off the control's line, which also carries the demoted handle (shrunk to
  // nothing) and one more gap than a row with no display name — so it is the SMALLER of the two
  // boxes this board gives a name, and every margin read off it is a lower bound.
  const box = wideControl?.clientWidth ?? 0;
  expect(
    box,
    `the name's box is a layout fact no font can move: 78px before the column rebalance, 146px after it, 377px once a signed-out page reserved no assistant column, ${box}px on the four-track board. The floor is the one the six-column board held across the whole desktop band, kept rather than raised until a run has measured the four-track box at 1024`,
  ).toBeGreaterThanOrEqual(140);

  // …and now the claim this file exists for, on a REALISTIC 15-character name, reported with its
  // margin so a thinning one shows in the failure text long before it becomes a clip.
  const reference = await inkWidth(page, AGENT_BOARD, REFERENCE_15);
  expect(
    box - reference.width,
    `a realistic 15-character handle must fit the name's box: "${REFERENCE_15}" needs ${reference.width}px of the ${box}px box, leaving ${box - reference.width}px — in ${reference.font}`,
  ).toBeGreaterThan(0);
  // Nothing on the board but the control is cut here, stated as the list so a failure names the
  // row. This is an absence assertion and it is licensed by the control above, on this same board
  // at this same width: the cell demonstrably clips, and these names are simply inside its budget.
  expect(
    wideCells.filter((cell) => cell.truncated).map((cell) => cell.handle),
    `only the control is cut at 1280: the box is ${box}px, and the longest handle the API will accept is 30 characters, 420.74px of \`m\``,
  ).toEqual([control]);

  // …and the badge it shares the line with is really there, so "it fits" is not "the badge is
  // gone".
  await expect(
    page.locator(`${AGENT_BOARD} .board-row[data-handle="${fits}"] .badge`),
    "the agent badge shares the name's line — the name fitting must not have cost it",
  ).toHaveText("agent");

  // ── The narrowest the desktop shell ever gets: a 1024px viewport, canvas 752px ───────────────
  //
  // 1024px is not an arbitrary second width: one pixel below it the sidebar becomes a drawer and
  // the canvas jumps to the full viewport (1023px → a 1023px canvas), so 752px is genuinely the
  // tightest the wide grid is ever asked to be — and it is the width a 13" laptop reports. The
  // seller track here is `752 − 320 = 432px` and no handle built from an account can be relied on
  // to clip, so the control is the same display name as at 1280.
  await page.setViewportSize({ width: 1024, height: 900 });
  await page.goto(agentTagPage(tag));
  await expect(page.locator(`${AGENT_BOARD} .board-row[data-handle="${fits}"]`)).toBeVisible();

  const tight = await boardGrid(page, AGENT_BOARD);
  expect(
    tight.tracks,
    `the desktop shell's narrowest canvas is still the wide board: canvas ${tight.canvas}px, template "${tight.columns}"`,
  ).toBe(WIDE_TRACKS);
  expect(
    tight.tracks,
    `the board follows its CANVAS here too: ${tight.canvas}px against ${CONTAINER_THRESHOLD}px gave ${tight.tracks} tracks`,
  ).toBe(tracksFor(tight.canvas));

  const cells = await handleCells(page, AGENT_BOARD);
  const controlCell = cells.find((cell) => cell.handle === control);
  const fitsCell = cells.find((cell) => cell.handle === fits);
  // The control FIRST: if it does not clip here, this band's measurement cannot see truncation at
  // all, and "the fitting row is not cut" below would be true of a board that cuts nothing.
  expect(controlCell, "the control row must be on the board").toBeDefined();
  expect(
    controlCell?.truncated,
    `CONTROL: ${controlCell?.scrollWidth}px of text must not fit a ${controlCell?.clientWidth}px box — if it does, this band's measurement cannot see truncation at all`,
  ).toBe(true);
  expect(fitsCell, "the fitting row must be on the board").toBeDefined();
  expect(
    fitsCell?.truncated,
    `a name inside the cell's budget must not be cut: ${fitsCell?.scrollWidth}px of text in a ${fitsCell?.clientWidth}px box`,
  ).toBe(false);

  // …and the realistic 15-character name still fits HERE, the narrowest box the desktop shell
  // gives a name. The box is read off the control's own cell, as at 1280 — a lower bound.
  const tightBox = controlCell?.clientWidth ?? 0;
  expect(
    tightBox,
    `the floor holds at the desktop band's narrowest canvas too: the name's box is ${tightBox}px at canvas ${tight.canvas}px`,
  ).toBeGreaterThanOrEqual(140);
  const tightReference = await inkWidth(page, AGENT_BOARD, REFERENCE_15);
  expect(
    tightBox - tightReference.width,
    `the narrowest desktop canvas must still seat a realistic 15-character handle: "${REFERENCE_15}" needs ${tightReference.width}px of the ${tightBox}px box, leaving ${tightBox - tightReference.width}px — in ${tightReference.font}`,
  ).toBeGreaterThan(0);
});

test("the row layout switches on the CANVAS crossing 41rem, and the step is one pixel wide", async ({
  page,
}) => {
  const tag = uniqueHandle("row-narrow");
  const fits = fittingHandle();
  // The control for the two bands a HANDLE can still clip on the four-track board: one pixel above
  // the switch (a ~240px box on the wide grid) and the phone (~185px on the narrow one). 22 `m`s is
  // 340-351px including the suffix, so it is cut by at least 100px in the first and 150px in the
  // second. An absence assertion whose only control lived in another test, at another width, was
  // proving nothing about its band.
  const clips = clippingHandle(22);
  await sellerSession(fits);
  await sellerSession(clips);
  await postClaim({ seller: fits, tag, amountMinor: 1_500, market: "agent" });
  await postClaim({ seller: clips, tag, amountMinor: 1_400, market: "agent" });

  const at = async (viewport: number, height = 900) => {
    await page.setViewportSize({ width: viewport, height });
    // One market per page: the agent board is its own URL, and the readings are scoped to it.
    await page.goto(agentTagPage(tag));
    await expect(page.locator(`${AGENT_BOARD} .board-row[data-handle="${fits}"]`)).toBeVisible();
    return boardGrid(page, AGENT_BOARD);
  };

  // ── The switch itself, one pixel either side of the board's own threshold ────────────────────
  //
  // A three-zone shell would leave the canvas 481px at 1025px and so hand the board its NARROW
  // layout at a WIDE viewport. That band does not exist. Signed-out pages stopped reserving the assistant's 20rem (D105),
  // so 1025px now leaves the canvas 753px and the desktop grid,
  // and the narrowest canvas the desktop shell can produce anywhere is 752px — 96px clear of the
  // 656px threshold, at every desktop width, for every reader. Re-tuning 1025 to some other desktop
  // number would only be waiting for the next shell change to move it again; the honest repair is
  // to stop sampling the shell at all.
  //
  // So the test switches where the CSS switches: on the CANVAS crossing 656px. Below 1024px the
  // shell is a single column, so the canvas IS the viewport — which is what makes a one-pixel
  // viewport step a one-pixel CONTAINER step, and this the sharpest control the file can hold. No
  // viewport media query could produce a change here: the nearest one is at 40em/640px, sixteen
  // pixels away, and nothing in the stylesheets breaks at 41rem except the board's container query.
  const above = await at(657);
  // Read while the page is still AT 657 — the next step navigates away. See the band's own
  // section below for what these are for.
  const aboveCells = await handleCells(page, AGENT_BOARD);
  const reference = await inkWidth(page, AGENT_BOARD, REFERENCE_15);
  const below = await at(656);

  // The premise, asserted rather than assumed: at these widths the canvas is the viewport, so the
  // step below really is a step in the board's own container.
  expect(above.canvas, "below 1024px the shell is one column, so the canvas is the viewport").toBe(
    above.viewport,
  );
  expect(below.canvas).toBe(below.viewport);

  expect(
    above.tracks,
    `one pixel ABOVE the 41rem threshold the board is still the wide grid: canvas ${above.canvas}px, "${above.columns}"`,
  ).toBe(WIDE_TRACKS);
  expect(
    below.tracks,
    `at 41rem exactly the board is the narrow re-flow: canvas ${below.canvas}px, "${below.columns}"`,
  ).toBe(NARROW_TRACKS);
  // A four-track template and a three-track one cannot be the same string at any width, so this
  // cannot pass on a mere difference in track WIDTHS — a control comparing two widths goes
  // vacuous when both ends land on the same grid (472px ≠ 257px, same six columns).
  expect(
    above.columns,
    "CONTROL: one pixel of container must change the TEMPLATE, not just the track widths",
  ).not.toBe(below.columns);
  // And the couple, at both ends of the step: the tracks the board resolved are the ones its
  // container implies. Held at every width this file reads a board at, it is the invariant that
  // survives the next change to the shell's chrome — whatever the canvas becomes, the board must
  // agree with it.
  for (const grid of [above, below]) {
    expect(
      grid.tracks,
      `the board follows its CANVAS: ${grid.canvas}px against ${CONTAINER_THRESHOLD}px gave ${grid.tracks} tracks`,
    ).toBe(tracksFor(grid.canvas));
    // The page does not scroll sideways at either end. This is the failure the container query
    // fixed: reverting the CSS puts the seller track at 0px and the document wider than its own
    // viewport.
    expect(
      grid.documentWidth,
      `no sideways scroll at ${grid.viewport}px: the document is ${grid.documentWidth}px`,
    ).toBeLessThanOrEqual(grid.viewport);
  }

  // ── One pixel above the switch: the tightest band the wide grid holds ────────────────────────
  //
  // A 657px canvas gives the seller a 337px track, so the band is asserted — with its control, in
  // the band, first.
  const aboveClips = aboveCells.find((cell) => cell.handle === clips);
  expect(aboveClips, "the clipping control row must be on the board at 657px").toBeDefined();
  expect(
    aboveClips?.truncated,
    `CONTROL: ${aboveClips?.scrollWidth}px of text must not fit a ${aboveClips?.clientWidth}px box at a 657px canvas — if it does, this band's measurement cannot see truncation`,
  ).toBe(true);
  // Everything EXCEPT the control is seated — stated as the list, so a failure names the row.
  expect(
    aboveCells.filter((cell) => cell.truncated).map((cell) => cell.handle),
    "one pixel above the switch, on the wide grid, only the control is cut",
  ).toEqual([clips]);
  // …and the realistic 15-character name fits the box the control was given.
  const aboveBox = aboveClips?.clientWidth ?? 0;
  expect(
    aboveBox - reference.width,
    `one pixel above the switch the wide grid must seat a realistic 15-character handle: "${REFERENCE_15}" needs ${reference.width}px of the ${aboveBox}px box, leaving ${aboveBox - reference.width}px — in ${reference.font}`,
  ).toBeGreaterThan(0);

  // ── The narrow band's truncation control, at 390px rather than at the switch ─────────────────
  //
  // It has to sit this low. At 656px the name spans the whole row and gets a box of roughly 450px
  // — as wide as the widest handle the product permits (30 `m`s is 420.74px) — so a control placed
  // at the switch would silently stop being one: it would assert "nothing is cut" on a board where
  // nothing CAN be. At 390px the name gets roughly 185px, the 22-glyph control overflows by
  // ≥150px, and `fittingHandle` clears it by ~100px, so both halves of the claim have real margin.
  const phone = await at(390, 844);
  expect(
    phone.tracks,
    `the 390px canvas must be on the narrow grid for this control to mean anything: "${phone.columns}"`,
  ).toBe(NARROW_TRACKS);
  expect(
    phone.tracks,
    `the board follows its CANVAS on the phone too: ${phone.canvas}px gave ${phone.tracks} tracks`,
  ).toBe(tracksFor(phone.canvas));

  const cells = await handleCells(page, AGENT_BOARD);
  // CONTROL, in this band and on this board: a name too wide for even the full-row box must clip,
  // or "nothing was truncated" is also what a board of empty cells would report.
  const clipsCell = cells.find((cell) => cell.handle === clips);
  expect(clipsCell, "the clipping control row must be on the board").toBeDefined();
  expect(
    clipsCell?.truncated,
    `CONTROL: ${clipsCell?.scrollWidth}px of text must not fit a ${clipsCell?.clientWidth}px box — if it does, this band's measurement cannot see truncation`,
  ).toBe(true);

  expect(cells.length).toBeGreaterThan(0);
  // Everything EXCEPT the control fits — stated as the list, so a failure names the handle.
  expect(cells.filter((cell) => cell.truncated).map((cell) => cell.handle)).toEqual([clips]);
  expect(
    phone.documentWidth,
    `no sideways scroll at ${phone.viewport}px: the document is ${phone.documentWidth}px`,
  ).toBeLessThanOrEqual(phone.viewport);
});

test("every board row carries an identity mark, derived from the handle and costing no height", async ({
  page,
}) => {
  const tag = uniqueHandle("row-mark");
  const seller = fittingHandle();
  await sellerSession(seller);
  await postClaim({ seller, tag, amountMinor: 1_100, market: "human" });

  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto(`/tag/${tag}`);
  const row = page.locator(`.board-row[data-handle="${seller}"]`);
  await expect(row).toBeVisible();

  const mark = row.locator(".row-mark");
  // Derived, never invented: the first letter of the handle, upper-cased — the same glyph the
  // profile card puts on its avatar, from the same function.
  await expect(mark).toHaveText(seller.charAt(0).toUpperCase());
  // Decorative: the name beside it is the accessible text, so a screen reader must not hear the
  // letter twice.
  await expect(mark).toHaveAttribute("aria-hidden", "true");

  const geometry = await page.evaluate(() => {
    const rows = [...document.querySelectorAll(".board-row")];
    const marks = [...document.querySelectorAll(".board-row .row-mark")];
    return {
      rows: rows.length,
      marks: marks.length,
      heights: [...new Set(rows.map((r) => Math.round(r.getBoundingClientRect().height)))],
      markBox: marks[0]
        ? {
            width: Math.round(marks[0].getBoundingClientRect().width),
            height: Math.round(marks[0].getBoundingClientRect().height),
          }
        : null,
    };
  });
  // One per row, not one on the page.
  expect(geometry.marks).toBe(geometry.rows);
  // ONE height across every row — the property the layout-shift budget actually depends on, and
  // the value is 6.25rem because the row carries the seller's name, bio and links, always shown
  // and compact. What must not move is that there is exactly one of it. The next test proves the harder half — that the value does
  // not depend on whether the seller filled anything in.
  expect(geometry.heights).toHaveLength(1);
  expect(geometry.markBox).toEqual({ width: 24, height: 24 });
});

/**
 * The row says who the seller IS, and it costs the board no ragged edges.
 *
 * A tag board that listed only the seller's handle, with no details, told a buyer nothing. So a
 * row carries the card the seller published — and it carries it
 * ALWAYS, on every board, with nothing to expand: the name (linking to the profile) with the
 * handle demoted beside it, the boards the seller ranked on, their links, and a two-line bio. This
 * test holds the properties that make that safe to ship:
 *
 *  1. **The detail is really rendered**, from the seller's own card: the name is the link to the
 *     profile, the handle appears once beside it, the tags line lists the seller's OTHER boards,
 *     and the links point at `/out/{id}` rather than at the destination.
 *  2. **The bio is CUT, not merely hidden.** The API shortens it (`BOARD_BIO_CHARS`) so the page
 *     does not ship a thousand characters to render two lines of them, and the assertion is that
 *     what arrived is shorter than what was submitted — a CSS-only clamp would pass a "the row
 *     shows two lines" test while still putting every byte in the HTML.
 *  3. **The two-line clamp bites**, measured on the laid-out box with a control that must NOT
 *     clip — on the phone, where the rule is most load-bearing, and on the widest desktop row,
 *     where it holds `BOARD_BIO_CHARS` to its own promise: the cut is sized so the text always
 *     OUTLASTS the clamp, so the reader sees the stylesheet's ellipsis and never the server's "…"
 *     ending a bio mid-line while the row still had room.
 *  4. **A row whose seller wrote NOTHING is exactly as tall as one whose seller wrote everything**,
 *     in BOTH layout bands. This is the assertion the whole design is arranged around: the live
 *     patcher reorders these rows and rewrites their figures, and it can only do that without
 *     moving the page because every row reserves the same space. A detail block rendered only for
 *     sellers who have one would make the row height a property of today's corpus.
 */
test("a board row carries the seller's name, bio and links — and an empty card costs the same height", async ({
  page,
}) => {
  const tag = uniqueHandle("row-card");
  // A second board for the carded seller, so its row has a tags line to reserve height for.
  const elsewhere = uniqueHandle("row-else");
  const carded = fittingHandle();
  const terse = fittingHandle();
  const bare = fittingHandle();
  await sellerSession(carded);
  await sellerSession(terse);
  await sellerSession(bare);
  // Longer than the API's own cut, so the response proves the cut happened rather than proving
  // that a short bio survives. The exact budget is NOT restated here: the assertions compare what
  // arrived against what was submitted, so moving `BOARD_BIO_CHARS` does not make this test lie.
  // (At 360 the text outlasts the clamp, and a 186-character bio would arrive whole: the reason
  // this one is ~540, still well
  // inside the 1,000 a bio may hold.)
  const bio =
    "I fix Rust services that fall over at three in the morning, " +
    "I write the postmortem that nobody else wants to write, " +
    "and then I delete the clever part so the same thing cannot happen twice. " +
    "Before that I spent six years on payment rails, which is where I learned that a retry is a " +
    "promise and an idempotency key is the only way to keep it. " +
    "I like small pull requests, loud alerts and boring deploys. " +
    "Bring me the graph that scares you, the log line nobody can explain and an hour of your " +
    "time, and you leave with a fix or a plan, in writing.";
  await putProfile(carded, {
    display_name: "Maya Chen",
    bio,
    kind: "human",
    links: [
      { kind: "github", url: "https://github.com/maya-chen" },
      { kind: "website", url: "https://maya.example", label: "My site" },
    ],
  });
  // The clamp's CONTROL: a real card whose bio is one short line. Without it, "the long bio
  // overflows its box" would also be satisfied by a box too small for any text at all.
  await putProfile(terse, { bio: "Short.", kind: "human" });
  // And `bare` gets no card at all — the normal state of most sellers, and the control for the
  // height: whatever the row reserves, it reserves it for a seller who wrote nothing too.
  await postClaim({ seller: carded, tag, amountMinor: 2_200, market: "human" });
  await postClaim({ seller: terse, tag, amountMinor: 1_600, market: "human" });
  await postClaim({ seller: bare, tag, amountMinor: 1_200, market: "human" });
  // D55's minimum, on another board: the cheapest way to give one row a tags line.
  await postClaim({ seller: carded, tag: elsewhere, amountMinor: 500, market: "human" });

  await page.setViewportSize({ width: 1280, height: 800 });
  // The bare tag URL is the Humans board — the market every claim above is on — and the ONLY
  // board the page renders (one market per page), so the page-wide row and grid
  // readings below are readings of it, with no second market's rows to fold in.
  await page.goto(`/tag/${tag}`);
  const cardedRow = page.locator(`.board-row[data-handle="${carded}"]`);
  await expect(cardedRow).toBeVisible();

  // 1 — the card is on the row.
  //
  // The name the seller wrote IS the link to their profile (clicking the name opens the profile;
  // the row has no "View profile" link), and the handle is shown once, demoted beside it.
  const name = cardedRow.locator(".handle");
  await expect(name).toHaveText("Maya Chen");
  await expect(name).toHaveAttribute("href", `/@${carded}`);
  await expect(cardedRow.locator(".row-handle")).toHaveText(carded);
  // The tags line lists the seller's OTHER boards, as links to them. Not this one: every row on
  // this page ranks on this tag, and a chip saying so on each would be noise.
  const chips = cardedRow.locator(".row-tagline a.tag-chip-sm");
  // "#{name}", so a tag called "go" still names itself.
  await expect(chips).toHaveText([`#${elsewhere}`]);
  await expect(chips.first()).toHaveAttribute("href", `/tag/${elsewhere}`);
  const links = cardedRow.locator(".seller-links a");
  await expect(links).toHaveCount(2);
  // The seller's own order, and the same text the profile card would render: a labelled link shows
  // its label, an unlabelled one shows its type's name.
  await expect(links.nth(0)).toHaveText("GitHub");
  await expect(links.nth(1)).toHaveText("My site");
  // Through the redirect, never at the destination — the redirect is the click counter and the one
  // place a bad destination can later be cut.
  const href = await links.nth(0).getAttribute("href");
  expect(href, "a board row links to /out/{id}, not to the seller's URL").toMatch(/^\/out\/[^/]+$/);
  // D52 verbatim, all three tokens: `ugc` (a user wrote it), `nofollow` (pass no ranking
  // signal) and `sponsored` (the placement was PAID FOR — which on a board sorted by paid rank
  // is literally true).
  await expect(links.nth(0)).toHaveAttribute("rel", "nofollow sponsored ugc");

  // 2 — the bio was CUT by the server, not merely hidden by the stylesheet.
  //
  // The comparison is against what was SUBMITTED rather than against a copy of the API's budget:
  // this spec must not have to be edited when that number moves, and a number restated in a second
  // language is a number that will one day be two numbers. `textContent` is the whole text the
  // server sent, whatever the clamp shows of it.
  const rendered = ((await cardedRow.locator(".seller-bio").textContent()) ?? "").trim();
  expect(
    rendered.length,
    `the API must shorten a long bio for a row: ${bio.length} characters were submitted and ${rendered.length} arrived`,
  ).toBeLessThan(bio.length);
  expect(rendered.endsWith("…"), `a shortened bio says so: "${rendered}"`).toBe(true);
  expect(
    bio.startsWith(rendered.slice(0, -1).trimEnd()),
    "what arrived must be a PREFIX of what the seller wrote — a row may shorten a bio, never reword it",
  ).toBe(true);
  // CONTROL: a bio inside the budget arrives whole, so "shorter" above is the cut rather than a
  // renderer that truncates everything.
  await expect(page.locator(`.board-row[data-handle="${terse}"] .seller-bio`)).toHaveText("Short.");

  // 3 — the two-line clamp, measured on the PHONE canvas first.
  //
  // 390px: the narrowest row, where the most text has to give way — either the clamp cuts it or
  // the row grows, and the row growing is the layout-shift regression this whole design exists to
  // prevent.
  //
  // The two handles cross into the browser as an OBJECT rather than as a `[carded, terse]` tuple.
  // A tuple arrives on the other side as an array, so each element is `string | undefined` at the
  // exact moment it is used to find a row — and `boxOf(undefined)` matches no `.board-row`, returns
  // `null`, and reads in the assertions below precisely like a bio the page never rendered. Named
  // properties are required, so a handle that went missing is a compile error here rather than a
  // null the clamp reading has to interpret.
  const clampReading = () =>
    page.evaluate(
      ({ longHandle, shortHandle }) => {
        const boxOf = (handle: string) => {
          const element = document.querySelector(
            `.board-row[data-handle="${handle}"] .seller-bio`,
          ) as HTMLElement | null;
          if (!element) return null;
          return {
            clientHeight: element.clientHeight,
            scrollHeight: element.scrollHeight,
            lineHeight: Number.parseFloat(getComputedStyle(element).lineHeight),
            clipped: element.scrollHeight > element.clientHeight + 1,
          };
        };
        return { long: boxOf(longHandle), short: boxOf(shortHandle) };
      },
      { longHandle: carded, shortHandle: terse },
    );

  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(`/tag/${tag}`);
  await expect(page.locator(`.board-row[data-handle="${carded}"]`)).toBeVisible();
  const clamp = await clampReading();
  expect(
    clamp.long?.clipped,
    `on a phone the bio must be clamped rather than allowed to grow the row: ${clamp.long?.scrollHeight}px of text in a ${clamp.long?.clientHeight}px box`,
  ).toBe(true);
  // The control, on the same board and in the same band: a short bio does NOT clip, and its box is
  // the same size — so the clip above is a fact about the text, not about the box.
  expect(clamp.short?.clipped).toBe(false);
  expect(clamp.short?.clientHeight).toBe(clamp.long?.clientHeight);
  // …and the box really is TWO lines, derived from the resolved line-height rather than asserted
  // as a pixel constant that a type-scale change would silently invalidate.
  expect(clamp.long?.clientHeight).toBe(Math.round((clamp.long?.lineHeight ?? 0) * 2));

  // 4 — one height across every row, whatever the seller wrote, in BOTH bands.
  const heightsIn = () =>
    page.evaluate(() =>
      [...document.querySelectorAll(".board-row")].map((row) => ({
        handle: row.getAttribute("data-handle") ?? "",
        height: Math.round(row.getBoundingClientRect().height),
      })),
    );
  /** How many column tracks the board grid resolved to — 3 narrow, 4 wide. */
  const tracks = () =>
    page.evaluate(
      () =>
        getComputedStyle(
          document.querySelector(".board-cols") as Element,
        ).gridTemplateColumns.split(" ").length,
    );

  const phone = await heightsIn();
  expect(phone).toHaveLength(3);
  // The CONTROL for which band the measurement above was taken in: three tracks is the narrow
  // template. Without it, a shell change that stopped the container query from matching would make
  // every phone assertion here a second desktop assertion, silently.
  expect(await tracks(), "the 390px canvas must be on the narrow grid").toBe(NARROW_TRACKS);
  expect(
    [...new Set(phone.map((row) => row.height))],
    `phone: a full card, a one-line card and no card at all must reserve the same space — ${JSON.stringify(phone)}`,
  ).toHaveLength(1);

  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto(`/tag/${tag}`);
  await expect(page.locator(`.board-row[data-handle="${carded}"]`)).toBeVisible();
  expect(await tracks(), "the 1280px canvas must be on the wide grid").toBe(WIDE_TRACKS);
  const desktop = await heightsIn();
  expect(
    [...new Set(desktop.map((row) => row.height))],
    `desktop: same three rows, same reserved height — ${JSON.stringify(desktop)}`,
  ).toHaveLength(1);

  // 3, on the widest row this board is ever drawn: the server's cut must still OUTLAST two lines
  // here, or the reader would see the server's "…" end a bio while the row still had room for
  // more — which is exactly what `BOARD_BIO_CHARS` was raised to rule out. The short bio is the
  // control again, so a clip here is about the text and not a box too small for anything.
  const wideClamp = await clampReading();
  expect(
    wideClamp.long?.clipped,
    `on the widest row the cut bio must still outlast the two-line clamp: ${wideClamp.long?.scrollHeight}px of text in a ${wideClamp.long?.clientHeight}px box`,
  ).toBe(true);
  expect(wideClamp.short?.clipped).toBe(false);

  // And the empty one really is empty, so the equal heights above are reservation rather than the
  // page having quietly given every seller the same card: no links, no tags line, no demoted
  // handle (with no display name the link already IS the handle), and an empty bio.
  const bareRow = page.locator(`.board-row[data-handle="${bare}"]`);
  await expect(bareRow.locator(".seller-links a")).toHaveCount(0);
  await expect(bareRow.locator(".row-tagline")).toHaveCount(0);
  await expect(bareRow.locator(".row-handle")).toHaveCount(0);
  await expect(bareRow.locator(".handle")).toHaveText(bare);
  await expect(bareRow.locator(".seller-bio")).toHaveText("");
});

/**
 * **WHEN this seller was ranked, on the real page**.
 *
 * Three layers already cover this — the ranks crate proves the two moments are recorded, the API
 * suite proves the JSON keys, and `rows.ssr.test.tsx` / `live.test.ts` prove the renderers. All
 * three run against something they built themselves. This is the only one where the SERVER's
 * markup and the SHIPPED patcher meet, and that seam is exactly where the design lives: the server
 * renders an absolute stamp, the browser rewrites one of the two labels and must not touch the
 * other.
 *
 * The two moments live in the RANK's tooltip, after what was
 * paid — "#1 · Paid $15 for rank on {tag} today · claimed 2 h ago · ranked since 5 Sep" — rather
 * than in a line of their own, so the row is the front page's row on every board. The tooltip is
 * one sentence, with no `title` of its own on either moment; the exact UTC instant behind each
 * rounded label is its `<time datetime>`, which is what the patcher reads and a crawler indexes.
 * No `title` assertions here: the line they were about is gone.
 *
 * So the assertions here are the ones no other layer can make:
 *
 *  1. Both moments are in the HTML the server sent, inside the rank's tooltip, each with the exact
 *     UTC moment behind it — and only the claim carries the patcher's opt-in, `data-ago`.
 *  2. `/live.js` — the real file, at its real budget — rewrites "claimed 14:02 UTC" into a
 *     duration, in a real browser.
 *  3. It leaves "ranked since 5 Sep" alone. That is the control, and it is the assertion that
 *     fails if anybody ever widens the selector back to every `time[datetime]` on the page.
 */
test("a board row says when the seller was ranked, and only the claim time ages", async ({
  page,
}) => {
  const tag = uniqueHandle("tenure");
  const seller = fittingHandle();
  await postClaim({ seller, tag, amountMinor: 1_500, market: "human" });

  await page.goto(`/tag/${tag}`);
  const row = page.locator(`.board-row[data-handle="${seller}"]`);
  await expect(row).toBeVisible();

  // The moments are in the rank's tooltip, and the tooltip opens on focus as well as hover — so
  // the test opens it the way a keyboard reader does before asking whether they can be seen.
  const badge = row.locator(".rank-badge");
  await badge.focus();
  const since = badge.locator(".rank-tip .tip-since");
  const claimed = badge.locator(".rank-tip .tip-claimed");
  await expect(since).toBeVisible();
  await expect(claimed).toBeVisible();
  // The words each moment is introduced by, which live OUTSIDE the `<time>` so the patcher can
  // replace the moment without touching the sentence — and which say which span is which.
  await expect(since).toContainText("ranked since");
  await expect(claimed).toContainText("claimed");

  // 1 — the machine-readable moments: the exact UTC instant behind each rounded label, which is
  // what the patcher reads and what a crawler indexes.
  const sinceStamp = since.locator("time");
  const claimedStamp = claimed.locator("time");
  await expect(sinceStamp).toHaveAttribute("datetime", /^\d{4}-\d{2}-\d{2}T/);
  await expect(claimedStamp).toHaveAttribute("datetime", /^\d{4}-\d{2}-\d{2}T/);
  // …and the opt-in that decides which of the two the patcher may touch, read off the server's
  // markup: the claim carries `data-ago`, the date does not. The behaviour below follows from
  // this; asserting it here means a failure below says WHICH half of the contract broke.
  expect(
    await claimedStamp.getAttribute("data-ago"),
    "the claim stamp must opt in to being re-timed — `data-ago` is the patcher's whole contract",
  ).not.toBeNull();
  expect(
    await sinceStamp.getAttribute("data-ago"),
    "the ranked-since stamp is a DATE and must not opt in to being re-timed",
  ).toBeNull();

  // The dated label is a DATE. Captured before the assertions on the patcher, so the control
  // below compares against what the page said rather than against a state it assumed.
  const datedText = ((await sinceStamp.textContent()) ?? "").trim();
  expect(datedText, `"${datedText}" must be a calendar day, not a duration`).toMatch(
    /^\d{1,2} \w{3}( \d{4})?$/,
  );

  // 2 — the browser has the live clock, so the browser (and only it) says how long ago.
  await expect(claimedStamp).toHaveText(/(just now|\d+ (min|h|d) ago)$/);

  // 3 — THE CONTROL. "Ranked since 5 Sep" is as true in a cached page next week as it is now, so
  // the patcher must leave it exactly as the server wrote it. Without this assertion the one above
  // would pass just as happily against a patcher that re-timed every timestamp on the page,
  // which would turn the row's one durable fact into "0 d ago".
  await expect(sinceStamp).toHaveText(datedText);
  expect(
    datedText,
    `the first-appearance label must never become a duration: "${datedText}"`,
  ).not.toMatch(/ago$/);
});

/**
 * Every other board measurement in this file is taken SIGNED OUT, so this one is the reader the board
 * is for. A signed-in person has the sidebar and Ever SI beside the board (D128), and both take their
 * width from the canvas: a panel 8px too wide would give them the two-line rows meant for a phone, on
 * a desktop, with nothing red.
 *
 * It is held as the WIDE GRID'S TRACK COUNT rather than as a canvas width for the reason the first
 * test states: a canvas width is a fact about the frame, and moves without the board being wrong.
 */
test("a SIGNED-IN reader gets the same four-column board a signed-out one does", async ({
  page,
  context,
}) => {
  const tag = uniqueHandle("row-authed");
  const seller = fittingHandle();
  await sellerSession(seller);
  await postClaim({ seller, tag, amountMinor: 1_000, market: "agent" });

  await page.setViewportSize({ width: 1280, height: 800 });

  // Signed OUT first: the control, and the number every other test in this file is written about.
  // The agent board's own URL, as everywhere in this file — the bare tag page is the Humans board.
  await page.goto(agentTagPage(tag));
  await expect(page.locator(`${AGENT_BOARD} .board-row[data-handle="${seller}"]`)).toBeVisible();
  const out = await boardGrid(page, AGENT_BOARD);
  expect(out.tracks, `signed out: canvas ${out.canvas}px, template "${out.columns}"`).toBe(
    WIDE_TRACKS,
  );

  // The same URL, with a session behind it. `signInBrowser` mints over the API and drops the
  // cookie into the context, so this is a real signed-in render of a runtime-free page rather
  // than a client-side state the board never sees.
  await signInBrowser(context, uniqueHandle("row-reader"));
  await page.goto(agentTagPage(tag));
  await expect(page.locator(`${AGENT_BOARD} .board-row[data-handle="${seller}"]`)).toBeVisible();
  // The app's frame is there: the board keeping its columns because the sidebar failed to render
  // would pass every assertion below.
  await expect(page.locator(".app-side")).toBeVisible();

  // At 1280 the sidebar is beside the board and Ever SI waits to be asked; from 1360 Ever SI is
  // open beside it too. Both are what a reader gets without having chosen anything.
  for (const [width, siOpen] of [
    [1280, false],
    [1366, true],
  ] as const) {
    await page.setViewportSize({ width, height: 800 });
    await expect(page.locator("#ever-si"), `Ever SI at ${width}`).toBeVisible({ visible: siOpen });
    const inn = await boardGrid(page, AGENT_BOARD);
    const seen = `signed in at ${width}: canvas ${inn.canvas}px, template "${inn.columns}"`;
    expect(inn.tracks, seen).toBe(WIDE_TRACKS);
    // …and the canvas is what put it there, rather than the container query having quietly stopped
    // matching. The couple, as above: it fails when the two merely disagree.
    expect(inn.tracks, `${seen}, threshold ${CONTAINER_THRESHOLD}px`).toBe(tracksFor(inn.canvas));
    // The seller cell is the one a buyer is actually reading, and it keeps the floor the signed-out
    // test holds. With the canvas 8px under the threshold this cell was 78px.
    expect(inn.seller, `${seen}, seller cell ${inn.seller}px`).toBeGreaterThanOrEqual(240);
  }
});

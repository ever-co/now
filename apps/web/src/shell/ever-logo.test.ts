// SPDX-License-Identifier: Apache-2.0
/**
 * The Ever logo lockup (docs/brand/ever-logo-lockup.md): the facts every Ever product shares,
 * pinned so a later edit cannot drift from them without a test saying so. The drawings are data
 * (`ever-logo-paths.ts`); what the page does with them is held in a browser by
 * `e2e/shell.spec.ts`, which measures the boxes as drawn.
 */

import { readFileSync } from "node:fs";
import path from "node:path";

import { describe, expect, it } from "vitest";

import {
  EVER_MARK,
  EVER_MARK_WIDTH,
  EVER_WORDMARK,
  FIGURE,
  LETTERS_HEIGHT,
  NOW_WORD,
  WORDMARK_BOX,
} from "./ever-logo-paths";

const SRC = path.resolve(__dirname, "..");

type Extent = { left: number; right: number; top: number; bottom: number };

/**
 * The box a path's absolute commands name, control points included. The paths here use absolute
 * M, L, H, V, C, Q and Z only, which the first assertion of every caller checks.
 */
function extent(d: string): Extent {
  expect(d, "a relative command needs a real path reader").not.toMatch(/[a-z]/);
  const box = { left: Infinity, right: -Infinity, top: Infinity, bottom: -Infinity };
  for (const [, command, args = ""] of d.matchAll(/([MLHVCQ])([^MLHVCQZ]*)/g)) {
    const numbers = (args.match(/-?\d*\.?\d+(?:e-?\d+)?/g) ?? []).map(Number);
    const xs =
      command === "H" ? numbers : command === "V" ? [] : numbers.filter((_, i) => i % 2 === 0);
    const ys =
      command === "V" ? numbers : command === "H" ? [] : numbers.filter((_, i) => i % 2 === 1);
    for (const x of xs) {
      box.left = Math.min(box.left, x);
      box.right = Math.max(box.right, x);
    }
    for (const y of ys) {
      box.top = Math.min(box.top, y);
      box.bottom = Math.max(box.bottom, y);
    }
  }
  return box;
}

/** Where the registered ring starts in the mark's path: everything before it is the letters. */
const RING = EVER_MARK.indexOf("M67.8475");

describe("the Ever lockup's drawings", () => {
  it('the "ever" letters are 15.72 units tall and sit in the middle of the wordmark box', () => {
    expect(RING).toBeGreaterThan(0);
    const letters = extent(EVER_MARK.slice(0, RING));
    // Control points count here, so a curve's handle may sit a hair outside the letter it shapes.
    expect(Math.abs(letters.top)).toBeLessThan(0.05);
    expect(Math.abs(letters.bottom - LETTERS_HEIGHT)).toBeLessThan(0.05);
    const middle = WORDMARK_BOX.top + WORDMARK_BOX.height / 2;
    expect(Math.abs(middle - LETTERS_HEIGHT / 2)).toBeLessThan(0.01);
  });

  it("the registered ring ends where the crop for a narrow bar is cut", () => {
    const ring = extent(EVER_MARK.slice(RING));
    // The ring's ink ends at 71.39; a curve's handle sits a hair outside it.
    expect(Math.abs(ring.right - 71.39)).toBeLessThan(0.1);
    // 1.2 of air after the ink, the family's rule, and the word starts after the cut.
    expect(Math.abs(EVER_MARK_WIDTH - (71.39 + 1.2))).toBeLessThan(0.02);
    expect(extent(NOW_WORD.d).left).toBeGreaterThan(EVER_MARK_WIDTH);
  });

  it('"now" is Fira Sans Light Italic at 21 units on the family\'s baseline and pen', () => {
    const word = extent(NOW_WORD.d);
    // A round letter runs from 3.045 (the x-height) to 14.49 (the overshoot under the 14.259
    // baseline): the same two numbers as in "ops", "one", "labs" and every sibling's word.
    expect(word.top).toBe(3.045);
    expect(word.bottom).toBe(14.49);
    expect(NOW_WORD.d).toMatch(/ 14\.259(?!\d)/);
    // The first letter's ink starts 4 to 5.5 units after the ring (x 75 to 76.8 in the family).
    expect(word.left).toBeGreaterThanOrEqual(75);
    expect(word.left).toBeLessThanOrEqual(76.8);
    // The drawing ends 1.2 after the ink, and the box holds the word.
    expect(NOW_WORD.width).toBeCloseTo(word.right + 1.2, 1);
    expect(word.top).toBeGreaterThanOrEqual(WORDMARK_BOX.top);
    expect(word.bottom).toBeLessThanOrEqual(WORDMARK_BOX.top + WORDMARK_BOX.height);
  });

  it("the figure is Ever's star with its gradient, 32px, one turn in 9s", () => {
    expect(FIGURE.width).toBe(40);
    expect(FIGURE.height).toBe(42);
    expect(FIGURE.size).toBe(32);
    expect(FIGURE.turnSeconds).toBe(9);
    expect(FIGURE.gradient).toEqual({
      x1: 0.807175,
      y1: 7.04867,
      x2: 40.6148,
      y2: 7.78312,
      from: "#FF1CF7",
      to: "#00F0FF",
    });
    expect(FIGURE.d.startsWith("M0.301305 30.0417")).toBe(true);
    const star = extent(FIGURE.d);
    expect(star.right).toBeLessThanOrEqual(FIGURE.width);
    expect(star.bottom).toBeLessThanOrEqual(FIGURE.height);
  });

  it("the footer's \"ever®\" is ever.co's own drawing, 18px high", () => {
    expect([EVER_WORDMARK.width, EVER_WORDMARK.height, EVER_WORDMARK.drawnHeight]).toEqual([
      111, 25, 18,
    ]);
    expect(EVER_WORDMARK.d.startsWith("M66.555,24.8")).toBe(true);
    expect(EVER_WORDMARK.registered).toMatchObject({ x: 101, y: 15 });
  });
});

describe("the Ever lockup on the page", () => {
  const css = readFileSync(path.join(SRC, "app.css"), "utf8");
  const header = readFileSync(path.join(SRC, "shell", "site-header.tsx"), "utf8");
  const footer = readFileSync(path.join(SRC, "shell", "site-footer.tsx"), "utf8");

  it("turns the figure once in 9s, and never under reduced motion", () => {
    expect(css).toMatch(
      /\.ever-turn,\s*\.ever-mark\[data-spin="true"\]\s*\{\s*animation:\s*ever-mark-spin 9s linear infinite;/,
    );
    expect(css).toMatch(/@keyframes ever-mark-spin\s*\{\s*to\s*\{\s*rotate:\s*360deg;/);
    // The sheet's one reduced-motion rule stops every animation, this one included.
    const reduced = css.slice(css.indexOf("@media (prefers-reduced-motion: reduce)"));
    expect(reduced.slice(0, 400)).toMatch(/animation:\s*none\s*!important/);
  });

  it("crops the wordmark after the ring on a narrow bar, and never drops it", () => {
    expect(css).toMatch(
      new RegExp(
        `\\.brand-word\\s*\\{\\s*width:\\s*${String(EVER_MARK_WIDTH).replace(".", "\\.")}px;`,
      ),
    );
    expect(css).not.toMatch(/\.brand-word\s*\{\s*display:\s*none;/);
  });

  it("opens the app launcher from the header's figure, beside the product's word", () => {
    const lockup = header.slice(header.indexOf('<div class="lockup">'), header.indexOf("<nav"));
    expect(lockup).toContain('<Launcher place="site" />');
    expect(lockup).toContain("<EverNowWordmark />");
  });

  it("closes the page with the Ever brand alone", () => {
    expect(footer).toContain("<EverFigure id={FOOTER_FIGURE_ID} turn />");
    expect(footer).toContain('<EverWordmark class="foot-lockup" />');
    expect(footer).not.toContain("<EverNowWordmark");
  });
});

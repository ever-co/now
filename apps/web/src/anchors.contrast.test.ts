// SPDX-License-Identifier: Apache-2.0
/**
 * The heading permalink has to be READABLE in the state a phone actually paints (ruling 3,
 * part 1 — anchors).
 *
 * ## Why this test exists rather than the axe run
 *
 * `.anchor` is `opacity: 0` at rest and revealed on hover, so on a desktop scan it is invisible
 * — and axe skips invisible elements, correctly. The only state where it is painted at rest is
 * `@media (hover: none)`, which is a touch screen. Every axe run in `e2e/a11y.spec.ts` is a
 * desktop viewport, so the one state where this text is visible is the one state never scanned.
 * That is not a gap in the axe suite so much as a thing axe cannot be asked: a media query it
 * does not match is CSS that does not apply.
 *
 * Opacity is the trap, because it COMPOSITES — `--muted` at `opacity: 0.6` over the page is
 * #9d9da4 on white, 2.70:1, under AA's 4.5:1 for text and under even the 3:1 large-text floor. So
 * the rule does not dim text below its own token: `--muted` is 6.70:1 light and 5.87:1 dark on its
 * own.
 *
 * ## What it holds
 *
 * The composited contrast of `.anchor`'s resting touch state against the page, in BOTH themes,
 * computed from the real values in `anchors.css` and `app.css` — not from numbers copied into
 * this file. So it fails if the opacity is lowered again, and it also fails if a future retune of
 * `--muted` or `--bg` drags the pair under the line, which a hard-coded expectation would miss.
 *
 * `app.css` is read, never written — it belongs to the shell, and the tokens are simply where
 * the truth about the colour lives.
 */

import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

import { describe, expect, it } from "vitest";

const read = (rel: string) => readFileSync(fileURLToPath(new URL(rel, import.meta.url)), "utf8");

/** WCAG 2.1 AA for text below the large-text threshold. */
const AA_TEXT = 4.5;

type Rgb = readonly [number, number, number];

function hex(value: string): Rgb {
  const h = value.trim().replace("#", "");
  const full =
    h.length === 3
      ? h
          .split("")
          .map((c) => c + c)
          .join("")
      : h;
  return [
    Number.parseInt(full.slice(0, 2), 16),
    Number.parseInt(full.slice(2, 4), 16),
    Number.parseInt(full.slice(4, 6), 16),
  ] as const;
}

/** WCAG relative luminance. */
function luminance([r, g, b]: Rgb): number {
  const chan = (c: number) => {
    const s = c / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * chan(r) + 0.7152 * chan(g) + 0.0722 * chan(b);
}

function contrast(a: Rgb, b: Rgb): number {
  const [x, y] = [luminance(a), luminance(b)];
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
}

/** What `opacity` actually does: composite the colour onto what is behind it. */
function composite([r, g, b]: Rgb, [br, bg_, bb]: Rgb, alpha: number): Rgb {
  const mix = (f: number, b2: number) => Math.round(f * alpha + b2 * (1 - alpha));
  return [mix(r, br), mix(g, bg_), mix(b, bb)] as const;
}

/**
 * The two colours of a `light-dark()` token in `app.css`.
 *
 * Throws rather than returns a default: a token this cannot read is a token that changed shape,
 * and silently passing on a colour nobody parsed is the failure this whole file is about.
 */
function lightDark(css: string, name: string): { light: Rgb; dark: Rgb } {
  const m = new RegExp(
    `--${name}:\\s*light-dark\\(\\s*(#[0-9a-fA-F]{3,8})\\s*,\\s*(#[0-9a-fA-F]{3,8})\\s*\\)`,
  ).exec(css);
  if (!m) throw new Error(`--${name} is not a light-dark() of two hex colours in app.css`);
  return { light: hex(m[1] as string), dark: hex(m[2] as string) };
}

/** The `opacity` `.anchor` rests at on a touch screen, from the `hover: none` block itself. */
function touchOpacity(css: string): number {
  const block = /@media\s*\(hover:\s*none\)\s*\{([\s\S]*?)\n\}/.exec(css);
  if (!block) throw new Error("anchors.css has no `@media (hover: none)` block");
  const m = /\.anchor\s*\{[^}]*?opacity:\s*([\d.]+)/.exec(block[1] as string);
  if (!m) throw new Error("the `hover: none` block does not set `.anchor { opacity }`");
  return Number.parseFloat(m[1] as string);
}

describe("the permalink on a touch screen", () => {
  const anchors = read("./anchors.css");
  const app = read("./app.css");
  const alpha = touchOpacity(anchors);
  const muted = lightDark(app, "muted");
  const bg = lightDark(app, "bg");

  it("is painted at rest — a handle a phone cannot reveal by hovering", () => {
    expect(alpha).toBeGreaterThan(0);
  });

  it.each([
    ["light", muted.light, bg.light],
    ["dark", muted.dark, bg.dark],
  ] as const)("clears AA against the page in the %s theme", (_theme, fg, page) => {
    const ratio = contrast(composite(fg, page, alpha), page);
    expect(Number(ratio.toFixed(2))).toBeGreaterThanOrEqual(AA_TEXT);
  });

  it("is the tokens' own contrast, because the text is not dimmed below its token", () => {
    // The guard on the guard: at alpha 1 the composite IS the token, so a green run above cannot
    // be a run that quietly re-derived a paler colour.
    expect(alpha).toBe(1);
    expect(composite(muted.light, bg.light, alpha)).toEqual(muted.light);
  });
});

describe("the contrast maths", () => {
  // The instrument, before it is trusted: known WCAG pairs, and the 0.6 composite it rules out.
  it("agrees with the reference ratios", () => {
    expect(contrast(hex("#000000"), hex("#ffffff"))).toBeCloseTo(21, 5);
    expect(contrast(hex("#ffffff"), hex("#ffffff"))).toBeCloseTo(1, 5);
  });

  it("reproduces the 0.6 failure it was written for", () => {
    const faded = composite(hex("#5b5b66"), hex("#ffffff"), 0.6);
    expect(Number(contrast(faded, hex("#ffffff")).toFixed(2))).toBeLessThan(AA_TEXT);
  });
});

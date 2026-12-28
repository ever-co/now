// SPDX-License-Identifier: Apache-2.0
/**
 * Design parity with the shared Ever design, measured in the browser rather than asserted in a review.
 *
 * The market and Ever's other sites are meant to read as one company (Feature 025), and since D128 the header is the
 * one every Ever site has. The port
 * copied the Ever design's palette faithfully and then applied it through the market's own, heavier vocabulary
 * — so every outlined control that the Ever design draws on a 1.25:1 hairline was drawn on `--line-strong`
 * (3.71:1), a token invented for INPUT borders. Nothing caught it, because nothing looked: no test
 * had ever read a computed border colour.
 *
 * This file looks. Every number below is either a literal lifted from the shared Ever design's stylesheet
 * or a light-theme value derived to that
 * literal's measured contrast ratio, because the Ever design has no light theme to copy and `#222228` on
 * white is a 1.24:1 line nobody can see on a button.
 *
 * ## Why the light half is here too
 *
 * A parity test that only runs in the ground state passes while the other theme rots. The light
 * values are the derived ones, and they are the half a future edit is most likely to get wrong,
 * because there is no such page to compare them against by eye.
 *
 * ## Why the screenshots are not assertions
 *
 * They are attached as artefacts, not compared to a baseline. A pixel baseline for two viewports
 * × two themes on a shell that renders live market data is a flake generator; the assertions above
 * them are the property, and the images are for a person deciding whether the property was the
 * right one.
 */

import { expect, type Page, test } from "@playwright/test";
import { postClaim, putProfile, sellerSession, uniqueHandle } from "./helpers";

/** The Ever design's dark literals, and the light values derived to their measured contrast ratio. */
const PARITY = {
  /** `--border #222228`, 1.25:1 on `#0a0a0b` — every outlined control the Ever design draws. */
  hairline: { dark: "rgb(34, 34, 40)", light: "rgb(230, 230, 234)" },
  /** `.getstarted:hover` / `.btn-ghost:hover` `#3a3a44`, 1.76:1. */
  lineHover: { dark: "rgb(58, 58, 68)", light: "rgb(194, 194, 206)" },
  /** The labelled-control rest border: the Ever design's hairline in dark, the old `--line-strong` in light. */
  control: { dark: "rgb(34, 34, 40)", light: "rgb(138, 138, 150)" },
  /** Its hover: the Ever design's `#3a3a44` in dark; in light, the Ever design's ×1.41 STEP from 3.41:1 to 4.82:1. */
  controlHover: { dark: "rgb(58, 58, 68)", light: "rgb(113, 113, 125)" },
  /** `.navitem .dropdown{background:#0c0c0f}`. */
  popover: { dark: "rgb(12, 12, 15)", light: "rgb(246, 246, 248)" },
  /** `box-shadow:0 24px 60px -12px rgba(0,0,0,.7)` — soft, deep, ringless. */
  popShadowDark: "rgba(0, 0, 0, 0.7) 0px 24px 60px -12px",
  /** `--hl #818cf8` — the Ever design colours prose links indigo in the legal document. */
  link: { dark: "rgb(129, 140, 248)", light: "rgb(79, 70, 229)" },
  /** The input border, which KEEPS `--line-strong` because there the box is the identifier. */
  inputBorder: { dark: "rgb(106, 106, 118)", light: "rgb(138, 138, 150)" },
  /** The ink, for the controls that must NOT have moved. */
  ink: { dark: "rgb(237, 237, 238)", light: "rgb(10, 10, 11)" },
  /** The page's own ground. */
  ground: { dark: "rgb(10, 10, 11)", light: "rgb(255, 255, 255)" },
  /** The manifesto's four-step prose ladder. */
  prose: {
    lead: { dark: "rgb(194, 194, 203)", light: "rgb(58, 58, 67)" },
    em: { dark: "rgb(215, 215, 223)", light: "rgb(44, 44, 52)" },
    body: { dark: "rgb(183, 183, 194)", light: "rgb(66, 66, 77)" },
    close: { dark: "rgb(202, 202, 211)", light: "rgb(53, 53, 62)" },
  },
} as const;

type Theme = "dark" | "light";

/**
 * Pins the theme by the same attribute the toggle writes, so a test never depends on the OS.
 *
 * `dark` is the ground state and the attribute is absent there by default; setting it explicitly
 * is what makes the dark half of this file a measurement rather than an assumption about the
 * machine it runs on.
 */
async function pin(page: Page, theme: Theme) {
  await page.evaluate((t) => document.documentElement.setAttribute("data-theme", t), theme);
}

/**
 * Reads a SETTLED colour, not one mid-flight.
 *
 * Every assertion below reads a computed border or text colour, and the stylesheet transitions
 * those properties (the Ever design eases every hover it declares). Read immediately after `hover()` and after
 * the theme pin, they give the interpolated value: `rgb(39, 39, 46)` a third of the way from the
 * hairline to the hover, and the DARK token on a page that has just been pinned light — the test
 * racing the animation rather than the stylesheet being wrong.
 *
 * A longer wait would make it WORSE, not better: a flake whose window is the transition duration is
 * still a flake at 300 ms on a loaded runner, and the sleep hides which. So the motion is turned
 * off instead. `app.css` has a global `prefers-reduced-motion` rule setting
 * `transition: none !important` on every element, so emulating that preference makes every colour
 * here the settled one by construction. The one test that asserts the TIMING deliberately does not
 * call this.
 */
async function settled(page: Page, theme: Theme) {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await pin(page, theme);
}

/** One computed property of the first match. */
function computed(page: Page, selector: string, property: string): Promise<string> {
  return page.evaluate(
    ([s, p]) => {
      const element = document.querySelector(s);
      if (!element) throw new Error(`no element matched ${s}`);
      return getComputedStyle(element).getPropertyValue(p);
    },
    [selector, property] as const,
  );
}

for (const theme of ["dark", "light"] as const) {
  // The header is the one every Ever site has (D128): two pills, borderless icons, and menus on a tint.
  test(`the header's buttons are Ever's two pills, and its icons have no edge (${theme})`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto("/");
    await settled(page, theme);

    // The first action: ink on the page's ground, 36px high, fully round.
    expect(await computed(page, ".getstarted", "background-color")).toBe(PARITY.ink[theme]);
    expect(await computed(page, ".getstarted", "color")).toBe(PARITY.ground[theme]);
    // The second: a hairline and nothing in it, one shade darker under the pointer.
    expect(await computed(page, ".session-in", "background-color")).toBe("rgba(0, 0, 0, 0)");
    expect(await computed(page, ".session-in", "border-top-color")).toBe(PARITY.lineHover[theme]);
    await page.locator(".session-in").hover();
    expect(await computed(page, ".session-in", "border-top-color")).toBe(PARITY.inputBorder[theme]);
    for (const pill of [".getstarted", ".session-in"]) {
      const box = await page.locator(pill).boundingBox();
      expect(Math.round(box?.height ?? 0), pill).toBe(36);
      const radius = Number.parseFloat(await computed(page, pill, "border-top-left-radius"));
      expect(radius, `${pill} is a pill`).toBeGreaterThanOrEqual(18);
    }

    const icon = ".nav-right .nav-icon";
    expect(await computed(page, icon, "border-top-width")).toBe("0px");
    expect(await computed(page, icon, "background-color")).toBe("rgba(0, 0, 0, 0)");
    await page.locator(icon).first().hover();
    expect(await computed(page, icon, "color")).toBe(PARITY.ink[theme]);
    expect(await computed(page, icon, "background-color")).not.toBe("rgba(0, 0, 0, 0)");
  });

  test(`the header eases its hovers (${theme})`, async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto("/");
    await pin(page, theme);
    expect(await computed(page, ".nav-flat", "transition-duration")).toBe("0.15s, 0.15s");
    expect(await computed(page, ".nav-icon", "transition-duration")).toBe("0.15s, 0.15s");
    expect(await computed(page, ".pill", "transition-duration")).toBe("0.15s, 0.15s, 0.15s");
    expect(await computed(page, ".chev", "transition-duration")).toBe("0.2s");
  });

  test(`a secondary button sits on the labelled-control hairline (${theme})`, async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto("/tags");
    await settled(page, theme);

    // `.tag-filter button` is the market's secondary button: in the `.btn` family, and NOT one of
    // the five that override to `--accent`. The Ever design draws its twin (`.btn-ghost`) on `--border`.
    const button = ".tag-filter button";
    expect(await computed(page, button, "border-top-color")).toBe(PARITY.control[theme]);
    await page.locator(button).hover();
    expect(await computed(page, button, "border-top-color")).toBe(PARITY.controlHover[theme]);

    // The input beside it KEEPS `--line-strong`: there the boundary is the only thing saying a
    // control is there, which is exactly when WCAG 1.4.11 applies. This is the control that proves
    // the change was scoped rather than a blanket find-and-replace.
    expect(await computed(page, ".tag-filter input", "border-top-color")).toBe(
      PARITY.inputBorder[theme],
    );
  });

  test(`chips hover one shade off the hairline, never to full ink (${theme})`, async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto("/about");
    await settled(page, theme);
    const chip = page.locator(".meta-ctas a").first();
    await expect(chip).toBeVisible();
    await chip.hover();
    expect(await computed(page, ".meta-ctas a", "border-top-color")).toBe(PARITY.lineHover[theme]);
  });

  test(`the section dropdown is the Ever design's popover: its own ground, soft shadow, no ring (${theme})`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto("/");
    await settled(page, theme);
    expect(await computed(page, ".navitem .dropdown", "background-color")).toBe(
      PARITY.popover[theme],
    );
    const shadow = await computed(page, ".navitem .dropdown", "box-shadow");
    // The ring is the thing that must be gone: `0 0 0 1px <colour>` outside a 1px border reads as
    // a 2px edge, and the Ever design draws one.
    expect(shadow).not.toContain("0px 0px 0px 1px");
    if (theme === "dark") expect(shadow).toBe(PARITY.popShadowDark);
  });

  test(`a card's edge is its own 1px border and nothing outside it (${theme})`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto("/stats");
    await settled(page, theme);
    await expect(page.locator(".stat-tile").first()).toBeVisible();
    expect(await computed(page, ".stat-tile", "border-top-color")).toBe(PARITY.hairline[theme]);
    // In dark the ring was a SECOND hairline outside the first. `--shadow-1` is now none there.
    if (theme === "dark") {
      const card = await computed(page, ".stat-tile", "box-shadow");
      // Chrome serialises `0 0 #0000` as a transparent zero-size shadow, not as `none` — so this
      // asserts the string it actually reports AND, separately, the ring shape that must be gone.
      expect(card).not.toContain("0px 0px 0px 1px");
      expect(card).toBe("rgba(0, 0, 0, 0) 0px 0px 0px 0px");
    }
  });

  test(`the placeholder ink is light enough to read (${theme})`, async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto("/");
    await settled(page, theme);
    // It clears 3:1 on --surface, which the Ever design's own faint glyph does not have to.
    const faint = await page.evaluate(() =>
      getComputedStyle(document.documentElement).getPropertyValue("--faint").trim(),
    );
    expect(faint).toContain(theme === "dark" ? "#6f6f7a" : "#8b8b95");
  });

  test(`the manifesto's prose is the Ever design's four-step ladder, not one dimmed colour (${theme})`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto("/manifesto");
    await settled(page, theme);
    expect(await computed(page, ".mf-lead p", "color")).toBe(PARITY.prose.lead[theme]);
    expect(await computed(page, ".mf-lead em", "color")).toBe(PARITY.prose.em[theme]);
    expect(await computed(page, ".mf-t", "color")).toBe(PARITY.prose.body[theme]);
    expect(await computed(page, ".mf-closeline", "color")).toBe(PARITY.prose.close[theme]);
  });

  test(`the manifesto's CTA is the Ever design's 50px marketing button, not a form control (${theme})`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto("/manifesto");
    await settled(page, theme);
    const primary = page.locator(".mf-cta .btn-primary");
    await expect(primary).toBeVisible();
    const box = await primary.boundingBox();
    // 12px padding + 15px × 1.6 label + 1px borders.
    expect(Math.round(box?.height ?? 0)).toBe(50);
    expect(await computed(page, ".mf-cta .btn-primary", "border-radius")).toBe("10px");
    expect(await computed(page, ".mf-cta .btn-primary", "font-size")).toBe("15px");
    // The ghost gets the Ever design's hairline and its faint fill — the market's borderless `.btn-quiet` had
    // no edge at all at this scale, so the pair read as one button and a label beside it.
    expect(await computed(page, ".mf-cta .btn-quiet", "border-top-color")).toBe(
      PARITY.hairline[theme],
    );
  });

  test(`the legal drafts colour prose links indigo, and only there (${theme})`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto("/dpa");
    await settled(page, theme);
    const anchor = page.locator("main.page-prose.legal p a").first();
    await expect(anchor).toBeVisible();
    expect(await anchor.evaluate((a) => getComputedStyle(a).color)).toBe(PARITY.link[theme]);
    // The control: the closing chips on the same page are NOT prose links and must stay ink.
    const chip = page.locator("main.page-prose.legal a.chip").first();
    await expect(chip).toBeVisible();
    expect(await chip.evaluate((a) => getComputedStyle(a).color)).toBe(PARITY.ink[theme]);
  });
}

test("body runs at the Ever design's rhythm and headings share the body's metric-matched stack", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/");
  // `body{line-height:1.6}` — 16px × 1.6.
  expect(await computed(page, "body", "line-height")).toBe("25.6px");
  // FR-004: the swap must not be a layout shift. `--font-serif` spelled the
  // stack out a second time WITHOUT the metric-matched fallback face, so every h1/h2/h3, the
  // avatar, the rank mark and every stat value painted their first frame at system-ui metrics.
  const heading = await computed(page, "h1", "font-family");
  expect(heading).toContain("Geist Sans Fallback");
  expect(heading).toBe(await computed(page, "body", "font-family"));
});

/**
 * The states a person would actually look at, captured as artefacts.
 *
 * Seeded rather than borrowed from whatever the board happens to hold: a badge only renders on an
 * agent's row, and a screenshot of a board that had no agent in it would show nothing and still
 * pass.
 */
test("the header, the buttons, the badges and a board row, both widths, both themes", async ({
  page,
}) => {
  const tag = uniqueHandle("parity");
  const agent = uniqueHandle("pagent");
  const human = uniqueHandle("phuman");
  await sellerSession(agent);
  await sellerSession(human);
  await putProfile(agent, { kind: "agent", display_name: "Parity Agent" });
  await postClaim({ seller: agent, tag, amountMinor: 2_400, market: "agent" });
  await postClaim({ seller: human, tag, amountMinor: 1_200, market: "human" });

  for (const [width, height] of [
    [1440, 900],
    [390, 844],
  ] as const) {
    for (const theme of ["dark", "light"] as const) {
      const at = `${width}-${theme}`;
      await page.setViewportSize({ width, height });

      await page.goto("/");
      await settled(page, theme);
      await page
        .locator("header.site-head")
        .screenshot({ path: `test-results/parity/header-${at}.png` });

      await page.goto("/manifesto");
      await settled(page, theme);
      await page.locator(".mf-cta").screenshot({ path: `test-results/parity/buttons-${at}.png` });

      await page.goto(`/tag/${tag}?market=agent`);
      await settled(page, theme);
      const row = page.locator(`.board-row[data-handle="${agent}"]`);
      await expect(row).toBeVisible();
      await row.screenshot({ path: `test-results/parity/board-row-${at}.png` });
    }
  }
});

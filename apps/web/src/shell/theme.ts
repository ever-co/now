// SPDX-License-Identifier: Apache-2.0
/**
 * The theme and frame-state contract between pieces of code that cannot import each other: the
 * pre-paint script inlined into `<head>` (built here), the plain scripts that run after paint
 * (`shell.js` on every page, `app-shell.js` and `ask.js` where they are needed), and the
 * stylesheets' attribute selectors. All of them read the same keys and write the same attributes
 * on `<html>`; this module is the one place their names are spelled, and `theme.test.ts` pins the
 * scripts to it so none can drift.
 *
 * ## Dark by default, light by choice
 *
 * Feature 025: the market wears the shared Ever design's palette, and the Ever design is dark for everyone, so dark is
 * the ground state here: the server writes `data-theme="dark"` on `<html>`. What needs a script is
 * the PIN: a visitor who chose light, or asked for their system's setting, must get it before the
 * first paint, or the page flashes dark first, and an external file cannot beat the paint.
 *
 * ## Why the app frame's geometry rides the same script
 *
 * A person who collapsed the sidebar, closed Ever SI, dragged it wider or moved the app launcher
 * has changed the frame (ruling D128). If that were applied after paint, the page would jump once
 * per page view. So the stored state is copied onto `<html>` before paint too, on desktop only: on
 * a phone the sidebar is a drawer and Ever SI a full-screen sheet, and neither survives a
 * navigation.
 *
 * It is ONE string of space-separated words ({@link FRAME_WORDS}), copied as it is into
 * `data-frame` and matched with `[data-frame~="..."]`: a new piece of frame state costs a selector
 * and no byte of the inline script.
 */

/** `localStorage`: the chosen theme, "light" | "dark" | "system". Absent = dark (Feature 025). */
export const THEME_KEY = "ever-theme";
/** `localStorage`: the app frame's state, as the words of {@link FRAME_WORDS} joined by spaces. */
export const FRAME_KEY = "ever-frame";
/** `localStorage`: how wide Ever SI is, in CSS pixels. */
export const SI_WIDTH_KEY = "ever-si-w";
/** `sessionStorage`: this tab's Ever SI conversation, so it survives going to another page. */
export const SI_LOG_KEY = "ever-si-log";
/**
 * `localStorage`: a question typed into a page's prompt, on its way to Ever SI. It is taken out
 * the moment Ever SI opens with it. Storage and not the address, because an address is written
 * into server logs and a question never is (ruling D107).
 */
export const ASK_KEY = "ever-now-ask";

/**
 * Every word `data-frame` may hold. Absent means the default: sidebar open, Ever SI open where the
 * window has room for it (`SI_OPEN_QUERY`), the launcher in the sidebar.
 */
export const FRAME_WORDS = [
  "side-closed",
  "si-open",
  "si-closed",
  "launcher-header",
  "launcher-rail",
] as const;

/** The width the resize handle may set, in CSS pixels; never more than half the window either. */
export const SI_MIN_PX = 320;
export const SI_MAX_PX = 640;

/** Where the sidebar becomes a column; below it, it is a drawer and Ever SI a full-screen sheet. */
export const DESKTOP_QUERY = "(min-width: 64em)";
/** Where Ever SI is open until the person says otherwise. */
export const SI_OPEN_QUERY = "(min-width: 85em)";

export type Theme = "light" | "dark";
/** What a person can choose: one of the two, or whatever their system says. */
export type ThemeChoice = Theme | "system";

/**
 * The theme a document should show, given what is stored. The system's preference counts only for
 * a person who asked for it: with nothing stored, dark is the ground state (see above).
 */
export function resolveTheme(stored: string | null | undefined, prefersDark: boolean): Theme {
  if (stored === "system") return prefersDark ? "dark" : "light";
  return stored === "light" ? "light" : "dark";
}

/** What is stored, as a choice the preferences page can show. */
export function themeChoice(stored: string | null | undefined): ThemeChoice {
  return stored === "light" || stored === "system" ? stored : "dark";
}

/** The other one: what the header's button switches to. "System" is chosen on the preferences page. */
export function nextTheme(current: Theme): Theme {
  return current === "dark" ? "light" : "dark";
}

/**
 * A stored width, or `null` when it is not a number inside the allowed range. `null` rather than
 * a clamped value: a corrupt or hostile entry must fall back to the default, not to the nearest
 * edge of the range.
 */
export function siWidthOf(stored: unknown): number | null {
  const width = typeof stored === "string" || typeof stored === "number" ? Number(stored) : NaN;
  if (!Number.isFinite(width)) return null;
  if (width < SI_MIN_PX || width > SI_MAX_PX) return null;
  return Math.round(width);
}

/** The inline script's byte ceiling. It runs before paint on every page; every byte is on the critical path. */
export const PRE_PAINT_BUDGET_BYTES = 512;

/**
 * The script inlined into `<head>` on every page, before the stylesheet.
 *
 * Written as one expression of plain ES5 so it needs no build step and runs in anything that
 * renders the page. `data-js` is set FIRST and outside the `try`, so the stylesheet can hide
 * controls that only work with a script even when storage is unavailable (private mode, a
 * blocked origin) — a theme toggle that does nothing is worse than no toggle.
 */
export function prePaintScript(): string {
  return (
    "(function(){var d=document.documentElement,m=matchMedia;d.setAttribute('data-js','');try{" +
    `var s=localStorage,t=s.getItem('${THEME_KEY}');` +
    "if(t==='system')t=m('(prefers-color-scheme:light)').matches?'light':'';" +
    "if(t==='light')d.setAttribute('data-theme',t);" +
    `if(m('${DESKTOP_QUERY}').matches){` +
    `d.setAttribute('data-frame',s.getItem('${FRAME_KEY}')||'');` +
    `var w=+s.getItem('${SI_WIDTH_KEY}');` +
    `if(w>=${SI_MIN_PX}&&w<=${SI_MAX_PX})d.style.setProperty('--si-w',w+'px')}` +
    "}catch(e){}})();"
  );
}

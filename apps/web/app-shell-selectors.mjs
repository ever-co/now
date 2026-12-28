// SPDX-License-Identifier: Apache-2.0
/**
 * Which selectors in a stylesheet reach for the app frame: the one question three gates ask about
 * "a signed-out page carries none of the assistant's weight" (ruling D105) and "none of the app's"
 * (ruling D128), answered once.
 *
 * ## Why this module exists
 *
 * The app frame's rules (the sidebar, Ever SI, the page's bar) live in `src/shell/app-shell.css`,
 * which only a signed-in page is given. Three checks hold that in place, each reading a different
 * artefact: the build gate (`tools/check-css-inline.mjs`, every built sheet), the raw-HTML gate
 * (`e2e/shell.spec.ts`, the `<style>` blocks a signed-out response inlines) and the CSSOM gate
 * (`e2e/flow-dead-ends.spec.ts`, what the browser actually parsed). Three copies of a pattern would
 * be three definitions.
 *
 * ## What counts as reaching for the frame
 *
 * A selector (one member of a selector list, `@media` bodies included) that names one of the
 * frame's own elements:
 *
 * - `.app-side`, `.app-bar`, `.app-rail`, `.app-title`, `.app-foot` and anything under those names,
 * - `.side-*`, the sidebar's pieces; `.si` and `.si-*`, Ever SI's,
 * - `.drawer-backdrop`, `.phone-only` and `.desk-only`, which only its markup uses,
 * - `#ever-si` and `#si-text`, and any `[data-si-*]`, `[data-side-*]`, `[data-frame]` or
 *   `[data-launcher-rail]` hook.
 *
 * What a page says about ITSELF inside the app is not that. The home page's opening shrinks when
 * the sidebar is beside it, and that rule belongs to the page: `.shell:has(> .app-side) .hero`.
 * So {@link IN_THE_APP}, whole and at the start of a selector, is read as "in the app" and only
 * what follows it is judged. `body:has(.app-side) .x` or a bare `.app-side` stays a stray: a
 * pattern of exemptions gets widened by accident.
 *
 * ## Why the selector is normalised before it is compared
 *
 * One rule reaches the gates spelled two ways: `:has(> .app-side)` in the source and in the CSSOM,
 * `:has(>.app-side)` in the minified build. {@link normaliseSelector} folds exactly such
 * differences (whitespace around combinators, commas and parentheses, and quotes around a plain
 * attribute value) and nothing that changes what a selector matches.
 *
 * Plain JavaScript for the reason `css-inline.mjs` is: a Node tool with no build step imports it,
 * and the e2e specs import the same file rather than a transcription of it.
 */

/**
 * The frame's own elements, by class, id or hook attribute. Tested against a selector whose
 * attribute brackets have been reduced to their names, so a quoted value can never supply a match
 * (`a[href="#ever-si"]` names no element of the frame).
 */
const FRAME_CLASS_OR_ID =
  /\.(?:(?:app-(?:side|bar|rail|title|foot)|side|si)(?:-[\w-]+)?|drawer-backdrop|(?:phone|desk)-only)(?![\w-])|#(?:ever-si|si-text)(?![\w-])/;
const FRAME_HOOK = /\[data-(?:(?:si|side)-[\w-]+|frame|launcher-rail)\]/;

/** How a page's own sheet says "when I am inside the app", in normalised form. */
export const IN_THE_APP = ".shell:has(>.app-side)";

/**
 * One selector, spelled the way every gate agrees on.
 *
 * @param {string} selector
 * @returns {string}
 */
export function normaliseSelector(selector) {
  return selector
    .replace(/\s+/g, " ")
    .replace(/\s*([>+~,])\s*/g, "$1")
    .replace(/\(\s+/g, "(")
    .replace(/\s+\)/g, ")")
    .replace(/\[\s*([\w-]+)\s*([~|^$*]?=)\s*(["'])([\w-]*)\3\s*\]/g, "[$1$2$4]")
    .trim();
}

/**
 * Every rule prelude in `css` that is a selector list, in order — `@media`, `@supports` and every
 * other at-rule prelude skipped, the rules nested inside them included.
 *
 * A walk rather than a regex because the three artefacts disagree about everything a regex would
 * lean on: the build has no whitespace, the CSSOM has newlines and indentation, and the source has
 * comments that discuss selectors in prose. Comments are dropped, a quoted string is copied through
 * whole so a brace or a semicolon inside it is not structure, and a prelude is whatever came since
 * the last `{`, `}` or `;`.
 *
 * @param {string} css
 * @returns {string[]}
 */
function selectorPreludes(css) {
  const preludes = [];
  let buffer = "";
  for (let i = 0; i < css.length; i++) {
    const char = css[i];
    if (char === "/" && css[i + 1] === "*") {
      const end = css.indexOf("*/", i + 2);
      i = end === -1 ? css.length : end + 1;
      continue;
    }
    if (char === '"' || char === "'") {
      let j = i + 1;
      while (j < css.length && css[j] !== char) {
        if (css[j] === "\\") j++;
        j++;
      }
      buffer += css.slice(i, j + 1);
      i = j;
      continue;
    }
    if (char === "{") {
      const prelude = buffer.trim();
      if (prelude !== "" && !prelude.startsWith("@")) preludes.push(prelude);
      buffer = "";
    } else if (char === "}" || char === ";") {
      buffer = "";
    } else {
      buffer += char;
    }
  }
  return preludes;
}

/**
 * A selector list split into its members at the top level only — `:is(a, b)` is one member.
 *
 * @param {string} list
 * @returns {string[]}
 */
function selectorMembers(list) {
  const members = [];
  let depth = 0;
  let quote = "";
  let start = 0;
  for (let i = 0; i < list.length; i++) {
    const char = list[i];
    if (quote !== "") {
      if (char === "\\") i++;
      else if (char === quote) quote = "";
      continue;
    }
    if (char === '"' || char === "'") quote = char;
    else if (char === "(" || char === "[") depth++;
    else if (char === ")" || char === "]") depth--;
    else if (char === "," && depth === 0) {
      members.push(list.slice(start, i));
      start = i + 1;
    }
  }
  members.push(list.slice(start));
  return members.map((member) => member.trim()).filter((member) => member !== "");
}

/**
 * Whether one normalised selector names an element of the frame.
 *
 * @param {string} selector
 * @returns {boolean}
 */
function namesTheFrame(selector) {
  // Attribute brackets reduced to their NAME, so neither a quoted value nor the value of a state
  // attribute can supply a match, and a hook attribute is still seen by name.
  const bare = selector.replace(/\[\s*([\w-]+)[^\]]*\]/g, "[$1]");
  return FRAME_CLASS_OR_ID.test(bare) || FRAME_HOOK.test(bare);
}

/**
 * Every distinct selector in `css` that reaches for the assistant panel, minus the shell's exact
 * presence guards — normalised, in the order they first appear.
 *
 * Empty for a sheet a signed-out reader may load. Non-empty for `assistant.css`, which is the
 * known-dirty control each caller checks before it believes an empty answer anywhere else.
 *
 * @param {string} css a stylesheet: source, minified build output, or a CSSOM `cssText`
 * @returns {string[]}
 */
export function appSelectorsIn(css) {
  const found = new Set();
  for (const prelude of selectorPreludes(css)) {
    for (const member of selectorMembers(prelude)) {
      const selector = normaliseSelector(member);
      const judged = selector.startsWith(`${IN_THE_APP} `)
        ? selector.slice(IN_THE_APP.length + 1)
        : selector;
      if (namesTheFrame(judged)) found.add(selector);
    }
  }
  return [...found];
}

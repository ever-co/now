// SPDX-License-Identifier: Apache-2.0
/**
 * Types for `./app-shell-selectors.mjs`.
 *
 * Plain JavaScript for the reason `css-inline.mjs` is: `tools/check-css-inline.mjs` runs under
 * plain Node with no build step, and the e2e specs import the same implementation rather than a
 * second copy of the pattern that could drift from it.
 */

/** How a page's own sheet says "when I am inside the app", in normalised form. */
export const IN_THE_APP: string;

/**
 * One selector spelled the way the source, the minified build and the CSSOM all agree on:
 * whitespace around combinators, commas and parentheses folded, and quotes around a plain
 * attribute value dropped. The descendant combinator survives.
 */
export function normaliseSelector(selector: string): string;

/**
 * Every distinct selector in a stylesheet that names one of the app frame's elements: the sidebar,
 * the page's bar, the launcher's rail or Ever SI. What a page says about itself behind
 * {@link IN_THE_APP} is not one. Normalised, in first-seen order.
 */
export function appSelectorsIn(css: string): string[];

// SPDX-License-Identifier: Apache-2.0
/**
 * Types for `./head-rules.mjs`.
 *
 * Plain JavaScript for the same reason `site-origin.mjs` and `origin-digest.mjs` are: `serve.mjs`
 * runs under plain Node with no build step, and the rule has to be applied by the very process
 * that knows the response status.
 */

/**
 * Drops every `<link rel="canonical">` unless the response is a 200 (spec 016 FR-028).
 *
 * A 200 is returned unchanged, byte for byte.
 */
export function canonicalOnlyOn200(html: string, status: number): string;

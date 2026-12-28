// SPDX-License-Identifier: Apache-2.0
/**
 * Types for `./origin-digest.mjs`.
 *
 * Plain JavaScript for the same reason `site-origin.mjs` is: `serve.mjs` runs under plain Node
 * with no build step and prints this value at boot, so it has to be able to import the module the
 * tests assert against rather than a transcription of it.
 */

/**
 * Sixteen hex characters identifying a NORMALISED origin — FR-078's configuration digest.
 *
 * The Rust half is `ever_now_core::web_origin::origin_digest`, and the two are held level by
 * `tests/fixtures/origin-vectors.json`.
 */
export function originDigest(origin: string): string;

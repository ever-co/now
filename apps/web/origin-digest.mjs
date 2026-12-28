// SPDX-License-Identifier: Apache-2.0
/**
 * The configuration digest FR-078 asks both runtimes to bind.
 *
 * ## Why it is here and not in `site-origin.mjs`
 *
 * `site-origin.mjs` is imported by the browser bundle — every `rel=canonical` and the JSON-LD
 * projection are built from it — and a `node:crypto` import at its top would take the client build
 * down. The digest is a boot-time fact about a SERVER process, printed once by `serve.mjs`, so it
 * lives beside it rather than inside the module the browser also loads.
 *
 * ## What it is for
 *
 * Spec 016 FR-078 requires that `EVER_NOW_WEB_URL` be the sole public-origin input in both Rust and
 * Node, and that the two runtimes "bind the same configuration digest". Without one, "the API and
 * the web server agree about which deployment this is" is unfalsifiable from the outside: both
 * print a hostname they each derived their own way. With one, two processes that resolved the same
 * origin print the same sixteen characters and two that did not are different at a glance — which
 * is the state an operator actually needs to see, because a web pod serving `now-dev` canonicals
 * beside an API minting `now-stage` magic links is a silent, entirely plausible misconfiguration.
 *
 * The Rust half is `ever_now_core::web_origin::origin_digest`, and the two are held level by
 * `tests/fixtures/origin-vectors.json`: every accepted vector states the digest, and both
 * `crates/core/tests/origin_vectors.rs` and `apps/web/src/origin-vectors.ssr.test.tsx` assert it.
 *
 * Computed over the NORMALISED origin, deliberately: a trailing slash is not a different
 * deployment, so it must not be a different digest.
 */

import { createHash } from "node:crypto";

/**
 * Sixteen hex characters identifying a normalised origin.
 *
 * Short enough to read out of a log line beside the origin it describes, long enough that two real
 * deployments will not collide. An identity marker, not a security boundary — nothing authorises
 * anything on the strength of it.
 *
 * @param {string} origin A NORMALISED origin, as `normaliseOrigin` returns.
 * @returns {string}
 */
export function originDigest(origin) {
  return createHash("sha256").update(origin, "utf8").digest("hex").slice(0, 16);
}

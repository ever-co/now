// SPDX-License-Identifier: Apache-2.0
/**
 * The app's door onto the one public origin - `../site-origin.mjs`.
 *
 * ## Why this is a re-export and not the implementation
 *
 * Three consumers need the origin and they do not share a runtime:
 *
 *  1. the app itself - every `rel=canonical`, the JSON-LD projection, all three sitemaps,
 *     `/llms.txt`, `/docs/mcp`, both `og:image` pointers - which Vite bundles;
 *  2. `serve.mjs`, which states the sitemap's absolute URL in `robots.txt`;
 *  3. `profile-markdown.mjs`, the markdown twin an agent fetches, whose closing instruction points
 *     at `/docs/api` and `/docs/how-it-works` absolutely.
 *
 * The last two are plain Node with no build step and cannot import TypeScript. The rule that
 * follows is already written down in `profile-markdown.d.mts`: *"a parity test that checked a
 * second copy ... would prove nothing about the bytes an agent fetches"*. So the implementation
 * lives in one `.mjs`, typed by one `.d.mts`, and this file is the `~/site-origin` specifier the
 * app imports it under - there is no transcription and nothing for a parity test to hold level.
 *
 * Everything about *what* it decides, and why `EVER_NOW_WEB_URL` is the input, is documented at the
 * top of `../site-origin.mjs`. Held by `site-origin.test.ts`,
 * `tools/check-canonical-origin.mjs` and `e2e/canonical-origin.spec.ts`.
 */

export type { OriginResult } from "../site-origin.mjs";
export {
  DEFAULT_ORIGIN,
  HOME_VAR,
  normaliseOrigin,
  ORIGIN_VAR,
  profilePath,
  resolveHome,
  resolveOrigin,
  siteHost,
  siteOrigin,
  siteUrl,
} from "../site-origin.mjs";

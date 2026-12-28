// SPDX-License-Identifier: Apache-2.0
import { redirect } from "@solidjs/router";

import { resolveHome } from "~/site-origin";

/**
 * `/home` — the Ever Now wordmark's destination, resolved at request time.
 *
 * ## Why a redirect rather than an `href` on the mark
 *
 * A click on the logo always goes back to the ever.co home page,
 * while this site's own root is reached by its crumb (`/ now`). The destination is therefore a
 * DIFFERENT property, and writing the apex into the shell as a scheme-qualified literal is exactly what
 * `tools/check-canonical-origin.mjs` refuses — for a good reason, written in its own header: when
 * the market moved off the apex, twenty-seven files kept naming it, every URL kept
 * resolving, nothing 404'd, and the only symptom was that crawlers and agents were being sent to
 * somebody else's site. That checker grants no exemptions, deliberately, "an allowlist is the hole
 * every checker like this eventually dies through" — and evading its regex with a concatenated
 * string would be the same hole with extra steps.
 *
 * So the origin stays configuration, like every other public origin in this app.
 *
 * ## Why not read it in the shell directly
 *
 * `app.tsx` hydrates. `siteOrigin()` is only ever called from server-only routes here — the
 * sitemaps, `llms.txt`, the JSON-LD — never from the shell, and that is not an accident: reading
 * `process.env` at module scope in a component that also runs in the browser either throws there or
 * renders one value on the server and a different one on the client, which is a hydration mismatch
 * on the most-clicked element on the page. Routing through a server route keeps the resolution
 * where the rest of this app already keeps it.
 *
 * The mark therefore carries a same-origin `href="/home"`: present in the first byte of HTML, no
 * Suspense, nothing to arrive late. The cost is one redirect hop on click, which no reader sees.
 *
 * ## What it resolves to
 *
 * `EVER_NOW_HOME_URL`, per environment, falling back to `DEFAULT_ORIGIN` (a local stack) when unset —
 * so a developer running one box gets a link that stays on their box rather than one that silently
 * leaves for production. 308 rather than 302: the method is preserved and the answer is cacheable,
 * and this mapping does not change between requests within an environment.
 */
export function GET() {
  return redirect(resolveHome(), 308);
}

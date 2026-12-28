// SPDX-License-Identifier: Apache-2.0
import { redirect } from "@solidjs/router";
import type { APIEvent } from "@solidjs/start/server";

import { profilePath } from "~/site-origin";

/**
 * `/t/{handle}` → **301** → `/@{handle}`.
 *
 * The market moved to the root: `now.ever.co/<handle>` is the ruled home (pages-and-ia.md, IA
 * principle 1 — the profile is the centre of gravity). URLs already in the wild must not break —
 * bookmarks, links minted in the seeded-corpus era, agents that learned the `/t/` shape — so the
 * old namespace answers permanently instead of 404ing, and 301 (not 302) is what lets crawlers
 * transfer each URL's accumulated standing to the root.
 *
 * The page is `/@{handle}` (`profilePath`), and the 301 lands there in one
 * hop — never on the bare `/{handle}`, which `EVER_NOW_BARE_HANDLE_PAGES` may already answer 404.
 *
 * A `GET` export (the same API-route idiom as `llms.txt.ts`) rather than a page component: a
 * redirect thrown through a `query`/`preload` is flattened to 302 by the router on the server
 * (`@solidjs/router` data layer hardcodes it), while a `Response` returned here is served with
 * its status intact. `redirect()` from `@solidjs/router` builds exactly that Response.
 *
 * The markdown lanes of the old namespace — `/t/{handle}.md` and `Accept: text/markdown` — are
 * 301'd by `serve.mjs`, which intercepts them before the SSR handler ever runs.
 */
export function GET(event: APIEvent) {
  // The router hands over the segment still percent-encoded and `profilePath` encodes, so decode it
  // once first: `/t/%77ren` lands on `/@wren`, not on `/@%2577ren`.
  const raw = event.params.handle ?? "";
  let handle = raw;
  try {
    handle = decodeURIComponent(raw);
  } catch {
    // A malformed escape is no handle either way; the `@` page answers it with the plain 404.
  }
  return redirect(profilePath(handle), 301);
}

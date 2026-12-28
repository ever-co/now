// SPDX-License-Identifier: Apache-2.0
import type { APIEvent } from "@solidjs/start/server";
import { escapeXml } from "~/meta-format";
import { siteOrigin } from "~/site-origin";
import { PROFILE_SITEMAP_CHUNK, profileSitemapChunks } from "~/sitemap-chunks";

/**
 * `/sitemap.xml` — a sitemap INDEX, not a URL list, from day 0.
 *
 * Doc 06 §11 is explicit that the index-file path must exist from the start: the protocol caps a
 * single sitemap at 50k URLs, the corpus is measured at 100k+, and retrofitting an index means
 * every search console re-learns the site's shape at the worst possible moment. Starting as an
 * index costs one extra file now and nothing later.
 *
 * That bet is what makes today's change additive. The daily archive and the profile chunks join
 * as two more `<sitemap>` entries — the file's own comment promised exactly this, calling profile
 * sitemaps "a later milestone", and the milestone is 016 FR-074.
 *
 * # Why this one reads from upstream
 *
 * The protocol forbids nesting an index inside an index, so this file cannot delegate: it must
 * name every `/sitemap-profiles/{n}.xml` child itself, and therefore must know how many chunks
 * exist. `GET /v1/profiles/published` answers that in the same breath as the rows, counted through
 * the same eligibility clause — a `total` computed by a different rule than the rows is precisely
 * how an index comes to advertise a chunk that answers 404.
 *
 * # An upstream failure costs the profile children and nothing else
 *
 * The static and tag and daily children are the site's whole discovery spine and are known
 * without asking anyone. So a failed count degrades to "no profile children this hour" rather
 * than to a 503 for the index — the sitemap protocol treats a child that is not listed as one
 * that was not updated, never as one whose URLs should be dropped. The child routes themselves
 * answer 503 on the same failure, because there the alternative would be an empty `<urlset>`,
 * which CAN deindex.
 */

// Same env seam as the children beside it: an API route only ever runs server-side.
const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

/**
 * Built per request rather than once at import, because the origin is a fact about the
 * DEPLOYMENT and one image serves prod, stage and dev. A module-scope constant would bake
 * whichever environment happened to import the module first — which, for a build, is none of
 * them.
 *
 * Takes the chunk numbers rather than fetching them, so the document's shape can be asserted
 * against a corpus of 0, 1 and 10 chunks without a server anywhere near the test.
 */
export function body(profileChunks: readonly number[] = []): string {
  const origin = siteOrigin();
  const children = [
    "/sitemap-static.xml",
    "/sitemap-tags.xml",
    "/sitemap-daily.xml",
    ...profileChunks.map((n) => `/sitemap-profiles/${n}.xml`),
  ];
  const entries = children
    .map((path) => `  <sitemap><loc>${escapeXml(`${origin}${path}`)}</loc></sitemap>`)
    .join("\n");
  return `<?xml version="1.0" encoding="UTF-8"?>
<sitemapindex xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
${entries}
</sitemapindex>
`;
}

/** How many profile chunks upstream says exist, or none if it cannot say. */
async function profileChunks(): Promise<number[]> {
  try {
    // `limit=1` because only the count is wanted; asking for a full chunk to read one number
    // would move 10,000 handles per index request.
    const response = await fetch(`${API}/v1/profiles/published?limit=1`, {
      headers: { accept: "application/json" },
    });
    if (!response.ok) return [];
    const { total } = (await response.json()) as { total?: number };
    // Divided by the size the CHILD ROUTE offsets by, which is this constant — not by the
    // `chunk` the response also carries. The two must be the same number, and the honest place
    // to enforce that is a test that reads the Rust source (`sitemap-chunks.test.ts`), not a
    // runtime negotiation the child route cannot join: it has to know its offset before it can
    // make a request, so it could never learn the size from the answer to one.
    return profileSitemapChunks(total ?? 0, PROFILE_SITEMAP_CHUNK);
  } catch {
    // A refused connection is the same situation as a 500 and gets the same answer. Caught
    // rather than thrown because the index's other three children must survive it.
    return [];
  }
}

export async function GET(_event: APIEvent) {
  return new Response(body(await profileChunks()), {
    headers: {
      "content-type": "application/xml; charset=utf-8",
      "cache-control": "public, max-age=0, s-maxage=3600, must-revalidate",
    },
  });
}

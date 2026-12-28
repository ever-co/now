// SPDX-License-Identifier: Apache-2.0
import type { APIEvent } from "@solidjs/start/server";

import { MARKETS } from "~/board-format";
import { escapeXml } from "~/meta-format";
import { siteOrigin } from "~/site-origin";

/**
 * `/sitemap-tags.xml` — every tag board with at least one claim today.
 *
 * Built from the API's tag index (`GET /v1/tags`), the same source the `/tags` page renders from:
 * a sitemap listing tags the index does not know about would send crawlers to empty boards. The
 * 500 cap is the API's own maximum; when the active-tag population outgrows it, this file splits
 * into chunks under the sitemap index — which is exactly why /sitemap.xml is an index already.
 */

// Same env seam as server/board.ts — this module is an API route, so it only ever runs
// server-side and may read process.env directly.
const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

/** One row of the tag index, exactly as the API sends it. */
type TagRow = {
  tag: string;
  claims_today: number;
  paid_today_minor: number;
};

export async function GET(_event: APIEvent) {
  // The tag index counts one market at a time, so a tag only agents (or only
  // teams) hold rank on today is in that market's read alone: ask every market, and list each tag
  // once. The URL is the tag's one canonical board, never a `?market=` variant (spec 032: a Teams
  // view is a query variant of the same board, and adds no sitemap entry of its own).
  const responses = await Promise.all(
    MARKETS.map((market) =>
      fetch(`${API}/v1/tags?limit=500&market=${market}`, {
        headers: { accept: "application/json" },
      }),
    ),
  );
  if (responses.some((response) => !response.ok)) {
    // 503, not an empty urlset: a crawler that reads an empty sitemap may deindex every tag
    // board, and "please retry" is the truthful description of an upstream failure.
    return new Response("upstream unavailable", { status: 503 });
  }
  const reads = await Promise.all(
    responses.map(async (response) => ((await response.json()) as { tags: TagRow[] }).tags),
  );
  const seen = new Set<string>();
  const tags = reads.flat().filter((row) => !seen.has(row.tag) && seen.add(row.tag));

  // Two encoding layers, in order: the URL layer (percent-encoding, so a slug can never break
  // the path) and then the XML layer (entity-escaping, so the URL can never break the document).
  const origin = siteOrigin();
  const urls = tags
    .map((row) => `${origin}/tag/${encodeURIComponent(row.tag)}`)
    .map((loc) => `  <url><loc>${escapeXml(loc)}</loc></url>`)
    .join("\n");

  const body = `<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
${urls}
</urlset>
`;

  return new Response(body, {
    headers: {
      "content-type": "application/xml; charset=utf-8",
      // Shorter than the static sitemap: the tag population changes with every first claim of
      // the day, and a fresh tag board should be crawlable within minutes, not tomorrow.
      "cache-control": "public, max-age=0, s-maxage=300, must-revalidate",
    },
  });
}

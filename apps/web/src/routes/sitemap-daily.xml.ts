// SPDX-License-Identifier: Apache-2.0
import type { APIEvent } from "@solidjs/start/server";

import { utcDayOf } from "~/board-format";
import { escapeXml } from "~/meta-format";
import { siteOrigin } from "~/site-origin";

/**
 * `/sitemap-daily.xml` — every CLOSED day board (016 FR-074).
 *
 * # The archive said its own purpose and nothing told a crawler it existed
 *
 * `routes/daily/[date].tsx` states it in as many words — *"the archive exists to be indexed"* —
 * and `daily/index.tsx` calls itself *"what makes the archive discoverable — by people and by
 * crawlers"*. Neither was in any sitemap: the index emitted exactly two children, static and tags,
 * and its own comment said profile and archive sitemaps were "a later milestone".
 *
 * # Today is excluded, deliberately
 *
 * `/v1/days` lists days that have claims, and the CURRENT day is still moving: its board changes
 * with every claim until the UTC rollover. FR-074 says *closed* daily archives, and the reason is
 * the one that matters to a crawler — an entry whose content changes under it teaches the wrong
 * crawl rate for every other entry beside it. `/daily/index.tsx` adds today back for the human
 * spine, which is the opposite need and the right call there.
 *
 * # One file, until it is not
 *
 * The protocol caps a child at 50,000 URLs and this is one URL per day the market has traded, so
 * the cap is roughly 137 years away. It is named without a chunk suffix for that reason, and the
 * index it is listed in is already an index — which is exactly what makes adding
 * `sitemap-daily-2.xml` later an additive change rather than a migration.
 *
 * `lastmod` is omitted rather than invented: FR-075 requires an authoritative watermark or
 * nothing, and `sitemap-static.xml.ts` documents the same choice. A closed day board is immutable
 * anyway, so the honest `lastmod` would be the day itself — which tells a crawler nothing it
 * cannot read from the URL.
 */

// Same env seam as the tags sitemap beside it: an API route only ever runs server-side.
const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

export async function GET(_event: APIEvent) {
  const response = await fetch(`${API}/v1/days`, { headers: { accept: "application/json" } });
  if (!response.ok) {
    // 503, never an empty urlset. A crawler that reads an empty sitemap may deindex every day
    // board in it, and "please retry" is the truthful description of an upstream failure — the
    // same reasoning `sitemap-tags.xml.ts` records.
    return new Response("upstream unavailable", { status: 503 });
  }
  const { days } = (await response.json()) as { days: string[] };

  const today = utcDayOf(new Date());
  const origin = siteOrigin();
  const urls = days
    .filter((day) => day !== today)
    .map((day) => `${origin}/daily/${encodeURIComponent(day)}`)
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
      // A day joins this list once, at the rollover, and never changes afterwards — so an hour is
      // ample. Shorter than the static sitemap's day and longer than the tag sitemap's five
      // minutes, which is the shape of how often each actually moves.
      "cache-control": "public, max-age=0, s-maxage=3600, must-revalidate",
    },
  });
}

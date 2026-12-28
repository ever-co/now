// SPDX-License-Identifier: Apache-2.0
import type { APIEvent } from "@solidjs/start/server";

import { escapeXml } from "~/meta-format";
import { profilePath, siteOrigin } from "~/site-origin";
import { PROFILE_SITEMAP_CHUNK } from "~/sitemap-chunks";

/**
 * `/sitemap-profiles/{n}.xml` — the seller pages, in deterministic chunks (016 FR-074, 018
 * FR-081/FR-082).
 *
 * # The dead end this closes
 *
 * `now.ever.co/{handle}` is the ruled centre of gravity and the thing a seller pays rank to be found
 * through. **No search engine was ever told one exists** — the sitemap index emitted exactly two
 * children, static and tags, and its own comment called profile sitemaps "a later milestone".
 *
 * A seller with a profile card and no listing is the sharp case: they sit on no board, so no crawl
 * path reaches them at all, while their dashboard tells them to share the address.
 *
 * # Why the chunk is in the URL from the first day
 *
 * 018 FR-082 rules chunks of at most 10,000 URLs at 100,000 eligible profiles. Shipping one
 * `sitemap-profiles.xml` and splitting it later would move every URL between files, and a search
 * console re-learns the site's shape when that happens — the same reasoning that made
 * `/sitemap.xml` an index from day 0 rather than a URL list. Chunk 1 exists now and chunk 2 costs
 * nothing.
 *
 * The chunk rides in a path segment rather than in the filename because a route parameter only
 * spans a whole segment: `sitemap-profiles[chunk].xml.ts` compiles to the literal path
 * `/sitemap-profiles:chunk.xml`, which `@solidjs/start`'s API router percent-encodes into a static
 * route and never matches. Written this way, `{n}.xml` IS the parameter — extension and all.
 *
 * # A chunk that is not there answers 404, never an empty document
 *
 * A crawler that reads an empty `<urlset>` may drop every URL it previously learned from that
 * file. So an out-of-range chunk is `404` (this address does not exist) and an upstream failure is
 * `503` (ask again) — the two truthful answers, and neither of them is silence.
 *
 * `lastmod` is omitted rather than invented (FR-075, and `sitemap-static.xml.ts` records the same
 * choice): there is no authoritative watermark for a profile's last change, and a made-up one is
 * worse than none — it teaches a crawler a rhythm the site does not have.
 */

// Same env seam as the sitemaps beside it: an API route only ever runs server-side.
const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

export async function GET(event: APIEvent) {
  // `/sitemap-profiles/1.xml` → the parameter is the whole segment, extension included.
  const asked = String(event.params.chunk ?? "");
  const digits = asked.endsWith(".xml") ? asked.slice(0, -".xml".length) : "";
  // Anything that is not `{positive integer}.xml` is a 404 rather than chunk 1: `0.xml`,
  // `01.xml`, `abc.xml` and a bare `1` are stale or invented addresses, and answering them with
  // real content would mint an endless supply of duplicate sitemaps for the same URLs.
  if (!/^[1-9]\d*$/.test(digits)) {
    return new Response("no such sitemap chunk", { status: 404 });
  }
  const chunk = Number.parseInt(digits, 10);

  const query = new URLSearchParams({
    limit: String(PROFILE_SITEMAP_CHUNK),
    skip: String((chunk - 1) * PROFILE_SITEMAP_CHUNK),
  });
  const response = await fetch(`${API}/v1/profiles/published?${query}`, {
    headers: { accept: "application/json" },
  });
  if (!response.ok) {
    return new Response("upstream unavailable", { status: 503 });
  }
  const { handles } = (await response.json()) as { handles: string[] };
  if (handles.length === 0) {
    return new Response("no such sitemap chunk", { status: 404 });
  }

  // Two encoding layers in order, as the tags sitemap does: the URL layer so a handle can never
  // break the path, then the XML layer so the URL can never break the document.
  const origin = siteOrigin();
  const urls = handles
    .map((handle) => `${origin}${profilePath(handle)}`)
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
      // An hour: a new seller should be crawlable the same day, and the set changes whenever
      // somebody writes their first card or lists their first hour.
      "cache-control": "public, max-age=0, s-maxage=3600, must-revalidate",
    },
  });
}

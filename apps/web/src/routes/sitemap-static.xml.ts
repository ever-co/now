// SPDX-License-Identifier: Apache-2.0
import type { APIEvent } from "@solidjs/start/server";

import { escapeXml } from "~/meta-format";
import { siteOrigin } from "~/site-origin";

/**
 * `/sitemap-static.xml` — the fixed public pages.
 *
 * `/tos`, `/aup`, `/refunds`, `/privacy`, `/cookies`, `/dpa`, `/subprocessors` and `/security`
 * are deliberately ABSENT: all are drafts carrying a robots `noindex` until the text
 * is approved (D112 binding constraint 3 keeps that gate through its text updates), and a
 * sitemap that advertises pages whose own meta refuses indexing is telling crawlers two
 * contradictory things. They join this list in the same commit that removes their noindex.
 * `/start` is absent for the `/login` reason: a door is nobody's search result.
 *
 * No `<lastmod>`: an accurate lastmod is the recrawl signal, and for these routes the
 * honest modification time (a deploy timestamp) is not tracked yet — an invented date is worse
 * than none. It gets added when the build can state it truthfully. Spec 016 FR-075 says the same
 * thing normatively — a `lastmod` "MUST come from an authoritative content or snapshot watermark;
 * an unknown value MUST be omitted, never fabricated from crawl or generation time" — so the
 * omission here is the requirement being met, not a gap. `sitemap.ssr.test.tsx` holds it shut
 * against the next person who reaches for `new Date()`.
 *
 * ## Every entry states its own canonical, and only the self-canonical ones are advertised
 *
 * `/today` renders the home board and points `rel=canonical` at `/`. Listing it here anyway would
 * have the sitemap advertise two addresses for one page while the page itself says they are one:
 * `/sitemap-static.xml` carrying `<origin>/today` while `GET /today` answers canonical
 * `<origin>/`. FR-076 rules it out: sitemaps "MUST omit query duplicates, aliases, redirects,
 * current-day aliases selected against indexing …".
 *
 * The alias is kept in the table rather than deleted from it, and the exclusion is computed from
 * the canonical each page actually declares. A deleted line teaches nobody: the next person adding
 * a second door onto an existing page would re-add it. A row whose `canonical` differs from its
 * `path` says what it is and is skipped for a stated reason.
 */
const PAGES = [
  { path: "/", canonical: "/" },
  // The alias. Same component as `/`, same content, canonical `/` — so it is a door, not a page,
  // and a crawler is told about it by the link that leads there, not by this file.
  { path: "/today", canonical: "/" },
  { path: "/hire", canonical: "/hire" },
  { path: "/tags", canonical: "/tags" },
  { path: "/daily", canonical: "/daily" },
  { path: "/about", canonical: "/about" },
  { path: "/stats", canonical: "/stats" },
  { path: "/docs", canonical: "/docs" },
  { path: "/docs/how-it-works", canonical: "/docs/how-it-works" },
  { path: "/docs/api", canonical: "/docs/api" },
  { path: "/docs/mcp", canonical: "/docs/mcp" },
  { path: "/sell", canonical: "/sell" },
  // Its own page under its own canonical, and deliberately so: `/sell/tags` is the same rows under
  // a seller's framing, with its own title, description and disclosure sentence.
  // Two self-canonical URLs are two pages; that is what makes this one eligible and
  // `/today` not.
  { path: "/sell/tags", canonical: "/sell/tags" },
  { path: "/pricing", canonical: "/pricing" },
  { path: "/manifesto", canonical: "/manifesto" },
] as const;

/**
 * The paths this file advertises: the ones that are their own canonical address.
 *
 * Exported for `sitemap.ssr.test.tsx`, which asserts both directions — that every entry here is
 * self-canonical, and that a row which is NOT (there is exactly one) never reaches the document.
 */
export const INDEXABLE_STATIC_PAGES: readonly string[] = PAGES.filter(
  (page) => page.canonical === page.path,
).map((page) => page.path);

/** The aliases deliberately withheld, so "nothing was dropped by accident" is checkable. */
export const ALIASED_STATIC_PAGES: readonly string[] = PAGES.filter(
  (page) => page.canonical !== page.path,
).map((page) => page.path);

/**
 * Built per request rather than once at import: the origin is a fact about the DEPLOYMENT and
 * one image serves prod, stage and dev, so a module-scope constant would bake the wrong host
 * into all three.
 */
export function body(): string {
  const origin = siteOrigin();
  return `<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
${INDEXABLE_STATIC_PAGES.map((path) => `  <url><loc>${escapeXml(`${origin}${path}`)}</loc></url>`).join("\n")}
</urlset>
`;
}

export function GET(_event: APIEvent) {
  return new Response(body(), {
    headers: {
      "content-type": "application/xml; charset=utf-8",
      "cache-control": "public, max-age=0, s-maxage=3600, must-revalidate",
    },
  });
}

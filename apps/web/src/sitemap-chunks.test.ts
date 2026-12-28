// SPDX-License-Identifier: Apache-2.0
/**
 * The sitemap chunk size is written down twice, and the two copies must be the same number.
 *
 * ## Why this test exists
 *
 * `/sitemap.xml` divides the eligible-profile `total` by [`PROFILE_SITEMAP_CHUNK`] to decide how
 * many `/sitemap-profiles/{n}.xml` children to name. `/sitemap-profiles/{n}.xml` multiplies by the
 * same constant to decide which rows are chunk `n`. And `crates/api/src/search.rs` clamps `limit`
 * to that size and publishes it back in the response's `chunk` field.
 *
 * It cannot be negotiated at runtime, because the child route has to know its offset BEFORE it can
 * make a request — so it could never learn the size from the answer to one. That leaves a copy,
 * and a copy is a thing that goes stale. This one goes stale in a shape nothing else would catch:
 *
 *  - If the API's clamp SHRANK (say to 5,000) and the web constant did not, the index would name
 *    `ceil(total / 10000)` children while each child returned only 5,000 rows — and every handle
 *    in the second half of every chunk would silently vanish from the sitemap. Nothing errors.
 *    Every file still parses. 018 FR-082's "cover each eligible canonical exactly once" is simply
 *    untrue, and the only way to notice is to count a live document.
 *  - If it GREW, the index would name too few children and the tail of the corpus would never be
 *    advertised at all.
 *
 * So the Rust file is READ — never written — the way `dashboard-payout-countries.test.ts` reads
 * `config.rs` and `anchors.contrast.test.ts` reads `app.css`: the truth lives where the behaviour
 * lives, and the test goes and looks at it instead of holding a second copy of the answer.
 */

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, it } from "vitest";

import { PROFILE_SITEMAP_CHUNK, profileSitemapChunks } from "./sitemap-chunks";

const HERE = dirname(fileURLToPath(import.meta.url));
const SEARCH_RS = join(HERE, "..", "..", "..", "crates", "api", "src", "search.rs");

/** Rust writes ten thousand as `10_000`; the separator is not part of the number. */
function rustNumber(text: string): number {
  return Number.parseInt(text.replaceAll("_", ""), 10);
}

describe("the profile sitemap chunk size", () => {
  const source = readFileSync(SEARCH_RS, "utf8");

  it("is the number the API clamps `limit` to", () => {
    // The control: the file really was read and really is the route's source. Without it, a
    // renamed or moved file would make every regex below match nothing, and "found no
    // disagreement" would be indistinguishable from "found nothing".
    expect(source).toContain("pub async fn published_profiles");

    const clamp = source.match(/query\.limit\.clamp\(1,\s*([\d_]+)\)/);
    expect(clamp?.[1], "search.rs no longer clamps the published limit").toBeTruthy();
    expect(rustNumber(clamp?.[1] ?? "")).toBe(PROFILE_SITEMAP_CHUNK);
  });

  it("is the number the API publishes back as `chunk`", () => {
    // The field the docs promise integrators. A response that states one size while the route
    // serves another is worse than saying nothing, because it is believed.
    const published = source.match(/"chunk":\s*([\d_]+)/);
    expect(published?.[1], "search.rs no longer publishes a chunk size").toBeTruthy();
    expect(rustNumber(published?.[1] ?? "")).toBe(PROFILE_SITEMAP_CHUNK);
  });

  it("is the default a caller gets when it asks for no limit", () => {
    const fallback = source.match(/fn default_published_limit\(\)\s*->\s*i64\s*\{\s*([\d_]+)/);
    expect(fallback?.[1], "search.rs no longer defaults the published limit").toBeTruthy();
    expect(rustNumber(fallback?.[1] ?? "")).toBe(PROFILE_SITEMAP_CHUNK);
  });

  it("is what the index actually divides by", () => {
    // Ties the constant to the behaviour rather than to itself: one more profile than a full
    // chunk is the boundary where a wrong divisor first shows.
    expect(profileSitemapChunks(PROFILE_SITEMAP_CHUNK)).toEqual([1]);
    expect(profileSitemapChunks(PROFILE_SITEMAP_CHUNK + 1)).toEqual([1, 2]);
  });
});

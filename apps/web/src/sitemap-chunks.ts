// SPDX-License-Identifier: Apache-2.0
/**
 * How the profile corpus is cut into sitemap children — the arithmetic, by itself, so it can be
 * tested without a server (016 FR-074, 018 FR-081/FR-082).
 *
 * The sitemap protocol forbids nesting one `<sitemapindex>` inside another, so `/sitemap.xml` has
 * to name every `/sitemap-profiles/{n}.xml` child itself. That makes "how many chunks are there"
 * a number the index must know before it can emit a byte, and makes an off-by-one here visible to
 * Google as a child that answers 404 — which is reported against the whole suite, not just the
 * one file.
 */

/**
 * 018 FR-082's chunk size.
 *
 * The API states the same number in its `chunk` field, and it has to: the index divides `total`
 * by this to decide how many children to name, and the child route offsets by this to decide
 * which rows are chunk `n`. If the two ever differed, the tail of the corpus would be advertised
 * twice or not at all — so `sitemap-chunks.test.ts` reads the Rust source and fails when they
 * drift, which is the only check that can catch it before a crawler does.
 *
 * It is not negotiated at runtime, because it cannot be: the child route must know its offset
 * before it makes a request, so it could never learn the size from the answer to one.
 */
export const PROFILE_SITEMAP_CHUNK = 10_000;

/**
 * The sitemap protocol's cap on children in one index. Reaching it would need 500 million
 * eligible profiles; it is here so a corrupt `total` cannot make this function emit an unbounded
 * document, not because the corpus is expected to approach it.
 */
const MAX_CHILDREN = 50_000;

/**
 * The chunk numbers a sitemap index should advertise for `total` eligible profiles.
 *
 * One-based, because the chunk number is part of a public URL and `/sitemap-profiles/0.xml` reads
 * as a mistake to every human who sees it. Empty for an empty corpus: a sitemap index with no
 * profile children is honest, whereas advertising `1.xml` when there is nothing in it produces
 * either an empty `<urlset>` (which can deindex) or a 404 (which reports as broken).
 */
export function profileSitemapChunks(total: number, size = PROFILE_SITEMAP_CHUNK): number[] {
  // A non-finite or negative total is a broken upstream answer, not a corpus of zero — but the
  // safe rendering of both is the same: advertise no profile children this hour. An index that
  // omits a child does not deindex its URLs; it just does not refresh them.
  if (!Number.isFinite(total) || total <= 0) return [];
  const per = Number.isFinite(size) && size >= 1 ? Math.floor(size) : PROFILE_SITEMAP_CHUNK;
  const count = Math.min(Math.ceil(total / per), MAX_CHILDREN);
  return Array.from({ length: count }, (_, i) => i + 1);
}

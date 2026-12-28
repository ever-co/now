// SPDX-License-Identifier: Apache-2.0
/**
 * Types for `./board-filter.mjs`.
 *
 * Plain JavaScript for the reason `site-origin.mjs` and `head-rules.mjs` are: `serve.mjs` answers a
 * non-canonical filtered request `308` before the app renders, runs under plain Node with no build
 * step, and must read the filter with the very function the app reads it with.
 */

/** The five facets, in the canonical order of the filter string. */
export const FACETS: readonly ["billing", "operated_by", "rate", "run", "starts"];

/** One of the five facets. */
export type Facet = (typeof FACETS)[number];

export const RUN: readonly ["operated", "automated"];
export const RATE: readonly ["lt25", "25-50", "50-100", "100-plus"];
export const STARTS: readonly ["24h", "7d"];
export const BILLING: readonly ["per_member", "team_rate"];

/** A closed value longer than this once trimmed, in UTF-8 bytes, is refused. */
export const MAX_TOKEN: number;

/** The longest RAW closed value, padding included, in UTF-8 bytes. */
export const MAX_RAW_TOKEN: number;

/** The longest host `operated_by` may name. */
export const MAX_OPERATOR_HOST: number;

/** The most text `operated_by` reads, in UTF-8 bytes once trimmed: a link's own limit. */
export const MAX_OPERATOR_TEXT: number;

/** Rust's `str::trim`: Unicode White_Space, which is not JavaScript's `trim`. */
export function trim(text: string): string;

/**
 * A link's host as "operated by" reads it, and its port (`""` for the scheme's own) — the one parse
 * behind the card's line and the filter's key — or `null` when the text names no host.
 */
export function linkHost(input: string): { readonly host: string; readonly port: string } | null;

/** Whether a host is a bidi domain name — one the web leaves to the API rather than deciding. */
export function isBidiHost(host: string): boolean;

/** The host "operated by" is keyed on, or `null` when the text names no operator. */
export function operatorHost(input: string): string | null;

/** Whether a query parameter's name is one of the five facets. */
export function isFacet(name: string): name is Facet;

/** The canonical set of facet values on one board request — absent facets are not keys. */
export type BoardFilter = Readonly<Partial<Record<Facet, string>>>;

/** The filter a query's pairs name, canonicalised, or the index of the pair it was refused at. */
export function parseFilter(
  pairs: readonly (readonly [string, string])[],
):
  | { readonly ok: true; readonly filter: BoardFilter }
  | { readonly ok: false; readonly at: number };

/** The set facets as `[name, value]`, in the canonical order. */
export function filterPairs(filter: BoardFilter): [Facet, string][];

/** The canonical filter string: `name=value` joined by `&` in the fixed order; `""` for none. */
export function canonicalFilter(filter: BoardFilter): string;

/**
 * The canonical form of a filtered request's query (`""` or `?…`), or `null` when the request is
 * answered as it is: no facet named, a refused value, or already canonical.
 */
export function canonicalSearch(search: string): string | null;

/**
 * Where a request for a board page (`/`, `/today`, `/tag/{slug}`, a trailing slash allowed) is
 * answered `308`: the same path with `canonicalSearch`'s query — or `null` to answer it there.
 */
export function filterRedirect(pathname: string, search: string): string | null;

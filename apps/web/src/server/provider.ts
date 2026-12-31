// SPDX-License-Identifier: Apache-2.0
/**
 * Server-only provider data: the public page behind `now.ever.co/{handle}` for a seller workspace
 * that lists its sellers (spec 046).
 *
 * Talks to the Rust API like every module beside it, and carries no credential: this is a public
 * read, the same for everyone.
 */

import type { ProviderListing, ProviderOffer, ProviderSeller } from "../provider/view";

const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

/**
 * The only keys a provider read may carry into the page: exactly the keys of its types.
 *
 * The same second wall `~/server/profile` keeps, and for its reason: the route serializes what its
 * loader returns into the HTML it streams, rendered or not. The API sends nothing private here —
 * `crates/api/tests/roster_import.rs` holds the key set — and a key it adds later reaches the page
 * when the type learns it, not before.
 */
const PROVIDER_KEYS = [
  "handle",
  "name",
  "href",
  "counts",
  "sellers",
  "per_kind",
  "next",
] as const satisfies readonly (keyof ProviderListing)[];

const SELLER_KEYS = [
  "handle",
  "display_name",
  "tagline",
  "kind",
  "badges",
  "avatar_url",
  "offer",
  "href",
] as const satisfies readonly (keyof ProviderSeller)[];

const OFFER_KEYS = [
  "mode",
  "list_price_minor",
  "standard_price_minor",
  "floor_minor",
  "block_nanos",
  "currency",
  "paused",
] as const satisfies readonly (keyof ProviderOffer)[];

/** Compiles only while a list names every key of its type: a new field cannot be silently dropped. */
type Exhaustive<T, K extends readonly PropertyKey[]> =
  Exclude<keyof T, K[number]> extends never ? true : never;
const _exhaustive: [
  Exhaustive<ProviderListing, typeof PROVIDER_KEYS>,
  Exhaustive<ProviderSeller, typeof SELLER_KEYS>,
  Exhaustive<ProviderOffer, typeof OFFER_KEYS>,
] = [true, true, true];
void _exhaustive;

const only = (value: object, keys: readonly string[]): Record<string, unknown> =>
  Object.fromEntries(Object.entries(value).filter(([key]) => keys.includes(key)));

/** A listed seller cut to the keys its types name. `/hire` lists sellers through it too. */
export function publicSeller(seller: ProviderSeller): ProviderSeller {
  const row = only(seller, SELLER_KEYS);
  row.offer = seller.offer ? only(seller.offer, OFFER_KEYS) : null;
  return row as ProviderSeller;
}

/** A provider payload cut to the keys its types name, seller by seller. */
export function publicProvider(payload: ProviderListing): ProviderListing {
  const page = only(payload, PROVIDER_KEYS);
  page.sellers = (Array.isArray(payload.sellers) ? payload.sellers : []).map(publicSeller);
  return page as ProviderListing;
}

/**
 * The provider's page at a handle, or `null` when the handle is not one — a seller's, nobody's, or
 * a provider whose page is not public. `null` means exactly that: the API answered 404.
 *
 * Any other failure THROWS, as `profileForSeller` does and for its reason. This read decides what
 * a page says: answering `null` for an API that could not be reached rendered a 200 "Handle
 * claimed" placeholder at a provider's address — a page that says "its owner has not opened their
 * market yet" about a provider listing thirty-eight sellers, indexed as such. An unreachable API
 * is the page's unreachable state, never a different page.
 *
 * It is asked only for a handle with no market and no card (the route's loader sees to that), so
 * a seller's page never waits on it and can never be taken down by it.
 */
export async function providerFor(handle: string): Promise<ProviderListing | null> {
  const response = await fetch(`${API}/v1/providers/${encodeURIComponent(handle)}`, {
    headers: { accept: "application/json" },
  });
  if (response.status === 404) return null;
  if (!response.ok) {
    throw new Error(`providers: upstream returned ${response.status}`);
  }
  return publicProvider((await response.json()) as ProviderListing);
}

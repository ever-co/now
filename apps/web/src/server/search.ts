// SPDX-License-Identifier: Apache-2.0
/**
 * Server-only read of the bounded public lookup — `GET /v1/search`.
 *
 * # Why the page does not call the API from the browser
 *
 * FR001: every embed and every discovery surface begins as useful semantic HTML with no JavaScript
 * dependency. A search that fetched from the client would be a page whose whole content is missing
 * for a reader with no script, for a text browser, and for the agents this product is explicitly
 * built for. The form is a plain GET, the server does the read, and the results are in the first
 * byte.
 *
 * The header's autocomplete is the one browser caller, and it is an enhancement over that form,
 * never a replacement: it asks `GET /v1/search?q=…&limit=6` through this origin (`/v1/` is proxied
 * to the API, `api-proxy-paths.mjs`) and reads the same shape as {@link SearchResults}.
 *
 * # Nothing here records the query either
 *
 * The API keeps no record of what anybody searched for (`crates/api/src/search.rs` says why, and
 * FR015 forbids the table until two gates open). This layer must not undo that by logging it
 * on the way past: an upstream failure is reported by STATUS, never by echoing `q` into a message
 * that a server log then keeps.
 */

import { refusalText } from "./refusal-text";

const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

/** One matched seller, exactly the public projection the API returns. */
export type SearchSeller = {
  readonly handle: string;
  readonly display_name: string | null;
  readonly tagline: string | null;
  /** `human`, `agent` or `team` — the disclosure travels into every projection, results included. */
  readonly kind: string;
  /**
   * The matching tags this seller holds rank on today (unscoped boards), in the order of the
   * answer's `tags`: why a seller found through a tag is in the list. Empty for a seller found by
   * name who holds none of them. Optional: an API older than this web build does not send it.
   */
  readonly tags?: readonly string[];
};

/** One matched tag. */
export type SearchTag = {
  readonly tag: string;
  /**
   * Ranks held on the tag today across its unscoped boards, every market: Humans, Agents and
   * Teams together, so more than any one board of `/tag/{tag}` lists — which is why that page's
   * empty board names the boards that do hold rank. Optional: an API older than this web build
   * does not send it.
   */
  readonly claims_today?: number;
};

/**
 * What `GET /v1/search` answers.
 *
 * Sellers rank exact, then prefix (handle, then display name), then contains (three characters or
 * more), then the sellers ranked today on a matching tag; tags rank exact, then prefix, then
 * contains. Alphabetical within each group. At most `limit` of each kind.
 */
export type SearchResults = {
  readonly query: string;
  readonly sellers: readonly SearchSeller[];
  readonly tags: readonly SearchTag[];
  /** How many of each kind the answer was cut at: 1 to 25, 25 by default. */
  readonly limit: number;
  /** How it matched, in the API's own words — the page shows this rather than inventing a claim. */
  readonly matching: string;
  readonly bounded: boolean;
};

/** What the page renders when the lookup could not run, or was refused. */
export type SearchOutcome =
  | { readonly state: "results"; readonly results: SearchResults }
  | { readonly state: "refused"; readonly why: string }
  | { readonly state: "unavailable" };

/**
 * Runs one lookup.
 *
 * Never throws for a refusal or an outage: this is a page, and a reader who typed something is
 * owed a sentence rather than a 500. `refused` carries the API's own message, which names the rule
 * (too long, empty) and — deliberately — never quotes the query back.
 */
export async function lookUp(q: string, limit?: number): Promise<SearchOutcome> {
  const trimmed = q.trim();
  if (trimmed === "") return { state: "refused", why: "" };
  let response: Response;
  try {
    const cut = limit === undefined ? "" : `&limit=${limit}`;
    response = await fetch(`${API}/v1/search?q=${encodeURIComponent(trimmed)}${cut}`, {
      headers: { accept: "application/json" },
    });
  } catch {
    // The query is deliberately absent from anything this branch could log.
    return { state: "unavailable" };
  }
  if (response.status === 422) {
    // Unwrapped like the dashboard's, and this is the one with the widest audience: it renders
    // to a SIGNED-OUT reader on a public page.
    return { state: "refused", why: refusalText(await response.text(), response.status) };
  }
  if (!response.ok) return { state: "unavailable" };
  return { state: "results", results: (await response.json()) as SearchResults };
}

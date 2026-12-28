// SPDX-License-Identifier: Apache-2.0
/**
 * Server-only tag-index data.
 *
 * Talks to the Rust API rather than to Postgres directly, for the same reason `board.ts` does:
 * the API owns the query and its plan; a second query path would be a second thing to keep fast
 * and correct. Field names are snake_case because that is the wire contract of `/v1/tags`.
 */

import type { Market } from "~/board-format";

const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

/**
 * One tag as `/v1/tags` sends it: the tag's unscoped board in ONE market, the board
 * `/tag/{slug}?market=…` shows, so every figure here is the one that page states (the
 * index that added both markets and every locale, and "plumbing 3" sat beside a
 * tag page listing two).
 */
export type TagRow = {
  /** The tag slug — also the board's URL segment (`/tag/{slug}`). */
  readonly tag: string;
  /** Ranks held on the board today, one per seller (a top-up adds to a rank, not a second one). */
  readonly claims_today: number;
  /** Paid onto the board today, minor units. The index's ordering: busiest is money, not count. */
  readonly paid_today_minor: number;
  /**
   * The board's leader's standing today, minor units: the price of first place on the board the
   * row links to.
   *
   * A seller's price signal, and not `paid_today_minor` above it: that field is what everybody
   * together spent on the board (how big the market is), while this is what the one holder they
   * would have to beat is standing on. See `TagRow::top_today_minor` in `crates/plugins/ranks`,
   * which owns the definition.
   */
  readonly top_today_minor: number;
  /**
   * Time sold, in seconds, summed over the sellers ranked on this board today: each seller's
   * lifetime settled, unrefunded time with FR-041's exclusion applied (a sale to the seller's own
   * linked account is not time sold), before D10's cap. The figure the boards'
   * `totals.seconds_sold` counts, over these sellers' lifetimes.
   *
   * Optional: an API older than this web build does not send it.
   */
  readonly seconds_sold?: number;
  /** The same seconds under D10's cap: the sum of the board rows' `seconds_counted`. */
  readonly seconds_counted?: number;
  /**
   * Earned, minor units, summed over the same sellers: each one's lifetime counted earnings (the
   * board rows' `earned_counted_minor`, FR-041's partition). Optional for the same reason.
   */
  readonly earned_minor?: number;
};

export type TagIndex = {
  readonly tags: readonly TagRow[];
  /** The market whose boards the rows count, echoed by the API; absent from an older one. */
  readonly market?: Market;
  /**
   * How many tags carry a claim today — the whole population, not `tags.length`.
   *
   * The API computes it independently of the limit for one reason: a page that derives its total
   * from the rows it received can only ever say "100 of 100", so a market with two thousand live
   * tags describes itself as a hundred-tag one. The count is the API's because the API is the only
   * party that can see past the page.
   */
  readonly total: number;
};

/** The busiest tags in one market's index (humans by default), and the population they came from. */
export async function tagIndex(limit: number, market: Market = "human"): Promise<TagIndex> {
  const response = await fetch(`${API}/v1/tags?limit=${limit}&market=${market}`, {
    headers: { accept: "application/json" },
  });
  if (!response.ok) {
    throw new Error(`tag index: upstream returned ${response.status}`);
  }
  return (await response.json()) as TagIndex;
}

/** One alphabetical page of the A–Z grid, with the cursor that reaches the page after it. */
export type TagPage = {
  readonly rows: readonly TagRow[];
  /** The population, as `TagIndex.total`. */
  readonly total: number;
  /** Cursor for the next page, or `null` when this page is the last one. */
  readonly next: string | null;
};

/**
 * Splits an over-fetch into the page that renders and the cursor that follows it.
 *
 * The caller asks the API for one row MORE than the page shows, and that extra row is the only
 * honest evidence a next page exists. The obvious alternative — "the page came back full, so offer
 * Next" — is a coin flip that lands wrong every time the population is an exact multiple of the
 * page size, and the visitor pays for it with an empty page at the end of the index.
 *
 * Pure, and separate from the fetch, so the boundary arithmetic is testable without a server.
 */
export function splitPage(fetched: readonly TagRow[], size: number): Omit<TagPage, "total"> {
  const rows = fetched.slice(0, size);
  const last = rows[rows.length - 1];
  return { rows, next: fetched.length > size && last ? last.tag : null };
}

/**
 * One alphabetical page of one market's tag index (humans by default), starting strictly after
 * `after` (`""` = from the top).
 *
 * Keyset rather than a page number: the cursor is a tag name, so a link deep in the index stays
 * valid as tags are minted around it, and the query cost does not grow with how far in the reader
 * has walked.
 */
export async function tagPage(
  after: string,
  size: number,
  market: Market = "human",
): Promise<TagPage> {
  const response = await fetch(
    `${API}/v1/tags?order=name&limit=${size + 1}&after=${encodeURIComponent(after)}&market=${market}`,
    { headers: { accept: "application/json" } },
  );
  if (!response.ok) {
    throw new Error(`tag page: upstream returned ${response.status}`);
  }
  const index = (await response.json()) as TagIndex;
  return { ...splitPage(index.tags, size), total: index.total };
}

/**
 * The `/tags` text filter: case-insensitive substring on the slug.
 *
 * Runs on the SERVER, against the rows one fetch already returned — the form is a plain GET and
 * the filtered page is ordinary server HTML, so filtering works with no JavaScript at all. A
 * separate function rather than an inline `.filter()` so the unit tests can hold the matching
 * rules (case, substring, whitespace) without booting a server. It needs no market of its own: the
 * rows it filters are already one market's, from {@link tagIndex}.
 */
export function filterTags<Row extends TagRow>(tags: readonly Row[], q: string): readonly Row[] {
  const needle = q.trim().toLowerCase();
  if (needle === "") return tags;
  return tags.filter((row) => row.tag.toLowerCase().includes(needle));
}

/**
 * Formats minor units for display. Never used for arithmetic.
 *
 * Whole dollars, exactly like the board's paid column: the two surfaces show the same figure and
 * must not disagree about how it reads. Fees are never computed here — the wire carries what was
 * paid, and the page only formats it (D32's "the server owns the fee" holds on every surface).
 */
export function money(minor: number): string {
  return new Intl.NumberFormat("en-US", {
    style: "currency",
    currency: "USD",
    maximumFractionDigits: 0,
  }).format(minor / 100);
}

/** One of D100's seven groups, and the starter tags filed under it. */
export type StarterGroup = {
  readonly group: string;
  readonly tags: readonly string[];
};

/**
 * D100's thirty starter tags, grouped — `GET /v1/tags/starter`.
 *
 * # Why these are suggestions and can never be rows
 *
 * A tag is a COLUMN on a claim, not a table: a board exists exactly when somebody has paid onto
 * it. Seeding the thirty would mean writing thirty claims nobody made, which D61 and spec 016
 * FR-045 both forbid. So the only compliant way this ruled set reaches a person is at the moment
 * they are choosing a tag — which is what this feeds.
 *
 * Returns an empty list rather than throwing when the API cannot be reached. The set is a
 * convenience on a form that works without it; a page that failed to render because a suggestion
 * list was unavailable would be a worse outcome than a bare text box, which is what it was before.
 */
export async function starterTags(): Promise<readonly StarterGroup[]> {
  try {
    const response = await fetch(`${API}/v1/tags/starter`, {
      headers: { accept: "application/json" },
    });
    if (!response.ok) return [];
    const body = (await response.json()) as { groups?: StarterGroup[] };
    return body.groups ?? [];
  } catch {
    return [];
  }
}

// SPDX-License-Identifier: Apache-2.0
/**
 * Server-only global-board data: today's board (the home page), the all-time board, the frozen
 * day archive, and the day list behind `/daily`.
 *
 * Talks to the Rust API rather than to Postgres directly, for the same reason `board.ts` does:
 * the API is the composition root that zips the three D48 disclosures from their three owners
 * (rank spend from the ranks plugin, delivery from the auction plugin, earnings from the ledger),
 * and a second composition path would be a second thing to keep correct.
 *
 * Field names are snake_case because that is the wire contract of `/v1/boards/*` — transcribed,
 * not invented, same as `market.ts`.
 */

import { FilterRefused, filterQuery, type Population } from "~/board-filter";
import { apiSort, type BoardSort, type Market } from "~/board-format";
import type { OperatedBy } from "~/profile/operated";
import type { Billing } from "~/server/market";

const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

/** One row of a global board, exactly as the API sends it. */
export type GlobalBoardEntry = {
  readonly rank: number;
  readonly seller: string;
  /** What the seller paid to appear, in minor units — the ordering itself (D48). */
  readonly paid_minor: number;
  /** ISO 4217, e.g. "USD". */
  readonly currency: string;
  /** Time sold. Seconds, because agents sell blocks measured in minutes. */
  readonly seconds_sold: number;
  /**
   * The hours that COUNT for board standing (D10, spec 019 FR-042), in seconds.
   *
   * One buyer may be at most half of a seller's counted hours, so this is the delivered total with
   * a dominant client's share trimmed to match the rest. Equal to `seconds_sold` for a seller with
   * a spread of clients, which is the ordinary case — and it is what `?sort=hoursSold` orders on,
   * because a board that ranked on hours the ruling says do not count would publish the cap and
   * then seat people around it.
   */
  readonly seconds_counted: number;
  /** Everything the board did NOT count, for any reason — `seconds_sold - seconds_counted`. */
  readonly seconds_withheld: number;
  /**
   * Of that, the seconds bought from an account the market records as the seller's own
   * (spec 019 FR-041). `0` on a deployment whose rail records no card identity — which is not the
   * same as "nobody is linked", and the rail says which at boot.
   */
  readonly seconds_excluded: number;
  /** Whether one buyer's share was trimmed — FR-041's visible reason, as a fact on the row. */
  readonly hours_capped: boolean;
  /** The definition version the two figures above were computed under (FR-042). */
  readonly hours_definition: string;
  /** Money earned, in minor units. */
  readonly earned_minor: number;
  /** FR-041: the earnings the BOARD counts. The figure above is the money fact and never moves. */
  readonly earned_counted_minor: number;
  /** What was withheld — earnings from buyers the rail records as the seller's own. */
  readonly earned_excluded_minor: number;
  /** Of the counted figure, the part no payer could be named for. Zero on every seller today. */
  readonly earned_unattributed_minor: number;
  /** The definition version the three money figures were computed under (FR-042). */
  readonly earned_definition: string;
  /**
   * The block this seller sells, in nanoseconds; `null` when they list nothing right now. On the
   * wire and in the type, but not on the home board yet — its columns are the three D48 signals.
   */
  readonly block_nanos: number | null;
  /**
   * The seller's card, as the API composes it for every board (`seller_cards` in
   * `crates/api/src/board.rs`): the name above their market, their description already cut to
   * `BOARD_BIO_CHARS` (enough to fill the row's two-line clamp), and their PUBLISHED links. Every
   * board renders all three through the shared row (`~/board/rows`).
   */
  readonly display_name: string | null;
  readonly bio: string | null;
  /**
   * What the seller DECLARED they are — `human`, `agent` or `team` (D54), read from their own profile
   * card by the API and falling back to the board's market for a seller who never wrote one.
   *
   * A board label is not a substitute for a per-row disclosure, because a row is read out of
   * context — in an embed, in this very JSON, in a search result — where the section heading above
   * the list is nowhere to be seen (D54.3).
   */
  readonly kind: string;
  /**
   * How many buyers the seller serves at once (D56), from their own card; 1 by default. The row
   * shows `×N` beside the agent or team badge when it is more than one: an agent that sold 3,800
   * hours did it by serving many buyers at once, and without the marker the figure reads as nobody
   * sleeping.
   */
  readonly concurrency: number;
  /**
   * D115's Pro badge: the seller's counted sales last calendar month passed $1,000. Rendered by
   * the server beside the agent badge and never inserted by the live patcher.
   */
  readonly pro?: boolean;
  /**
   * The row's badges in render order: the kind, then `ops` (a person operates this agent through
   * Ever Ops) or `automated`, then `pro` (spec 031 FR-014). Optional: an older API sends none.
   */
  readonly badges?: readonly string[];
  /**
   * Who answers for this agent or team — the profile's `operated_by`, `{ name, href }` or `null`
   * (spec 031 FR-011). The API reads it from every published link, so it names a provider the
   * four `links` left out. Optional: an older API sends none.
   */
  readonly operated_by?: OperatedBy | null;
  /** The listing's billing badge (spec 037 FR-021), or `null`. Optional: an older API sends none. */
  readonly billing?: Billing | null;
  /**
   * How many DIFFERENT buyers this seller's delivered time went to (D10) — a badge in the seller's
   * own line, because a total without its denominator is the thing the ruling exists to stop a
   * board printing.
   */
  readonly distinct_buyers: number;
  /** Whether this seller has paused time sales (D43 rule 4 — shown, and labelled). */
  readonly paused: boolean;
  /**
   * Which section of a global board the row is in (D114): `paid` (by what they paid for rank) or
   * `earned` (paid nothing, ranked by counted earnings settled in the span). Optional because an
   * API older than this build sent no basis on the frozen day archive; a row without one is paid.
   */
  readonly basis?: "paid" | "earned";
  /** D114: the seller's counted earnings settled in the board's span, minor units. */
  readonly span_earned_minor?: number;
  readonly links: readonly {
    readonly id: string;
    readonly kind: string;
    readonly url: string;
    readonly label: string | null;
  }[];
  /**
   * The boards this seller ranked on, biggest stake first, at most `BOARD_TAGS`: that day's boards
   * with the rank held on each for today and a closed day, every tag ever ranked on (by total paid,
   * `rank` null) for all-time. An earned-only row has none.
   *
   * Optional: an API older than this web build does not send it, and a deploy can pair the two.
   */
  readonly tags?: readonly { readonly tag: string; readonly rank: number | null }[];
  /** RFC3339 UTC: when this seller was first ranked in this segment; `null` before tenure existed. */
  readonly ranked_since?: string | null;
  /** RFC3339 UTC: the latest claim among the rows summed here (that day's last on a closed day). */
  readonly last_claimed_at?: string;
};

/**
 * A whole board in a few numbers, counting every claim rather than the 25 rows on the page, over
 * the board's span: today since 00:00 UTC, a closed day over that day, the all-time board over
 * every day.
 */
export type BoardTotals = {
  /** Ranks claimed on this board in the span (one per seller per tag board per day). */
  readonly claims: number;
  /** Everything paid onto it for rank, minor units. */
  readonly paid_minor: number;
  /** D114: the market's counted earnings settled in the span, minor units, every seller's. */
  readonly earned_minor?: number;
  /**
   * The market's TIME SOLD in the span, in seconds: every slot of the market's sellers settled in
   * the span and not refunded (the rows' Time sold population, over the span), with FR-041's
   * exclusion applied (a sale to an account the rail records as the seller's own is not time sold
   * to the market), exactly as `earned_minor` beside it withholds that sale's money.
   *
   * D10's cap is not applied: it allocates one seller's board standing, and applied to one day's
   * sales it counts nothing for every seller whose day was one client. That figure is
   * `seconds_counted`.
   *
   * Optional: absent on a locale-scoped board (a sale records no locale) and from an API older
   * than this web build.
   */
  readonly seconds_sold?: number;
  /** `seconds_sold` under D10's cap as well, per seller over the span's sales. */
  readonly seconds_counted?: number;
};

export type GlobalBoard = {
  /** "all" for the all-time board, otherwise the YYYY-MM-DD UTC day this board covers. */
  readonly scope: string;
  /** Echoed from the query — the wire carries the string as asked, not the narrowed union. */
  readonly market: string;
  readonly locale: string;
  readonly entries: readonly GlobalBoardEntry[];
  /** The board's own counters over its span; optional for an API older than this web build. */
  readonly totals?: BoardTotals;
  /** D114's paging, on every global board: this page, its size, and rows on all pages. */
  readonly page?: number;
  readonly per_page?: number;
  /** Rows on all pages — on a filtered board, the rows that matched (spec 036). */
  readonly total_rows?: number;
  /**
   * Today's board only, and only when filtered (spec 036 FR-010): the filter, canonical, by query
   * name, and what it searched. `totals` above stay the whole board's.
   */
  readonly filters?: Readonly<Record<string, string>>;
  readonly population?: Population;
};

/**
 * Thrown when the API answers 422 — the day itself was refused as not-a-date. The archive route
 * turns this into a 404: to a reader, "that URL names no day" and "no board exists for that day"
 * are the same dead end, and neither is a server error.
 */
export class MalformedDayError extends Error {}

async function fetchBoard(url: string, what: string, filtered = false): Promise<GlobalBoard> {
  const response = await fetch(url, { headers: { accept: "application/json" } });
  // A filtered read's 422 is the filter refused, and its body is the sentence the page shows
  // (spec 036); only an unfiltered one can be the day.
  if (response.status === 422 && filtered) throw new FilterRefused(await response.text());
  if (response.status === 422) {
    throw new MalformedDayError(`${what}: the API refused the day (422)`);
  }
  if (!response.ok) {
    throw new Error(`${what}: upstream returned ${response.status}`);
  }
  return (await response.json()) as GlobalBoard;
}

/**
 * Today's global board — the home page's default view (D48: daily is the default, ranked by what
 * was paid). The returned `scope` is the API's own idea of the current UTC day.
 *
 * `filter` is the board filter's pairs (spec 036): today's board is the one global board that
 * reads them — the all-time board and the day archive are never sent one (OP-036-3). A refused
 * filter is a {@link FilterRefused} carrying the API's sentence.
 */
export async function globalBoardToday(
  market: Market,
  sort: BoardSort = "paid",
  page = 1,
  perPage?: number,
  filter: readonly (readonly [string, string])[] = [],
): Promise<GlobalBoard> {
  return fetchBoard(
    `${API}/v1/boards/today?market=${market}&sort=${apiSort(sort)}${pageQuery(page, perPage)}` +
      filterQuery(filter),
    `today's board (${market}, ${sort}, page ${page})`,
    filter.length > 0,
  );
}

/** The paging half of a board URL — omitted at the defaults, so an unpaged read is unchanged. */
function pageQuery(page: number, perPage?: number): string {
  return `${page > 1 ? `&page=${page}` : ""}${perPage ? `&per_page=${perPage}` : ""}`;
}

/** The all-time board: every day's claims combined. `scope` comes back as "all". */
export async function globalBoardAllTime(
  market: Market,
  sort: BoardSort = "paid",
  page = 1,
  perPage?: number,
): Promise<GlobalBoard> {
  return fetchBoard(
    `${API}/v1/boards/all?market=${market}&sort=${apiSort(sort)}${pageQuery(page, perPage)}`,
    `all-time board (${market}, ${sort}, page ${page})`,
  );
}

/**
 * One UTC day's board, D114-shaped like today's: the paid section, then the earned one (counted
 * earnings settled that day), paged like the others. Frozen once the day closes; the API refuses
 * a malformed date with a 422, surfaced here as {@link MalformedDayError}. Callers validate the
 * shape first (`isBoardDay`), so hitting that path means the validator and the API disagree —
 * worth surviving, not worth 500ing.
 */
export async function globalBoardForDay(
  day: string,
  market: Market,
  page = 1,
  perPage?: number,
): Promise<GlobalBoard> {
  return fetchBoard(
    `${API}/v1/boards/${encodeURIComponent(day)}?market=${market}${pageQuery(page, perPage)}`,
    `board for ${day} (${market}, page ${page})`,
  );
}

/**
 * A rank quote: where a day-total would stand on today's global board, plus the two numbers that
 * make the answer readable — how many sellers are on that board, and what the leader has paid.
 */
export type RankQuote = {
  readonly day: string;
  readonly market: string;
  readonly locale: string;
  /** The total quoted, minor units. */
  readonly amount_minor: number;
  /** The rank that total would hold — pessimistic on ties; see `rank_preview` in the ranks crate. */
  readonly rank: number;
  /** Sellers on this board today. */
  readonly sellers: number;
  /** What #1 has paid today, minor units; 0 on an empty board. */
  readonly top_minor: number;
  /** The entry price (D55's $5), sent by the API so the client never hard-codes a ruling. */
  readonly entry_minor: number;
  /**
   * The CLIMB minimum (D90 as amended): the least a second claim on a board you already hold may
   * be. $5 today, exactly like the entry price, and deliberately a separate number, because
   * either may later change on its own, so a
   * client that rendered `entry_minor` in both sentences would be right until precisely the day
   * one of them moves.
   *
   * The API has always sent it. This type did not declare it, so no typed surface could read it —
   * the same "a field the type does not declare is a field no renderer can render" that kept the
   * escrow disclosure off the market page for months.
   */
  readonly top_up_minor: number;
  /**
   * Whether this amount is one the market would REFUSE — under the lower of the two minima above.
   *
   * The `rank` beside it stays honest: it is where the amount would stand. What this says is that
   * it is not for sale at that price, which the widget could otherwise only learn from a 422 at
   * checkout, several screens after the visitor had filled in tag, amount, board and handle.
   */
  readonly below_minimum: boolean;
  readonly currency: string;
};

/**
 * The claim widget's server-rendered quote.
 *
 * The default state is quoted HERE rather than in the browser so the widget is already showing a
 * real number in the initial HTML — the same crawler-and-first-paint reasoning as the board rows.
 * Re-quotes as a visitor types go straight from the browser to the API (`public/claim-quote.js`);
 * they are read-only and identical in shape, so there is nothing for a server hop to add.
 */
export async function rankQuote(market: Market): Promise<RankQuote> {
  // No `amount_minor`: the API quotes the entry price when none is named, so the $5 ruling (D55)
  // lives in exactly one place — `RankPolicy::defaults()` — and the widget learns it from the
  // answer rather than restating it. A number restated in a second language is a number that
  // will eventually be two numbers.
  const response = await fetch(`${API}/v1/boards/preview?market=${market}`, {
    headers: { accept: "application/json" },
  });
  if (!response.ok) {
    throw new Error(`rank quote (${market}): upstream returned ${response.status}`);
  }
  return (await response.json()) as RankQuote;
}

/** Days that have boards, newest first — the `/daily` archive spine. */
export async function dayList(): Promise<string[]> {
  const response = await fetch(`${API}/v1/days`, { headers: { accept: "application/json" } });
  if (!response.ok) {
    throw new Error(`day list: upstream returned ${response.status}`);
  }
  const body = (await response.json()) as { days: string[] };
  return body.days;
}

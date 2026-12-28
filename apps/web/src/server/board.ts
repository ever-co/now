// SPDX-License-Identifier: Apache-2.0
/**
 * Server-only board data.
 *
 * Talks to the Rust API rather than to Postgres directly: the API owns the queries whose plans are
 * asserted at scale, and a second query path would be a second thing to keep fast and correct.
 */

import { FilterRefused, filterQuery, type Population } from "~/board-filter";
import { apiSort, type BoardSort, type Market } from "~/board-format";
import type { OperatedBy } from "~/profile/operated";
import type { Billing } from "~/server/market";

const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

/** One of a seller's published links, as a board row carries it. */
export type BoardLink = {
  /** The click identity: a row links to `/out/{id}`, never to `url`. */
  id: string;
  /** One of the D45 link types. */
  kind: string;
  /** The destination — for DISPLAY only (a `custom` link with no label shows its host). */
  url: string;
  /** The seller's display text, or `null` for the kind's default label. */
  label: string | null;
};

export type BoardEntry = {
  rank: number;
  handle: string;
  /** "human", "agent" or "team". Disclosure only — never used to filter or rank (D50). */
  kind: string;
  /** The name the seller writes above their market; `null` renders `@handle`. */
  displayName: string | null;
  /** The seller's description, already cut for a row by the API (`BOARD_BIO_CHARS`). */
  bio: string | null;
  /**
   * The seller's PUBLISHED links, capped by the API at `BOARD_LINKS`.
   *
   * No click counts: what a link earned is the seller's number, not the visitor's (spec 018
   * FR-071 — no public surface carries it), and no ruling permits a public one. `/out/{id}` DOES
   * dedupe (ruling 7a), so "anybody could inflate it" is not the reason; the reason is that a
   * counter on a paid board is a figure sellers would be invited to push on.
   */
  links: BoardLink[];
  /** What the seller paid to appear here. The board's default ordering (D48). */
  amountMinor: number;
  /** The block this seller sells — what a buyer would actually be buying (D44). */
  slotPreset: string;
  /** Time sold. Seconds, because agents sell blocks measured in minutes. */
  secondsSold: number;
  /**
   * The hours that COUNT for board standing (D10, spec 019 FR-042), in seconds.
   *
   * One buyer may be at most half of a seller's counted hours. Equal to `secondsSold` for a seller
   * with a spread of clients, which is the ordinary case; smaller when one client is most of the
   * record, and it is this figure that `?sort=hoursSold` orders on.
   */
  secondsCounted: number;
  /** Everything the board did NOT count, for any reason — `secondsSold - secondsCounted`. */
  secondsWithheld: number;
  /** Of that, the seconds bought from an account recorded as the seller's own (FR-041). */
  secondsExcluded: number;
  /** Whether one buyer's share was trimmed — FR-041's visible reason, as a fact on the row. */
  hoursCapped: boolean;
  /** The definition version the two figures above were computed under (FR-042). */
  hoursDefinition: string;
  /** Money earned, in minor units. */
  earnedMinor: number;
  /** FR-041: the earnings the BOARD counts. The figure above is the money fact and never moves. */
  earnedCountedMinor: number;
  /** What was withheld — earnings from buyers the rail records as the seller's own. */
  earnedExcludedMinor: number;
  /** Of the counted figure, the part no payer could be named for. Zero on every seller today. */
  earnedUnattributedMinor: number;
  /** The definition version the three money figures were computed under (FR-042). */
  earnedDefinition: string;
  /**
   * How many DIFFERENT buyers the time above was sold to — D10's "sold to N distinct buyers
   * displayed beside the rate", which the ruling lists among the wash-trade defences it makes
   * product requirements rather than post-launch hardening.
   *
   * The two totals beside it are meaningless without it: 1,232h and $688,275 read identically
   * whether they came from a hundred buyers or from one paying a seller over and over. `0` is a
   * real answer — a seller who has delivered nothing — and the row renders nothing for it.
   */
  distinctBuyers: number;
  /**
   * Whether this seller has paused time sales (D43 rule 4).
   *
   * The board keeps them at the rank they paid for and labels them, because hiding them would
   * silently devalue a claim they bought and showing them unlabelled sends a buyer to a profile
   * with nothing for sale.
   */
  paused: boolean;
  /** Buyers served at once. Always 1 for a human (D54); an agent's or a team's own figure. */
  concurrency: number;
  /**
   * D115's Pro badge: the seller's counted sales last calendar month passed $1,000. Rendered by
   * the server beside the agent badge and never inserted by the live patcher.
   */
  pro?: boolean;
  /**
   * The row's badges in render order: the kind, then `ops` (a person operates this agent through
   * Ever Ops) or `automated`, then `pro` (spec 031 FR-014). Optional: an older API sends none.
   */
  badges?: string[];
  /**
   * Who answers for this agent or team — the profile's `operated_by`, `{ name, href }` or `null`
   * (spec 031 FR-011). The API reads it from every published link, so it names a provider the
   * four `links` above left out. Optional: an older API sends none.
   */
  operatedBy?: OperatedBy | null;
  /** The listing's billing badge (spec 037 FR-021), or `null`. Optional: an older API sends none. */
  billing?: Billing | null;
  /**
   * RFC3339 UTC: when this seller was FIRST ranked on this tag.
   *
   * First appearance, on any day — never an unbroken run. `null` only for a claim row written
   * before `p_ranks.tenure` existed and never re-claimed; the row still ranks and the page says
   * nothing about when, rather than showing a date the database cannot support.
   */
  rankedSince: string | null;
  /** RFC3339 UTC: when this row's standing last moved — the seller's latest claim onto it. */
  lastClaimedAt: string;
  /**
   * Every board this seller holds today in this market, biggest stake first, at most six and this
   * board included, each with the rank held there. The row's tags line shows the OTHERS, by name.
   *
   * `rank` is typed nullable because the wire type is shared with the global boards, where a row
   * can list boards it no longer ranks on; the tag board always sends a number.
   */
  //
  // Optional: an API older than this web build does not send it, and a deploy can pair the two.
  tags?: { tag: string; rank: number | null }[];
};

/**
 * Which market a board shows. Boards are segmented by seller kind (D54, three since D118): the
 * type is `board-format`'s, re-exported, so the client and the server cannot name a different set.
 */
export type { Market };

export type Board = {
  tag: string;
  market: Market;
  /**
   * Which column the rows came back in, echoed by the API (D48's default, D56's alternatives).
   *
   * The API's spelling, not the URL's — `paidRank` / `hoursSold` / `earned`, matching the Rust
   * `Sort` enum's serde names. It matters more than an echo usually does: on the two non-default
   * views the rows are NOT in `rank` order, because `rank` stays the paid position, and a
   * consumer holding only the rows would otherwise assume the one thing that is not true of them.
   */
  sort: string;
  entries: BoardEntry[];
  /** Claims on the tag today in this market: the whole board's, filtered or not. */
  totalClaims: number;
  /**
   * The filter the API narrowed this board by, canonical, by query name (spec 036 FR-010). Absent
   * on an unfiltered board, and so is `population`.
   */
  filters?: Readonly<Record<string, string>>;
  /** What a filtered board searched: the bound, the rows inside it, the rows that matched. */
  population?: Population;
};

/**
 * One market's board, or `null` when nobody has claimed the tag today in that market.
 *
 * `null` rather than a thrown error, deliberately: an empty market is a PRODUCT state — the tag
 * page leaves the agent block off, and when both markets are empty renders "be the first to claim
 * it" with the entry price (a never-claimed slug is a claim CTA, not a dead end) — while a
 * real upstream failure still throws and surfaces as the error it is. Collapsing the two into one
 * exception was how an unclaimed tag 500'd.
 *
 * One market per call, because that is the endpoint's shape (D54: never mixed); the tag page asks
 * for the one it shows, and for the other two only when that one is empty.
 *
 * `filter` is the board filter's pairs (spec 036), `~/board-filter`'s `send`: none for the board as
 * it always was. A refused filter is a {@link FilterRefused} carrying the API's sentence — the page
 * says it in the board's place, so it is neither an empty board nor an upstream failure.
 */
export async function boardForTag(
  slug: string,
  limit: number,
  market: Market,
  sort: BoardSort = "paid",
  filter: readonly (readonly [string, string])[] = [],
): Promise<Board | null> {
  const url =
    `${API}/v1/tags/${encodeURIComponent(slug)}/board` +
    `?limit=${limit}&market=${market}&sort=${apiSort(sort)}${filterQuery(filter)}`;
  const response = await fetch(url, {
    headers: { accept: "application/json" },
  });
  if (response.status === 422 && filter.length > 0) {
    throw new FilterRefused(await response.text());
  }
  if (response.status === 404) return null;
  if (!response.ok) {
    throw new Error(`board for ${slug} (${market}): upstream returned ${response.status}`);
  }
  return (await response.json()) as Board;
}

// SPDX-License-Identifier: Apache-2.0
/**
 * Server-only stats data for `/stats` — the radical-transparency tiles.
 *
 * Talks to the Rust API rather than to Postgres directly, for the same reason as `board.ts`: the
 * API owns the queries, and a second query path would be a second thing to keep correct. The API
 * computes every figure from the tables the product runs on — there is no analytics mirror to
 * disagree with (`crates/api/src/boards.rs::stats`).
 */

const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

/**
 * The stats payload, exactly as the API sends it.
 *
 * Field names stay snake_case — the wire shape verbatim, not renamed in transit: a transparency
 * page whose numbers pass through a mapping layer has one more place to misattach a label to a
 * figure. Money is minor units (integers), time is seconds; formatting is display-side only.
 */
export type Stats = {
  /** Sellers with a listing. */
  sellers: number;
  /**
   * Slots SOLD — settled, non-refunded (`settled_at IS NOT NULL`).
   *
   * The key still says `delivered` because it is a wire identifier the live patcher addresses by
   * name; the population it counts is settled money. Not `status = 'done'`, a value no
   * production writer sets, which would read 0 for every real sale.
   */
  slots_delivered: number;
  /** Total time sold, in seconds — same settled, non-refunded population as `slots_delivered`. */
  seconds_delivered: number;
  /** Distinct buyers ever. */
  buyers: number;
  /**
   * Gross value of time SOLD, minor units — settled and not refunded, USD only.
   *
   * Not "delivered": Ever Now observes no delivery. This is money that reached a seller and stayed
   * there, which is the same population `buyers` counts — the two demand tiles sit beside each
   * other on `/stats` and must run on the same predicate, or a real $121 of purchases
   * renders as "$0.00 GMV" next to "1 buyer".
   */
  time_gmv_minor: number;
  /** Rank claims placed today (UTC). */
  claims_today: number;
  /** Tags with at least one claim today. */
  tags_today: number;
  /** Money paid for rank today, minor units. */
  rank_spend_today_minor: number;
  /** The currency the minor-unit figures are in (D72 2.4: money never travels bare). */
  currency: string;
};

export async function fetchStats(): Promise<Stats> {
  const response = await fetch(`${API}/v1/stats`, {
    headers: { accept: "application/json" },
  });
  if (!response.ok) {
    // Throw rather than render zeroes: a transparency page showing fabricated zeroes because the
    // API was down is worse than an error page — a stale or false number posing as live is the
    // exact failure the page exists to be incapable of.
    throw new Error(`stats: upstream returned ${response.status}`);
  }
  return (await response.json()) as Stats;
}

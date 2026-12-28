// SPDX-License-Identifier: Apache-2.0
/**
 * Server-only activity data for the home page's feed.
 *
 * Talks to the Rust API for the same reason every other `server/*` module does: `/v1/activity` is
 * where the two owners of these facts (rank claims, time sales) are merged, and a second merge
 * path in TypeScript would be a second thing to keep in agreement with the boards.
 *
 * Field names are snake_case — the wire contract transcribed, not renamed in transit.
 */

const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

/**
 * One feed item.
 *
 * A discriminated union rather than one struct with optional fields: `tag` is meaningful for a
 * rank claim and meaningless for a sale, and a type that admits `{kind: "time.sold", tag: "seo"}`
 * invites a renderer to print it. **No buyer appears here at all** — the API does not send one
 * (buying time is not a public act on Ever Now), and the type says so.
 */
export type ActivityEvent =
  | {
      readonly kind: "rank.claimed";
      /** Who paid. Linked to their profile at `/{seller}`. */
      readonly seller: string;
      readonly tag: string;
      readonly locale: string;
      /** `human` | `agent` | `team` (D54, three boards since D118): the board it was paid onto. */
      readonly market: string;
      /** The seller's standing on that board for the day, minor units — not a single payment. */
      readonly amount_minor: number;
      readonly currency: string;
      /** RFC3339, always UTC. Relative labels are computed where there is a live clock. */
      readonly at: string;
    }
  | {
      readonly kind: "time.sold";
      readonly seller: string;
      /** What the buyer paid, minor units. */
      readonly amount_minor: number;
      readonly currency: string;
      readonly at: string;
    };

/**
 * The newest `limit` things that happened, across both lanes.
 *
 * Throws on an upstream failure rather than returning an empty list: an empty feed is a real and
 * meaningful state on a young marketplace ("nothing has happened yet"), so rendering it because
 * the API was unreachable would put a lie in the one block whose entire job is to show that the
 * market is alive.
 */
export async function activity(limit = 10): Promise<ActivityEvent[]> {
  const response = await fetch(`${API}/v1/activity?limit=${limit}`, {
    headers: { accept: "application/json" },
  });
  if (!response.ok) {
    throw new Error(`activity: upstream returned ${response.status}`);
  }
  const body = (await response.json()) as { events: ActivityEvent[] };
  return body.events;
}

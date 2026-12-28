// SPDX-License-Identifier: Apache-2.0
/**
 * The `/about` counter strip: which figures it carries, and how each one is written.
 *
 * Client-safe and free of any fetch, like `board-format.ts` — the route imports it statically, so
 * anything reaching the API from here would end up in a browser bundle on a hydrating page.
 *
 * ## Why the formatting lives in a module of its own
 *
 * Every string here is produced **twice**: once by the server into the initial HTML, and once by
 * `src/live/patcher.js` when the numbers move. Two implementations of one format is exactly how a
 * counter changes shape the first time it updates — "$1,204.00" quietly becoming "$1204" the
 * moment a claim lands — and nobody notices, because the page looked right when it was rendered.
 * So this module is the half a test can import, and `live.test.ts` pins the patcher's half equal
 * to it for a table of values rather than trusting two authors to stay in step.
 *
 * ## The labels are this page's own words, deliberately
 *
 * `/stats` names the same figures differently ("Rank spend today", "Distinct buyers"). That is not
 * drift: both pages read the SAME endpoint, so they cannot disagree about a *number*. `/about`
 * explains Ever Now in plain words to somebody who has never seen it, and a strip under that prose
 * should sound like the prose. What must never be duplicated is the arithmetic — and none of it
 * is: every value below arrives from `/v1/stats` already computed.
 */

import { hoursDelivered } from "./meta-format";
import type { Stats } from "./server/stats";

/**
 * How a figure is written for a reader.
 *
 * Three, because the wire carries three kinds of number: integers to count, minor units of money,
 * and seconds of time. The format travels into the markup as `data-format` so the patcher can
 * write a value the same way the server did without knowing what any particular key means.
 */
export type CounterFormat = "count" | "hours" | "money";

/** The `/v1/stats` fields this strip shows. A subset — a strip is not the `/stats` tile grid. */
export type CounterKey = "sellers" | "buyers" | "seconds_delivered" | "rank_spend_today_minor";

/**
 * The topics whose traffic makes the strip re-read the totals.
 *
 * The three **unscoped** daily boards, which is what the global board itself publishes on
 * (`boards/{locale}/{market}`, locale empty) — see `routes/index.tsx` and
 * `crates/plugins/ranks/src/lib.rs`. Teams since the Teams board opened (spec 032 FR-011): a
 * team's claim moves the rank spend this strip shows exactly as anybody's does, so a strip that
 * did not listen for it would wait for somebody else's claim to show it.
 *
 * **Known limit, recorded rather than hidden:** a claim placed on a locale-scoped board
 * (`boards/es/human`) travels on a topic this strip does not name, so it does not trigger a
 * refresh and the counters wait for the next unscoped claim. Subscribing to "everything" is not
 * available — `Hub::subscribe` matches a topic string exactly, there are no wildcards, and no
 * site-wide channel exists to name. Closing it means a new topic on the server, which is a
 * decision about the event model rather than something this file may invent.
 */
export const COUNTER_TOPICS = "boards//human,boards//agent,boards//team";

/** One counter, before its value is known. */
export type CounterSpec = {
  readonly key: CounterKey;
  readonly label: string;
  readonly format: CounterFormat;
};

/**
 * The strip, in order: who is selling, who is buying, how much time has actually been sold, and
 * what today's paid lane cost. Supply → demand → market → today, the same story order the
 * `/stats` grid tells, compressed to the four figures a first-time reader can hold at once.
 *
 * # "Sold", not "delivered"
 *
 * The label said "Hours delivered" and the figure was never a measurement of delivery. Nothing on
 * Ever Now observes whether a seller showed up: `p_auction.slot.status` is written once, as
 * `'scheduled'`, and no code path advances it. The API now computes this from `settled_at` —
 * time whose money reached the seller and stayed there — so the label states what the number
 * counts.
 *
 * The KEY stays `seconds_delivered` because it is a wire identifier the live patcher and two e2e
 * specs address by name; the label is the claim made to a reader, and only the claim was wrong.
 */
export const COUNTERS: readonly CounterSpec[] = [
  { key: "sellers", label: "Sellers", format: "count" },
  { key: "buyers", label: "Buyers", format: "count" },
  { key: "seconds_delivered", label: "Hours sold", format: "hours" },
  { key: "rank_spend_today_minor", label: "Paid for rank today", format: "money" },
];

/**
 * One figure, written for a reader. Display only — arithmetic never touches a formatted string.
 *
 * Money is two decimals, matching `/stats` and for the same reason: the strip discloses a total,
 * and a disclosure that rounds $27.50 to $28 is approximate in the one place where being exact is
 * the point. Minor units are divided **here and only here**, at the last step before a string, so
 * no integer in the money path is ever a float.
 */
export function formatCounter(format: CounterFormat, value: number, currency: string): string {
  if (format === "money") {
    return new Intl.NumberFormat("en-US", {
      style: "currency",
      currency,
      minimumFractionDigits: 2,
      maximumFractionDigits: 2,
    }).format(value / 100);
  }
  // Seconds cross the wire (agents sell blocks measured in minutes); one decimal keeps the
  // half-hours honest. The rule and its reasoning live in meta-format.ts, held by vitest.
  if (format === "hours") return hoursDelivered(value);
  return value.toLocaleString("en-US");
}

/** A counter with its value resolved: the raw figure for machines, the string for people. */
export type Counter = CounterSpec & { readonly raw: number; readonly text: string };

/**
 * The strip's four counters against one `/v1/stats` payload.
 *
 * `raw` rides into the markup beside the text — the same construction as the board's
 * `data-amount`: one integer that both the patcher and the e2e suite read, so nothing has to
 * parse a formatted string back into a number to find out what the page is showing.
 */
export function counterStrip(stats: Stats): Counter[] {
  return COUNTERS.map((counter) => {
    const raw = stats[counter.key];
    return { ...counter, raw, text: formatCounter(counter.format, raw, stats.currency) };
  });
}

/**
 * The `/stats` tile grid (spec 016 US3, 019 US8) — the same three formats, a longer table.
 *
 * ## Why it lives beside the strip rather than inside the route
 *
 * `/stats` built this table, and its own money formatter, inline in `routes/stats.tsx`. That was
 * fine while the page was static: one author, one string. The moment the tiles became live, the
 * patcher became the SECOND author of every figure on that page — and two implementations of one
 * format is exactly how a counter changes shape the first time it updates ("$1,204.50" quietly
 * becoming "$1204" as a claim lands, on the page whose entire claim is that its numbers can be
 * believed).
 *
 * So the table moved here, next to the strip's, and both surfaces now write through
 * `formatCounter`. `counter-strip.test.ts` pins the strings; `live.test.ts` pins `counters.js`
 * equal to them for a table of values.
 *
 * ## Why the labels still differ from the strip's
 *
 * They are the same figures under different names — "Rank spend today" here, "Paid for rank today"
 * on `/about` — and that is deliberate, not drift: both pages read the SAME endpoint, so they
 * cannot disagree about a *number*. `/about` explains Ever Now to a first-time reader in the prose's
 * own voice; `/stats` is the disclosure page and names each field the way the API does.
 */
export type StatsKey =
  | "sellers"
  | "slots_delivered"
  | "seconds_delivered"
  | "buyers"
  | "time_gmv_minor"
  | "claims_today"
  | "tags_today"
  | "rank_spend_today_minor";

/**
 * What event in the market moves a tile's figure.
 *
 * It rides on the tile rather than in the page's prose because the page makes a CLAIM about
 * liveness, and "the tiles update in place as the market moves" is false for five of the eight.
 * `counters.js` refreshes the grid on one event only,
 * `rank.claimed`, published on the three unscoped daily boards
 * (`boards//human`, `boards//agent`, `boards//team` — see [`COUNTER_TOPICS`]). A new listing
 * publishes nothing site-wide and a settled sale publishes `time.slot_won` / `escrow.released` on
 * `seller/{handle}`, a topic no site-wide surface can subscribe to: `Hub::subscribe` matches a
 * topic string exactly and there are no wildcards.
 *
 * So a sale — the market's central act — moves nothing on `/stats` until an unrelated rank claim
 * happens to land. The figures are never WRONG (every refresh re-reads all eight from
 * `/v1/stats`); a sentence calling all eight live would be. Naming the cause per tile is what lets
 * the page state the limit exactly and lets a test hold the two together.
 */
export type TileCause = "a new listing" | "a settled sale" | "a rank claim";

/**
 * The one cause the public stream carries market-wide, and therefore the only one that can
 * trigger a refresh.
 *
 * When a site-wide sale topic exists, move the sale tiles onto it and this constant grows a
 * sibling — `counter-strip.test.ts` fails until the page's methodology copy is rewritten with it,
 * which is the point: the copy is the claim, and it must not be able to outlive the mechanism.
 */
export const STREAM_CAUSE: TileCause = "a rank claim";

/** One tile, before its value is known. */
export type StatsTileSpec = {
  readonly key: StatsKey;
  readonly label: string;
  readonly format: CounterFormat;
  /** What has to happen in the market for this figure to change. */
  readonly cause: TileCause;
};

/** A tile with its value resolved: the raw figure for machines, the string for people. */
export type StatsTile = StatsTileSpec & { readonly raw: number; readonly text: string };

/**
 * The tile order tells the story: supply, delivery, demand, then today's rank lane.
 *
 * Order is load-bearing rather than cosmetic — the patcher writes by KEY, so a grid whose labels
 * drifted onto other figures would keep updating happily and keep being wrong. `counter-strip.test.ts`
 * pins the sequence.
 */
export const STATS_TILES: readonly StatsTileSpec[] = [
  { key: "sellers", label: "Sellers listed", format: "count", cause: "a new listing" },
  // "Sold", not "delivered", on both of these and for the same reason as the strip above: the
  // figures are settled money, and Ever Now measures no delivery. A label naming a measurement the
  // product does not take is the kind of wrong number this page exists to not print.
  { key: "slots_delivered", label: "Slots sold", format: "count", cause: "a settled sale" },
  // Seconds cross the wire; one decimal keeps the half-hours honest (see meta-format.ts).
  { key: "seconds_delivered", label: "Hours sold", format: "hours", cause: "a settled sale" },
  { key: "buyers", label: "Distinct buyers", format: "count", cause: "a settled sale" },
  // Not "Time GMV". Gross merchandise value is a term from an investor deck, and this is the
  // page whose entire claim is that a stranger can read its numbers and believe them. The label
  // says what the figure IS: every dollar that has changed hands for time on Ever Now.
  {
    key: "time_gmv_minor",
    label: "Paid for time, all-time",
    format: "money",
    cause: "a settled sale",
  },
  { key: "claims_today", label: "Rank claims today", format: "count", cause: "a rank claim" },
  { key: "tags_today", label: "Tags active today", format: "count", cause: "a rank claim" },
  {
    key: "rank_spend_today_minor",
    label: "Rank spend today",
    format: "money",
    cause: "a rank claim",
  },
];

/**
 * The eight tiles against one `/v1/stats` payload.
 *
 * `raw` rides into the markup beside the text for the same reason the strip's does: one integer a
 * machine reads, one string a person reads, and no need to parse a formatted number back out of a
 * text node. Zeroes render as zeroes — day 0 of a marketplace IS mostly zeroes, and hiding them
 * would be the opposite of this page's premise.
 */
export function statsTiles(stats: Stats): StatsTile[] {
  return STATS_TILES.map((tile) => {
    const raw = stats[tile.key];
    return { ...tile, raw, text: formatCounter(tile.format, raw, stats.currency) };
  });
}

/**
 * The tiles whose own cause the public stream actually carries — the ones that can move without a
 * reload.
 *
 * Exported so `/stats` can state the split in words and `counter-strip.test.ts` can hold the
 * words to the table. A page that advertises its own trustworthiness and is wrong about itself is
 * worse than a silent one, so this is the one claim on the site that is computed rather than
 * written.
 */
export function streamedTiles(): readonly StatsTileSpec[] {
  return STATS_TILES.filter((tile) => tile.cause === STREAM_CAUSE);
}

/**
 * The tiles that hold the figures the server rendered until something else triggers a refresh.
 *
 * Not "frozen": every refresh re-reads ALL eight from `/v1/stats`, so these do move — just on
 * somebody else's event. That is exactly the distinction the page has to draw, and drawing it in
 * two functions rather than two sentences is what stops the two from drifting.
 */
export function unstreamedTiles(): readonly StatsTileSpec[] {
  return STATS_TILES.filter((tile) => tile.cause !== STREAM_CAUSE);
}

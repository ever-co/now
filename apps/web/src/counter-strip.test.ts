// SPDX-License-Identifier: Apache-2.0
/**
 * Tests for the `/about` counter strip's pure half (`src/counter-strip.ts`).
 *
 * These pin the STRINGS. `live.test.ts` pins the patcher's client-side formatter equal to this
 * module, which is a comparison — two implementations that are wrong in the same way would pass
 * it happily. So the actual expected output is asserted exactly once, here, and the comparison
 * over there is what keeps the other half in step with it.
 */

import { readFileSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";

import {
  COUNTER_TOPICS,
  COUNTERS,
  counterStrip,
  formatCounter,
  STATS_TILES,
  STREAM_CAUSE,
  statsTiles,
  streamedTiles,
  unstreamedTiles,
} from "./counter-strip";
import type { Stats } from "./server/stats";

const STATS: Stats = {
  sellers: 1_234,
  slots_delivered: 41,
  seconds_delivered: 91_800,
  buyers: 87,
  time_gmv_minor: 4_512_00,
  claims_today: 9,
  tags_today: 3,
  rank_spend_today_minor: 1_204_50,
  currency: "USD",
};

describe("formatCounter", () => {
  it("groups counts the way every other figure on the site is grouped", () => {
    expect(formatCounter("count", 0, "USD")).toBe("0");
    expect(formatCounter("count", 7, "USD")).toBe("7");
    expect(formatCounter("count", 1_234_567, "USD")).toBe("1,234,567");
  });

  /**
   * One decimal, because seconds cross the wire: agents sell blocks measured in minutes, and
   * whole hours would round a 30-minute marketplace to "0" and say nothing has happened.
   */
  it("writes seconds as hours with one decimal", () => {
    expect(formatCounter("hours", 0, "USD")).toBe("0.0");
    expect(formatCounter("hours", 1_800, "USD")).toBe("0.5");
    expect(formatCounter("hours", 91_800, "USD")).toBe("25.5");
  });

  /**
   * Two decimals, matching `/stats` and for its reason: the strip discloses a total, and a
   * disclosure that rounds $27.50 to $28 is approximate in the one place where being exact is
   * the entire point.
   */
  it("writes money to the cent, from minor units", () => {
    expect(formatCounter("money", 0, "USD")).toBe("$0.00");
    expect(formatCounter("money", 5, "USD")).toBe("$0.05");
    expect(formatCounter("money", 2_750, "USD")).toBe("$27.50");
    expect(formatCounter("money", 1_234_567_89, "USD")).toBe("$1,234,567.89");
  });

  /** The currency is not decoration: it comes from the payload (D72 2.4, money never travels bare). */
  it("honours the currency it is given", () => {
    expect(formatCounter("money", 2_750, "EUR")).toBe("€27.50");
  });
});

describe("counterStrip", () => {
  it("resolves every counter against one payload, integer beside string", () => {
    expect(counterStrip(STATS)).toEqual([
      { key: "sellers", label: "Sellers", format: "count", raw: 1_234, text: "1,234" },
      { key: "buyers", label: "Buyers", format: "count", raw: 87, text: "87" },
      {
        key: "seconds_delivered",
        label: "Hours sold",
        format: "hours",
        raw: 91_800,
        text: "25.5",
      },
      {
        key: "rank_spend_today_minor",
        label: "Paid for rank today",
        format: "money",
        raw: 1_204_50,
        text: "$1,204.50",
      },
    ]);
  });

  /**
   * Day 0 of a marketplace is mostly zeroes, and the page argues for an honest market. A strip
   * that hid its own small numbers would be making the opposite case, so zero renders as zero —
   * never as an em dash, a blank, or a hidden tile.
   */
  it("renders zeroes as zeroes", () => {
    const empty: Stats = {
      ...STATS,
      sellers: 0,
      buyers: 0,
      seconds_delivered: 0,
      rank_spend_today_minor: 0,
    };

    expect(counterStrip(empty).map((counter) => counter.text)).toEqual(["0", "0", "0.0", "$0.00"]);
  });
});

describe("the strip's wiring", () => {
  /**
   * The topics must be the ones the ranks plugin actually publishes on — `boards/{locale}/{market}`
   * with an empty locale for the unscoped board, exactly as `routes/index.tsx` builds them. A typo
   * here is silent: the page subscribes to a topic nobody writes to, nothing ever arrives, and the
   * counters simply never move.
   *
   * Three since the Teams board opened (spec 032 FR-011): a team's claim publishes on
   * `boards//team` and moves the rank spend this strip shows, exactly as anybody's does.
   */
  it("names the unscoped daily boards, every market", () => {
    expect(COUNTER_TOPICS).toBe("boards//human,boards//agent,boards//team");
  });

  /** A strip is not the /stats grid: four figures a first-time reader can hold at once. */
  it("is four counters, each with a format the patcher can write", () => {
    expect(COUNTERS).toHaveLength(4);
    for (const counter of COUNTERS) {
      expect(["count", "hours", "money"]).toContain(counter.format);
      expect(counter.label.length).toBeGreaterThan(0);
    }
  });
});

/**
 * The `/stats` tile grid (spec 016 US3 + 019 US8).
 *
 * `/stats` does not build its own tile table and its own money formatter inline in the route. Two
 * implementations of one format is how a figure changes shape the first time it updates — and the
 * moment the tiles became live, the patcher would have been the SECOND author of every string on
 * that page. So the table moved here, beside the strip's, and this pins the strings; `live.test.ts`
 * pins `counters.js` equal to them.
 */
describe("statsTiles", () => {
  it("resolves every tile against one payload, integer beside string", () => {
    // `cause` rides on every tile: it is what the page's liveness sentence is
    // computed from, so it is pinned here beside the strings rather than asserted only in the
    // suite that reads it. An exact `toEqual` is the point — a tile that quietly lost its cause
    // would take the disclosure with it.
    expect(statsTiles(STATS)).toEqual([
      {
        key: "sellers",
        label: "Sellers listed",
        format: "count",
        cause: "a new listing",
        raw: 1_234,
        text: "1,234",
      },
      {
        key: "slots_delivered",
        label: "Slots sold",
        format: "count",
        cause: "a settled sale",
        raw: 41,
        text: "41",
      },
      {
        key: "seconds_delivered",
        label: "Hours sold",
        format: "hours",
        cause: "a settled sale",
        raw: 91_800,
        text: "25.5",
      },
      {
        key: "buyers",
        label: "Distinct buyers",
        format: "count",
        cause: "a settled sale",
        raw: 87,
        text: "87",
      },
      {
        key: "time_gmv_minor",
        label: "Paid for time, all-time",
        format: "money",
        cause: "a settled sale",
        raw: 4_512_00,
        text: "$4,512.00",
      },
      {
        key: "claims_today",
        label: "Rank claims today",
        format: "count",
        cause: "a rank claim",
        raw: 9,
        text: "9",
      },
      {
        key: "tags_today",
        label: "Tags active today",
        format: "count",
        cause: "a rank claim",
        raw: 3,
        text: "3",
      },
      {
        key: "rank_spend_today_minor",
        label: "Rank spend today",
        format: "money",
        cause: "a rank claim",
        raw: 1_204_50,
        text: "$1,204.50",
      },
    ]);
  });

  /**
   * The tile order tells the story the page is making: supply, delivery, demand, then today's
   * rank lane. Pinned because a live patcher writes by KEY and would happily keep working while
   * the labels drifted onto the wrong figures.
   */
  it("keeps the story order the page argues in", () => {
    expect(statsTiles(STATS).map((tile) => tile.key)).toEqual([
      "sellers",
      "slots_delivered",
      "seconds_delivered",
      "buyers",
      "time_gmv_minor",
      "claims_today",
      "tags_today",
      "rank_spend_today_minor",
    ]);
  });

  /** Day 0 of a marketplace IS mostly zeroes, and hiding them is the opposite of the page's premise. */
  it("renders zeroes as zeroes", () => {
    const empty: Stats = {
      sellers: 0,
      slots_delivered: 0,
      seconds_delivered: 0,
      buyers: 0,
      time_gmv_minor: 0,
      claims_today: 0,
      tags_today: 0,
      rank_spend_today_minor: 0,
      currency: "USD",
    };
    expect(statsTiles(empty).map((tile) => tile.text)).toEqual([
      "0",
      "0",
      "0.0",
      "0",
      "$0.00",
      "0",
      "0",
      "$0.00",
    ]);
  });

  /**
   * Every tile carries a format the patcher can write. A tile whose format the client does not
   * know is one the page renders once and then freezes — silently, since a frozen number looks
   * exactly like a number that has not changed.
   */
  it("gives every tile a format counters.js can write", () => {
    expect(STATS_TILES).toHaveLength(8);
    for (const tile of STATS_TILES) {
      expect(["count", "hours", "money"]).toContain(tile.format);
      expect(tile.label.length).toBeGreaterThan(0);
    }
  });
});

/**
 * The page's claim about itself, held to the mechanism that has to make it true.
 *
 * `/stats` opens by saying its figures are computed live from the product's own database, and
 * that half is true: `GET /v1/stats` reads the tables the product runs on, so its figures match a
 * SELECT run straight against them, digit for digit. There is no mirror between the page and the
 * tables.
 *
 * The SECOND half is where a note can overstate. "The tiles update in place as the market moves"
 * is false for five of the eight: `src/live/counters.js` adds exactly one market listener —
 * `rank.claimed` — on the three topics [`COUNTER_TOPICS`] names; a settled sale publishes
 * `time.slot_won` and `escrow.released` on `seller/{handle}`, and nothing publishes a listing
 * site-wide at all. So five of the eight tiles move only when an unrelated rank claim happens to
 * land.
 *
 * These tests hold the page's sentence to that mechanism. They fail in BOTH directions: if
 * somebody gives sales a site-wide topic and wires the patcher to it, the counts here go wrong and
 * the prose has to be rewritten with the mechanism — which is the failure mode this exists for.
 */
describe("what /stats claims about its own liveness", () => {
  const statsRoute = () =>
    readFileSync(path.resolve(__dirname, "routes/stats.tsx"), "utf8")
      .replace(/\/\*[\s\S]*?\*\//g, "")
      .replace(/^\s*\/\/.*$/gm, "");

  it("labels every tile with the market event that moves it", () => {
    expect(STATS_TILES).toHaveLength(8);
    for (const tile of STATS_TILES) {
      expect(["a new listing", "a settled sale", "a rank claim"]).toContain(tile.cause);
    }
  });

  it("counts three streamed tiles and five that wait, in that order", () => {
    expect(streamedTiles().map((tile) => tile.key)).toEqual([
      "claims_today",
      "tags_today",
      "rank_spend_today_minor",
    ]);
    expect(unstreamedTiles().map((tile) => tile.key)).toEqual([
      "sellers",
      "slots_delivered",
      "seconds_delivered",
      "buyers",
      "time_gmv_minor",
    ]);
    // The unstreamed five are the FIRST five of the grid, which is what the page's sentence says.
    expect(STATS_TILES.slice(0, 5).map((tile) => tile.key)).toEqual(
      unstreamedTiles().map((tile) => tile.key),
    );
  });

  /**
   * The patcher's only market trigger, read off the shipped file rather than remembered.
   *
   * A control is included deliberately: a grep that finds nothing is indistinguishable from a
   * grep that was pointed at the wrong file, and this one is pointed at a file the test does not
   * otherwise touch.
   */
  it("has exactly one market listener in counters.js, and it is the rank claim", () => {
    const patcher = readFileSync(path.resolve(__dirname, "live/counters.js"), "utf8");
    const listeners = [...patcher.matchAll(/addEventListener\("([^"]+)"/g)].map((m) => m[1]);
    // The control: the file really was read, and it really does bind listeners.
    expect(listeners.length).toBeGreaterThan(0);
    // `open`, `error`, `sys.resync` and `sys.stale` are connection plumbing, not market events.
    const plumbing = ["open", "error", "sys.resync", "sys.stale"];
    const market = listeners.filter((name) => !plumbing.includes(name ?? ""));
    expect(market).toEqual(["rank.claimed"]);
    expect(STREAM_CAUSE).toBe("a rank claim");
  });

  it("subscribes only to board topics, which is why a sale cannot reach it", () => {
    expect(COUNTER_TOPICS.split(",").every((topic) => topic.startsWith("boards/"))).toBe(true);
    expect(COUNTER_TOPICS).not.toMatch(/seller\//);
  });

  it("states the split on the page, in the numbers the table produces", () => {
    const copy = statsRoute();
    expect(copy).toContain(
      "Computed live from the same database the product runs on, with no analytics mirror.",
    );
    // Three streamed, five that wait — the words, matched against the table above.
    expect(streamedTiles()).toHaveLength(3);
    expect(unstreamedTiles()).toHaveLength(5);
    expect(copy).toContain("Three of the eight tiles update in place");
    expect(copy).toContain("the first five tiles show what the server rendered");
    // And the sentence it replaced, which claimed all eight moved with the market, is gone.
    expect(copy).not.toContain("The tiles update in place as the market moves");
  });

  it("would catch the overclaim it exists for (a known-bad control)", () => {
    const overclaim = "The tiles update in place as the market moves";
    expect(overclaim).toContain("The tiles update in place as the market moves");
    expect(statsRoute()).not.toContain(overclaim);
  });
});

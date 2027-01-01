// SPDX-License-Identifier: Apache-2.0
/**
 * Tests for the pure helpers behind the home board and the /daily archive (`src/board-format.ts`).
 *
 * These are the pieces with real failure modes worth pinning: the date validator gates which
 * archive URLs cost an API round trip and which are refused as garbage; the href builder decides
 * what URL space the boards occupy (and therefore what gets indexed); the formatters decide what
 * a reader is told a number means. The route components around them are exercised end-to-end by
 * `e2e/home-and-daily.spec.ts` against the real stack — no DOM to fake here.
 */
import { describe, expect, it } from "vitest";

import {
  boardHref,
  countedEarnedNote,
  countedEarnedTitle,
  countedHoursNote,
  countedHoursTitle,
  countOf,
  dayLabel,
  isBoardDay,
  marketFrom,
  marketParam,
  money,
  moneyExact,
  scopeFrom,
  tagCardPath,
  timeSold,
  utcClock,
  utcDayOf,
  utcStamp,
} from "./board-format";

describe("isBoardDay", () => {
  it("accepts real calendar days in the wire shape", () => {
    expect(isBoardDay("2026-08-30")).toBe(true);
    expect(isBoardDay("1999-01-01")).toBe(true);
    expect(isBoardDay("2026-12-31")).toBe(true);
  });

  it("rejects everything that is not exactly YYYY-MM-DD", () => {
    expect(isBoardDay("")).toBe(false);
    expect(isBoardDay("not-a-date")).toBe(false);
    expect(isBoardDay("2026-8-30")).toBe(false); // unpadded
    expect(isBoardDay("2026-08-30T00:00:00Z")).toBe(false); // a datetime is not a day
    expect(isBoardDay("30-08-2026")).toBe(false);
    expect(isBoardDay("2026/08/30")).toBe(false);
    expect(isBoardDay(" 2026-08-30")).toBe(false);
  });

  /**
   * Shape-valid but calendar-false. These are the dangerous ones: they sail through a regex,
   * and only the API's 422 would catch them — one avoidable round trip per crawler probe.
   */
  it("rejects days that pass the shape but fail the calendar", () => {
    expect(isBoardDay("2026-13-01")).toBe(false); // month 13
    expect(isBoardDay("2026-00-10")).toBe(false); // month 0
    expect(isBoardDay("2026-04-31")).toBe(false); // April has 30
    expect(isBoardDay("2026-02-30")).toBe(false); // February never has 30
    expect(isBoardDay("2026-08-00")).toBe(false); // day 0
  });

  /**
   * The leap rule, all three clauses: /4 leaps, /100 does not, /400 does. A Date-based check
   * gets these right but silently remaps years below 100 — the reason the validator does its
   * own arithmetic — so the rule is pinned here directly.
   */
  it("knows the Gregorian leap rule", () => {
    expect(isBoardDay("2024-02-29")).toBe(true); // divisible by 4
    expect(isBoardDay("2026-02-29")).toBe(false); // ordinary year
    expect(isBoardDay("1900-02-29")).toBe(false); // divisible by 100
    expect(isBoardDay("2000-02-29")).toBe(true); // divisible by 400
  });
});

describe("utcDayOf", () => {
  it("names the UTC day, not the local one", () => {
    // 23:59 UTC and 00:01 UTC straddle the exact boundary the archive freezes on.
    expect(utcDayOf(new Date("2026-08-30T23:59:59Z"))).toBe("2026-08-30");
    expect(utcDayOf(new Date("2026-08-31T00:01:00Z"))).toBe("2026-08-31");
  });
});

describe("marketFrom / scopeFrom", () => {
  it("falls open to the defaults for anything unrecognised", () => {
    // The front page is the most shared URL in the product; a mangled query string must yield
    // the default board, never an error page.
    expect(marketFrom(undefined)).toBe("human");
    expect(marketFrom("agent")).toBe("agent");
    expect(marketFrom("Agent")).toBe("human");
    expect(marketFrom("robots")).toBe("human");
    expect(scopeFrom(undefined)).toBe("today");
    expect(scopeFrom("all")).toBe("all");
    expect(scopeFrom("alltime")).toBe("today");
  });
});

/**
 * One market per page, Humans by default. `?market=agents` names the other
 * board; the singular and `humans` are read too, so every spelling a reader types or an older link
 * carries lands on the board it names. Anything else falls open to Humans: `/` is the most shared
 * URL in the product, and a typo must land on the default board, never on an error.
 */
describe("marketFrom / marketParam", () => {
  it("reads both spellings of each market, and falls open to humans", () => {
    for (const human of [undefined, "", "human", "humans", "Agent", "robots"]) {
      expect(marketFrom(human)).toBe("human");
    }
    expect(marketFrom("agent")).toBe("agent");
    expect(marketFrom("agents")).toBe("agent");
  });

  it("names only the agent board in a URL", () => {
    expect(marketParam("human")).toBeNull();
    expect(marketParam("agent")).toBe("agents");
  });
});

describe("boardHref", () => {
  it("omits defaults, so today's board is the one bare address", () => {
    expect(boardHref({ market: "human", scope: "today" })).toBe("/today");
    expect(boardHref({ market: "human", scope: "all" })).toBe("/?scope=all");
  });

  it("names the agent board, and only the agent board", () => {
    expect(boardHref({ market: "agent", scope: "today" })).toBe("/?market=agents");
  });

  it("carries both dimensions when both are non-default", () => {
    // Switching market from the all-time view must not silently reset the scope.
    expect(boardHref({ market: "agent", scope: "all" })).toBe("/?market=agents&scope=all");
  });
});

describe("tagCardPath", () => {
  it("asks for the picture of the board on show, in the word the API reads", () => {
    expect(tagCardPath("rust", "human")).toBe("/og/tag/rust.png");
    expect(tagCardPath("rust", "agent")).toBe("/og/tag/rust.png?market=agent");
    expect(tagCardPath("c#", "team")).toBe("/og/tag/c%23.png?market=team");
  });
});

describe("money", () => {
  it("formats minor units as whole currency units", () => {
    expect(money(500)).toBe("$5");
    expect(money(25_000)).toBe("$250");
    expect(money(1_234_500)).toBe("$12,345");
  });

  it("respects the wire's currency code", () => {
    expect(money(500, "EUR")).toBe("€5");
  });
});

/**
 * The feed and the counters state amounts rather than compare magnitudes, so they keep the cents
 * the board columns drop. Rounding a receipt is a small lie in the one block whose whole job is
 * to be believed.
 */
describe("moneyExact", () => {
  it("keeps the cents the board's own formatter drops", () => {
    expect(moneyExact(1_250)).toBe("$12.50");
    expect(money(1_250)).toBe("$13"); // the board's rounding, for contrast
    expect(moneyExact(500)).toBe("$5.00");
    expect(moneyExact(0)).toBe("$0.00");
    expect(moneyExact(1_234_567)).toBe("$12,345.67");
  });

  it("respects the wire's currency code", () => {
    expect(moneyExact(1_250, "EUR")).toBe("€12.50");
  });
});

/**
 * Feed timestamps render absolute on the server. A relative label ("4 min ago") is true only at
 * the instant it is written, and this page is cached, crawled and left open in tabs — so the
 * server states the clock time and the browser, which has a live clock, renders the relative form.
 */
describe("utcClock", () => {
  it("states the UTC clock time of an RFC3339 instant", () => {
    expect(utcClock("2026-08-31T14:02:09Z")).toBe("14:02 UTC");
    expect(utcClock("2026-08-31T00:00:00.123456Z")).toBe("00:00 UTC");
    expect(utcClock("2026-08-31T23:59:59+00:00")).toBe("23:59 UTC");
  });

  it("passes anything that is not the wire shape through untouched", () => {
    // One odd-looking timestamp is survivable; a feed that throws on one is not.
    expect(utcClock("")).toBe("");
    expect(utcClock("not-a-time")).toBe("not-a-time");
    expect(utcClock("2026-08-31")).toBe("2026-08-31");
  });
});

describe("timeSold", () => {
  it("shows a dash for nothing sold, because a zero column reads as broken", () => {
    expect(timeSold(0)).toBe("—");
    expect(timeSold(-1)).toBe("—");
  });

  it("picks minutes below an hour and hours above", () => {
    expect(timeSold(300)).toBe("5m");
    expect(timeSold(3_599)).toBe("60m");
    expect(timeSold(5_400)).toBe("2h"); // rounds, same as the tag board it migrates from
    expect(timeSold(3_600_000)).toBe("1,000h");
  });
});

/**
 * The counted noun. Small, and it earns its own tests because the market it renders for has ONE
 * of nearly everything: the singular is not an edge case here, it is the case every visitor sees.
 */
describe("countOf", () => {
  it("agrees the noun with the number", () => {
    expect(countOf(0, "tag")).toBe("0 tags");
    expect(countOf(1, "tag")).toBe("1 tag");
    expect(countOf(2, "tag")).toBe("2 tags");
  });

  it("groups the digits, like every other figure on a board", () => {
    expect(countOf(2_032, "tag")).toBe("2,032 tags");
    expect(countOf(1_000_000, "claim")).toBe("1,000,000 claims");
  });

  it("takes an irregular plural rather than guessing one", () => {
    // Nothing on Ever Now counts these yet. The parameter exists so that the first noun the `-s`
    // rule gets wrong is a two-word change rather than a reason to interpolate by hand again —
    // which is how "1 tags" got onto the page in the first place.
    expect(countOf(1, "entry", "entries")).toBe("1 entry");
    expect(countOf(3, "entry", "entries")).toBe("3 entries");
  });
});

/**
 * "Ranked since" is the one board label that is a DATE rather than a duration, and that is the
 * property under test here: unlike "4 min ago", "3 Sep" is as true in cached HTML, in a crawler's
 * index and in a tab left open for a week as it was when the server flushed it. Nothing in the
 * live layer corrects it, so nothing may need to.
 */
describe("dayLabel", () => {
  const now = new Date("2026-09-05T10:00:00Z");

  it("names the UTC calendar day, day first, for a moment in this year", () => {
    expect(dayLabel("2026-09-03T10:04:00Z", now)).toBe("3 Sep");
    expect(dayLabel("2026-01-01T00:00:00Z", now)).toBe("1 Jan");
  });

  it("adds the year once it is not the current one", () => {
    expect(dayLabel("2025-12-31T23:59:59Z", now)).toBe("31 Dec 2025");
  });

  it("reads the day in UTC, not the runner's zone", () => {
    // 00:30 UTC on the 4th is still the 3rd in the Americas. The board runs on UTC days
    // (D74 2.16), so a label that moved with the reader's clock would name a different board.
    expect(dayLabel("2026-09-04T00:30:00Z", now)).toBe("4 Sep");
    // And the last half-hour of a UTC day is still that day, not tomorrow in Asia.
    expect(dayLabel("2026-09-04T23:30:00Z", now)).toBe("4 Sep");
  });

  it("passes anything that is not a moment through untouched", () => {
    expect(dayLabel("not-a-time", now)).toBe("not-a-time");
    expect(dayLabel("", now)).toBe("");
  });
});

/**
 * Every rounded label on a row — "3 Sep", "2 h ago" — owes the reader the number it rounded.
 * That is what the `title` carries, and it is always the unabridged form.
 */
describe("utcStamp", () => {
  it("spells the moment out in full, with the year and the zone", () => {
    expect(utcStamp("2026-09-03T10:04:09Z")).toBe("3 Sep 2026, 10:04 UTC");
    expect(utcStamp("2025-12-31T23:59:59.123456Z")).toBe("31 Dec 2025, 23:59 UTC");
  });

  it("keeps the year even for this year, because this is the form that does not round", () => {
    // The contrast with dayLabel above is the point: one label abridges, the other never does.
    const now = new Date("2026-09-05T10:00:00Z");
    expect(dayLabel("2026-09-03T10:04:09Z", now)).toBe("3 Sep");
    expect(utcStamp("2026-09-03T10:04:09Z")).toContain("2026");
  });

  it("passes anything that is not a moment through untouched", () => {
    expect(utcStamp("not-a-time")).toBe("not-a-time");
    expect(utcStamp("")).toBe("");
  });
});

describe("countedHoursNote", () => {
  it("says nothing for the seller the cap did not touch", () => {
    // The control for every assertion below, and the common case. A spread of clients means
    // nothing is trimmed, and a row that printed "all 120h counted" would turn the exception into
    // wallpaper on every line of the page.
    expect(countedHoursNote(432_000, false)).toBeNull();
  });

  it("names the counted figure when one buyer's share was trimmed", () => {
    expect(countedHoursNote(144_000, true)).toBe("40h counted");
  });

  it("speaks for a seller the LINKAGE rule caught but the cap did not", () => {
    // 🔴 The case FR-041's visible reason exists for, and the one it could not reach.
    //
    // A seller whose every sale went to their own second account has every row dropped before the
    // cap ever runs. `counted_hours(&[])` then returns delivered 0, counted 0, withheld 0 and
    // **`capped: false`** — so the note said nothing, the title it carries never rendered, and the
    // cell beside it printed the full unfiltered hours. The board ranked them on zero while
    // showing four hours and explaining neither: precisely the "worst of both" this function's own
    // doc comment says it exists to prevent.
    //
    // The cap is not the only thing that withholds hours, so it cannot be the only trigger.
    expect(countedHoursNote(0, false, 14_400)).toBe("none counted");
  });

  it("still says nothing when neither rule touched the seller", () => {
    // The control for the case above: an explicit zero exclusion must behave exactly like the
    // default. Without this, a note that fired on any defined third argument would pass the test
    // above and put a line on every row on the page.
    expect(countedHoursNote(432_000, false, 0)).toBeNull();
  });

  it("says 'no hours' rather than a dash when nothing counts at all", () => {
    // Not an edge case. One client is the WHOLE of a single-buyer seller's record, so `T − m = 0`
    // and the counted total is zero — the cap's strongest statement, and the one most likely to
    // be read. `timeSold(0)` is "—", which is right for an empty cell in a column of figures and
    // gibberish in a sentence: the row rendered "1h— counted" and its title read "Board standing
    // counts — of 1h delivered". Found by looking at a real seeded board, not by a test.
    expect(countedHoursNote(0, true)).toBe("none counted");
    expect(countedHoursTitle(3_600, 0, 3_600, "board-hours/1")).toContain(
      "counts no hours of 1h delivered",
    );
  });
});

describe("countedHoursTitle", () => {
  it("states both figures, the shortfall, and that nothing was refused", () => {
    const title = countedHoursTitle(432_000, 144_000, 288_000, "board-hours/1");
    expect(title).toContain("40h of 120h delivered");
    expect(title).toContain("80h is not counted");
    // FR-041 is the reason this sentence exists: a seller reading "40 of your 120" has one
    // question, and the answer is that they did nothing — the cap is about how concentrated a
    // record is, not about conduct. A title that named the trim without saying so would read as
    // an accusation.
    expect(title).toContain("the money was paid and kept");
    // FR-042: the definition travels with the figure, so a standing can be regenerated and argued
    // against rather than merely observed.
    expect(title).toContain("board-hours/1");
  });
});

describe("countedHoursTitle: a sale to the seller's own account", () => {
  it("names the exclusion separately from the cap", () => {
    // Two different accusations. The cap says a record is concentrated in one client, which is not
    // misconduct; an exclusion says a sale was to oneself, which is. A title that named only the
    // cap would tell somebody paying themselves the gentler of the two stories.
    const title = countedHoursTitle(14_400, 0, 14_400, "board-hours/1", 7_200);
    expect(title).toContain(
      "2h of that was bought from an account this market records as the seller's own",
    );
    expect(title).toContain("earns no board credit");
    // And the cap's sentence is still there, because both rules ran.
    expect(title).toContain("at most half");
  });

  it("does not offer the cap's sentence when the cap never ran", () => {
    // Every sale to the seller's own account: the linkage rule drops all of them, so the cap runs
    // over an empty list, withholds nothing and reports `capped: false`.
    //
    // No sentence follows with arithmetic about a rule that did not fire — and worse,
    // `timeSold(0)` is "—", so it would read *"so — is not counted here"*. Gibberish at the exact moment
    // the sentence matters most, which is the same defect `countedText` was written to fix one
    // clause earlier in this same string.
    const title = countedHoursTitle(14_400, 0, 0, "board-hours/1", 14_400);
    expect(title).toContain("counts no hours of 4h delivered");
    expect(title).toContain(
      "4h of that was bought from an account this market records as the seller's own",
    );
    expect(title).not.toContain("at most half");
    expect(title).not.toContain("is not counted here");
    // What is NOT in dispute still has to be said: FR-041 is explicit that the money, the fees and
    // the fulfilment are canonical and untouched. Dropping the cap's clause must not drop that.
    expect(title).toContain("the money was paid and kept");
    expect(title).toContain("board-hours/1");
  });

  it("says nothing about exclusions when there were none", () => {
    // The control, and the common case: an honest seller with one big client must not be told
    // anything that reads as an accusation.
    const title = countedHoursTitle(432_000, 144_000, 288_000, "board-hours/1");
    expect(title).not.toContain("the seller's own");
    expect(title).not.toContain("no board credit");
  });
});

describe("countedEarnedNote — FR-041's money half on a board row", () => {
  it("says nothing for the seller nothing was withheld from", () => {
    // The control, and the common case. A line on every row would turn the exception into
    // wallpaper — the same reason the hours note stays silent for an uncapped seller.
    expect(countedEarnedNote(500_000, 0)).toBeNull();
  });

  it("names the counted figure when earnings were withheld", () => {
    expect(countedEarnedNote(124_000, 416_000)).toBe("$1,240 counted");
  });

  it("says 'none counted' rather than a currency zero when nothing survived", () => {
    // `money(0)` renders a real amount, which reads as a rounding artefact rather than as the
    // statement it is: a seller whose every sale was to their own account counts NOTHING.
    expect(countedEarnedNote(0, 416_000)).toBe("none counted");
  });
});

describe("countedEarnedTitle", () => {
  it("keeps the money fact and names the credit separately", () => {
    const title = countedEarnedTitle(540_000, 124_000, 416_000, "board-earned/1");
    expect(title).toContain("$1,240 of $5,400 earned");
    expect(title).toContain(
      "$4,160 of that was bought from an account this market records as the seller's own",
    );
    // 🔑 The sentence that turns a divergence into a rule. This is the one figure a reader can
    // check against the seller's wallet, so the row says which of the two is the money.
    expect(title).toContain("the seller's own statement shows every cent of it");
    // FR-041 keeps the money, the fees and the fulfilment canonical, and the title says so — as a
    // claim about THIS RULE, which is the only thing this function knows anything about.
    expect(title).toContain("No money moved because of this");
    // FR-042: the definition travels with the figure.
    expect(title).toContain("board-earned/1");
  });

  /**
   * 🛑 **It may not say the sale was never refunded, because for this figure that is often false.**
   *
   * The title opened with *"Nothing was refunded"* — a claim about the buyer's money, made by a
   * function that is handed four integers and a version string. And it is wrong in exactly the case
   * that makes this figure differ from the hours one: `excludedMinor` comes from the settle kinds,
   * a refund posts nothing at all on the seller's account, so **a refunded sale keeps its credit
   * here** while leaving the hours entirely. The API says so three times as the reason the two
   * figures are not twins, and the tooltip was asserting its negation.
   *
   * The hours title's identical-looking clause is NOT the same claim and stays: the cap is an
   * allocation over delivered, unrefunded time, so "the money was paid and kept" is true of every
   * sale it describes.
   */
  it("makes no claim about whether the sale was refunded", () => {
    const title = countedEarnedTitle(540_000, 124_000, 416_000, "board-earned/1");
    expect(title).not.toContain("refund");
    // The control: the reassurance it replaced is still present, so the absence above is about the
    // claim and not about a sentence that stopped being written.
    expect(title).toContain("the earned figure is unchanged");
  });
});

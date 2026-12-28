// SPDX-License-Identifier: Apache-2.0
/**
 * The dollars→minor boundary (`money-input.ts`): the one place typed money becomes wire money.
 *
 * The load-bearing case is exactness: `70.35 * 100 !== 7035` in floats, and a parser built on
 * multiplication passes every round-number test while silently shaving cents off the rest. The
 * suite pins the digit-math property directly, alongside the refusals — a parser that accepts
 * "1e3" or "-5" as money is a different kind of wrong.
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";

import { describe, expect, it } from "vitest";

import {
  buyerFeeMinor,
  chargedMinor,
  D115_BUYER,
  D115_SELLER,
  type FeeBand,
  marginalFeeMinor,
  minorToDollars,
  parseDollarsToMinor,
} from "./money-input";

describe("parseDollarsToMinor", () => {
  it("parses whole dollars, one decimal, and two decimals", () => {
    expect(parseDollarsToMinor("70")).toEqual({ ok: true, minor: 7000 });
    expect(parseDollarsToMinor("70.5")).toEqual({ ok: true, minor: 7050 });
    expect(parseDollarsToMinor("70.50")).toEqual({ ok: true, minor: 7050 });
    expect(parseDollarsToMinor("0")).toEqual({ ok: true, minor: 0 });
    expect(parseDollarsToMinor("0.05")).toEqual({ ok: true, minor: 5 });
  });

  it("is exact where float multiplication is not", () => {
    // The reason this module exists: 70.35 * 100 === 7034.999999999999 in IEEE 754.
    expect(70.35 * 100).not.toBe(7035);
    expect(parseDollarsToMinor("70.35")).toEqual({ ok: true, minor: 7035 });
    // A classic second offender, same shape.
    expect(parseDollarsToMinor("19.99")).toEqual({ ok: true, minor: 1999 });
  });

  it("tolerates the decoration people type around money", () => {
    expect(parseDollarsToMinor(" $1,234.56 ")).toEqual({ ok: true, minor: 123456 });
    expect(parseDollarsToMinor("$70")).toEqual({ ok: true, minor: 7000 });
  });

  it("refuses everything that is not a plain dollar amount", () => {
    for (const bad of [
      "",
      "   ",
      "abc",
      "70.555",
      "-5",
      "5.",
      ".5",
      "1e3",
      "$-5",
      "12 34",
      "N a N",
    ]) {
      const parsed = parseDollarsToMinor(bad);
      expect(parsed.ok, `${JSON.stringify(bad)} must be refused`).toBe(false);
    }
  });

  it("refuses amounts beyond the safe-integer range instead of rounding them", () => {
    // 10^16 dollars → 10^18 minor: representable as a float, not as an exact integer.
    expect(parseDollarsToMinor("9".repeat(16)).ok).toBe(false);
    // The control: a merely large amount still parses exactly.
    expect(parseDollarsToMinor("999999999999")).toEqual({ ok: true, minor: 99_999_999_999_900 });
  });
});

describe("minorToDollars", () => {
  it("renders minor units as what a person would have typed", () => {
    expect(minorToDollars(7000)).toBe("70");
    expect(minorToDollars(7050)).toBe("70.50");
    expect(minorToDollars(5)).toBe("0.05");
    expect(minorToDollars(0)).toBe("0");
    expect(minorToDollars(123456)).toBe("1234.56");
  });

  it("round-trips through the parser", () => {
    for (const minor of [0, 5, 99, 100, 500, 7035, 7050, 123456, 99_999_999_999_900]) {
      const parsed = parseDollarsToMinor(minorToDollars(minor));
      expect(parsed).toEqual({ ok: true, minor });
    }
  });
});

// ── The buyer fee, and the two surfaces that quote it before the request ─────────────────────
//
// `buyerFeeMinor` exists because the dashboard's claim form and the auction lane's bid form both
// have to state a total BEFORE the call that computes one. It is a DISPLAY of the server's rule.
// What keeps it a display and not a second source of truth is this file plus its Rust twin,
// `crates/plugins/auction/tests/engine.rs::the_clients_integer_fee_rule_matches_charged_for`,
// which runs the SAME integer algorithm against `AuctionPolicy::charged_for` for every amount
// below — so if D72 §2.6's rounding ever moves, one of the two goes red.
describe("the buyer fee a purchase surface quotes", () => {
  /**
   * The amounts the Rust twin also runs. Chosen for the boundaries, not for coverage: a whole
   * number of cents at 5% (2000 → 100), the fractional-cent case the round-up exists for
   * (4999 → 249.95 ⇒ 250), the smallest sale D55 allows (500 → 25), a $1 claim, and the 1¢ case
   * where the round-up is a 100% surcharge, which is one of D90's stated reasons for a climb
   * minimum.
   */
  const CASES: readonly [amount: number, bps: number, charged: number][] = [
    [500, 500, 525],
    [800, 500, 840],
    [2_000, 500, 2_100],
    [4_999, 500, 5_249],
    [7_000, 500, 7_350],
    [7_560, 500, 7_938],
    [6_500, 500, 6_825],
    [1, 500, 2],
    [100, 500, 105],
    [1_234_567, 500, 1_296_296],
  ];

  it.each(CASES)("charges %i minor at %i bps as %i", (amount, bps, charged) => {
    expect(chargedMinor(amount, bps)).toBe(charged);
    expect(buyerFeeMinor(amount, bps)).toBe(charged - amount);
  });

  it("rounds UP whenever a fraction of a cent exists, and never otherwise", () => {
    // The rule D72 §2.6 states, exercised at the boundary from both sides: 4,000 × 5% is exactly
    // 200 and gains no phantom cent; 4,001 × 5% is 200.05 and becomes 201.
    expect(buyerFeeMinor(4_000, 500)).toBe(200);
    expect(buyerFeeMinor(4_001, 500)).toBe(201);
  });

  it("refuses to invent a fee from a rate or an amount that is not one", () => {
    // A zero rate is how an older payload — or a misconfigured deployment — reaches this code.
    // The surfaces read a zero as "say nothing", which is why zero and not a guess is correct.
    expect(buyerFeeMinor(2_000, 0)).toBe(0);
    expect(buyerFeeMinor(0, 500)).toBe(0);
    expect(buyerFeeMinor(-100, 500)).toBe(0);
    expect(buyerFeeMinor(Number.NaN, 500)).toBe(0);
    expect(buyerFeeMinor(Number.MAX_SAFE_INTEGER, 500)).toBe(0);
  });

  it("agrees with the plain-script mirror in src/live/market.js, line for line", () => {
    // `market.js` has no module system and a gzipped budget, so the rule is written out there by
    // hand. This is the assertion that stops the copy drifting: the same expression, read out of
    // the shipped source and evaluated, against the exported helper.
    const script = readFileSync(join(import.meta.dirname, "live", "market.js"), "utf8");
    for (const shape of [
      /const low = Math\.min\(room, minor\);/,
      /const n = low \* starter \+ \(minor - low\) \* pro;/,
      /Math\.floor\(n \/ 10000\) \+ \(n % 10000 > 0 \? 1 : 0\)/,
    ]) {
      expect(
        script.match(shape),
        "the mirrored rule in market.js changed shape — re-read it before editing this",
      ).not.toBeNull();
    }
    // The same expression, transliterated: a flat rate is the band with no threshold.
    const mirror = (minor: number, basis: number, band: FeeBand) => {
      const room = Math.max(band.threshold_minor - basis, 0);
      const low = Math.min(room, minor);
      const n = low * band.starter_bps + (minor - low) * band.pro_bps;
      return Math.floor(n / 10000) + (n % 10000 > 0 ? 1 : 0);
    };
    for (const [amount, bps] of CASES) {
      const flat = { threshold_minor: 0, starter_bps: bps, pro_bps: bps };
      expect(mirror(amount, 0, flat)).toBe(buyerFeeMinor(amount, bps));
    }
    for (const [price, volume, buyer] of PARITY) {
      expect(mirror(price, volume, D115_BUYER)).toBe(buyer);
    }
  });
});

/**
 * The fixed table `ever_now_core::fees::tests::parity_table` pins in Rust:
 * `(price, volume, buyer fee, seller fee)`, minor units (FR-002: three implementations, one cent).
 */
const PARITY: readonly (readonly [number, number, number, number])[] = [
  [500, 0, 25, 50],
  [10_000, 0, 500, 1_000],
  [10_000, 95_000, 400, 750],
  [10_000, 120_000, 300, 500],
  [1_001, 0, 51, 101],
  [101, 99_970, 4, 7],
  [123_457, 0, 5_704, 11_173],
  [123_457, 50_000, 4_704, 8_673],
  [99_999, 1, 5_000, 10_000],
  [2_000_000, 100_000, 60_000, 100_000],
];

describe("D115's marginal fee", () => {
  it("matches the Rust parity table on both sides", () => {
    for (const [price, volume, buyer, seller] of PARITY) {
      expect(marginalFeeMinor(price, volume, D115_BUYER), `buyer ${price} at ${volume}`).toBe(
        buyer,
      );
      expect(marginalFeeMinor(price, volume, D115_SELLER), `seller ${price} at ${volume}`).toBe(
        seller,
      );
    }
  });

  it("states the acceptance figures", () => {
    // A buyer at $950 buying a $100 slot pays $4.00; at $0, $5.00; at $1,200, $3.00.
    expect(marginalFeeMinor(10_000, 95_000, D115_BUYER)).toBe(400);
    expect(marginalFeeMinor(10_000, 0, D115_BUYER)).toBe(500);
    expect(marginalFeeMinor(10_000, 120_000, D115_BUYER)).toBe(300);
    // A seller's $600 then $500: $60, then $45.
    expect(marginalFeeMinor(60_000, 0, D115_SELLER)).toBe(6_000);
    expect(marginalFeeMinor(50_000, 60_000, D115_SELLER)).toBe(4_500);
  });
});

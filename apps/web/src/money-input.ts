// SPDX-License-Identifier: Apache-2.0
/**
 * Dollars as typed → integer minor units: the ONE boundary where display money becomes wire money.
 *
 * Money crosses every wire in this product as an integer of minor units (D72); people type
 * dollars. Something has to convert, and the rule is that it happens exactly once — here — and by
 * DIGIT MATH: the string never becomes a float on the way in, because `70.35 * 100` is
 * `7034.999…` in IEEE 754 and a floor that loses a cent at the boundary is wrong in the way that
 * matters most. The final digits-to-integer step uses `Number` on a pure digit string, which is
 * exact for anything within `Number.MAX_SAFE_INTEGER` — and anything beyond it is refused, not
 * rounded.
 *
 * USD only, two minor digits, matching the API (D72: no conversion anywhere; only USD exists).
 * When a second currency lands, its exponent arrives here as a parameter — not as a table of
 * special cases scattered through form handlers.
 */

/** The parse verdict: an exact integer of minor units, or an error written for the person typing. */
export type ParsedMinor =
  | { readonly ok: true; readonly minor: number }
  | { readonly ok: false; readonly error: string };

/**
 * Parses a dollars-and-cents string ("70", "70.5", "$1,234.56") to integer minor units.
 *
 * Tolerates what people actually type around a number — whitespace, a leading `$`, comma
 * grouping — and refuses everything else: signs, exponents, third decimals, a bare dot. A refusal
 * names what was expected, because a form that answers "invalid" teaches nothing.
 */
export function parseDollarsToMinor(input: string): ParsedMinor {
  const cleaned = input.trim().replace(/^\$/, "").replaceAll(",", "");
  if (cleaned === "") {
    return { ok: false, error: "enter an amount in dollars, e.g. 70 or 70.50" };
  }
  const match = /^(\d+)(?:\.(\d{1,2}))?$/.exec(cleaned);
  if (!match) {
    return {
      ok: false,
      error: `"${input.trim()}" is not a dollar amount: use digits with at most two decimals, e.g. 70 or 70.50`,
    };
  }
  const whole = match[1] ?? "";
  const cents = (match[2] ?? "").padEnd(2, "0");
  // Digit concatenation, not multiplication: "70" + "35" → 7035, exactly.
  const minor = Number(`${whole}${cents}`);
  if (!Number.isSafeInteger(minor)) {
    return { ok: false, error: "that amount is beyond what money can carry" };
  }
  return { ok: true, minor };
}

/**
 * Minor units back to an editable dollars value: 7050 → "70.50", 7000 → "70", 5 → "0.05".
 *
 * The inverse of the parser, for prefilling edit forms — same digit math, no division. Whole
 * dollars drop the ".00" because that is what a person would have typed; the parser accepts both.
 */
export function minorToDollars(minor: number): string {
  const negative = minor < 0;
  let digits = String(Math.abs(minor));
  while (digits.length < 3) digits = `0${digits}`;
  const cents = digits.slice(-2);
  const whole = digits.slice(0, -2);
  const amount = cents === "00" ? whole : `${whole}.${cents}`;
  return negative ? `-${amount}` : amount;
}

/**
 * The buyer fee on an amount, in minor units — D72 §2.6's round-up, in exact integer arithmetic.
 *
 * # Why this exists on the client at all
 *
 * Two purchase surfaces must state the total BEFORE the request that computes it: the dashboard's
 * rank-claim form, and the auction lane's bid form. Naming a percentage and stopping —
 * *"You pay the full amount you enter, now"*, *"A 5% buyer fee is added on top of a winning
 * bid"* — would leave the first number on the payment step, after the decision. On the
 * claim form that was worse than vague: entering 8.00 charged 8.40, and the sentence above the
 * box said the entry was the whole charge.
 *
 * It is a DISPLAY of the server's rule, never a second source of truth. The rate arrives on the
 * wire as basis points (`AuctionMarket.buyer_fee_bps`, `RankPolicyView.buyer_fee_bps`) from the
 * one policy struct the money path reads, and both surfaces assert the figure they render against
 * the API's own `charged_minor` in a test, so the two cannot drift.
 *
 * # Why integer arithmetic and not `Math.ceil(minor * bps / 10000)`
 *
 * The product `minor * bps` is exact for every amount money can carry, but dividing it by 10,000
 * is not: the quotient can land a hair below a whole number and `Math.ceil` would then return the
 * cent BELOW the one the server charges. Splitting into quotient and remainder keeps every
 * operation on integers, and the round-up becomes "was there a remainder at all".
 *
 * The rule is mirrored — necessarily, not carelessly — in `src/live/market.js`, which is a plain
 * script with no module system and a gzipped budget. `money-input.test.ts` pins the pair.
 */
export function buyerFeeMinor(minor: number, bps: number): number {
  if (!Number.isFinite(minor) || !Number.isFinite(bps) || minor <= 0 || bps <= 0) return 0;
  const product = Math.round(minor) * Math.round(bps);
  if (!Number.isSafeInteger(product)) return 0;
  return Math.floor(product / 10_000) + (product % 10_000 > 0 ? 1 : 0);
}

/**
 * What a buyer's card is charged for an amount: the amount plus [`buyerFeeMinor`].
 *
 * Named for the sentence it produces — "you'll be charged $X" — so no surface has to remember
 * which way the fee goes. It goes ON TOP for the buyer (D32) and comes OUT of the seller's side;
 * a helper that just said "fee" would eventually be used for both.
 */
export function chargedMinor(minor: number, bps: number): number {
  return minor + buyerFeeMinor(minor, bps);
}

/**
 * One side of D115's fee schedule, as `GET /v1/fees` and the market payload's `buyer_fee` send it:
 * the monthly threshold and the two rates, in basis points.
 */
export interface FeeBand {
  readonly threshold_minor: number;
  readonly starter_bps: number;
  readonly pro_bps: number;
}

/** D115's buyer side, for a payload that predates the schedule on the wire. */
export const D115_BUYER: FeeBand = { threshold_minor: 100_000, starter_bps: 500, pro_bps: 300 };
/** D115's seller side. */
export const D115_SELLER: FeeBand = { threshold_minor: 100_000, starter_bps: 1_000, pro_bps: 500 };

/**
 * D115's marginal fee on `minor` for someone whose volume already counted this calendar month is
 * `volumeMinor`: the part of the price under the threshold at the Starter rate, the rest at the
 * Pro rate, rounded up ONCE over the whole (FR-001, FR-002).
 *
 * The same integer rule as `ever_now_core::FeeBand::fee`, and as `src/live/market.js`, which cannot
 * import this; `money-input.test.ts` pins all three against the Rust parity table.
 */
export function marginalFeeMinor(minor: number, volumeMinor: number, band: FeeBand): number {
  if (!Number.isFinite(minor) || minor <= 0) return 0;
  const price = Math.round(minor);
  const room = Math.max(band.threshold_minor - Math.max(Math.round(volumeMinor) || 0, 0), 0);
  const starter = Math.min(room, price);
  const numerator = starter * band.starter_bps + (price - starter) * band.pro_bps;
  if (!Number.isSafeInteger(numerator)) return 0;
  return Math.floor(numerator / 10_000) + (numerator % 10_000 > 0 ? 1 : 0);
}

/** A rate in basis points as the percentage people read: 500 → "5", 250 → "2.5". */
export function percentLabel(bps: number): string {
  const whole = Math.trunc(bps / 100);
  const fraction = bps % 100;
  if (fraction === 0) return String(whole);
  return `${whole}.${String(fraction).padStart(2, "0")}`;
}

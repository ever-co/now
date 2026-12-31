// SPDX-License-Identifier: Apache-2.0
/**
 * A seller's standard price beside a lower minimum bid (spec 049).
 *
 * The API prices the standard rate for the block on sale (`standard_price_minor`), so nothing here
 * multiplies a rate by a duration. What is decided here is only whether there is a comparison to
 * show: a floor follows the last sale (D9), so it can pass the standard price, and then the page says
 * nothing about a discount that is not there.
 */

export type StandardPrice = {
  /** The standard price of the block on sale, in minor units. */
  readonly minor: number;
  /** How far under it the asking price is, in whole percent, rounded down. */
  readonly percentUnder: number;
};

/**
 * The standard price to show beside `askMinor`, or `null` when there is none, or none above it.
 *
 * Rounded down: "69% off" is a claim about money, and 69.4% must not read as 70%.
 */
export function standardPrice(
  standardMinor: number | null | undefined,
  askMinor: number,
): StandardPrice | null {
  if (typeof standardMinor !== "number" || standardMinor <= askMinor) return null;
  const percentUnder = Math.floor(((standardMinor - askMinor) * 100) / standardMinor);
  return { minor: standardMinor, percentUnder };
}

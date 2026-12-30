// SPDX-License-Identifier: Apache-2.0
/** When a standard price is worth stating beside what a buyer pays, and by how much (spec 049). */
import { describe, expect, it } from "vitest";

import { standardPrice } from "./market/standard";

describe("a standard price beside the asking price", () => {
  it("rounds the saving down, so it is never overstated", () => {
    expect(standardPrice(4_900, 1_500)).toEqual({ minor: 4_900, percentUnder: 69 });
    expect(standardPrice(3_900, 1_500)).toEqual({ minor: 3_900, percentUnder: 61 });
    expect(standardPrice(10_000, 9_950)).toEqual({ minor: 10_000, percentUnder: 0 });
  });

  it("is nothing when there is none, or none above the asking price", () => {
    for (const standard of [undefined, null, 1_500, 1_499, 0]) {
      expect(standardPrice(standard, 1_500)).toBeNull();
    }
  });
});

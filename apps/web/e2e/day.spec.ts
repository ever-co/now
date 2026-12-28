// SPDX-License-Identifier: Apache-2.0
/** The guard that keeps a claim and what is read back of it on one UTC day (`helpers.ts`). */
import { expect, test } from "@playwright/test";
import { untilTheDayIsClear } from "./day";

const at = (time: string) => Date.parse(`2026-12-24T${time}Z`);

test("a test waits for the new UTC day only when the old one could end inside it", () => {
  // Midnight falls within the test's 30 seconds: it starts one second into the new day.
  expect(untilTheDayIsClear(at("23:59:58.000"), 30_000)).toBe(3_000);
  expect(untilTheDayIsClear(at("23:59:30.000"), 30_000)).toBe(31_000);
  // A longer test starts to wait earlier.
  expect(untilTheDayIsClear(at("23:58:00.000"), 150_000)).toBe(121_000);
  // The controls: the last moment that still fits, the first of the day, and the middle of it.
  expect(untilTheDayIsClear(at("23:59:29.999"), 30_000)).toBe(0);
  expect(untilTheDayIsClear(at("00:00:00.000"), 30_000)).toBe(0);
  expect(untilTheDayIsClear(at("12:00:00.000"), 150_000)).toBe(0);
  // No limit at all still leaves a minute.
  expect(untilTheDayIsClear(at("23:59:10.000"), 0)).toBe(51_000);
});

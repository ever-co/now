// SPDX-License-Identifier: Apache-2.0
/** The one piece of clock arithmetic the suite needs, apart from `helpers.ts` so it can be tested. */

const DAY_MS = 86_400_000;
/** Past midnight, so the API and the database have crossed it too. */
const MARGIN_MS = 1_000;

/**
 * How long a test that is bound to one UTC day waits before it starts: until the next day when
 * midnight falls within `limitMs`, the test's own time limit, and not at all otherwise.
 *
 * Playwright's 0 means "no limit"; such a test is given a minute.
 */
export function untilTheDayIsClear(nowMs: number, limitMs: number): number {
  const left = DAY_MS - (nowMs % DAY_MS);
  return left <= (limitMs || 60_000) ? left + MARGIN_MS : 0;
}

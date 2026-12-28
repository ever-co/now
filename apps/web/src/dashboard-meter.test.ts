// SPDX-License-Identifier: Apache-2.0
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import {
  decimalMinor,
  displayMinor,
  earnedNano,
  formatMinor,
  instantNs,
  type Sync,
  scaled,
  slotIsRunning,
} from "./dashboard/meter";

type Vector = {
  readonly label: string;
  readonly client_now: string;
  readonly skew_ns: string;
  readonly sync: Sync;
  readonly expected_earned_nano: string;
  readonly expected_display_minor: string;
};

/**
 * A subset of Ever Pay's shared ticker vectors (`contracts/vectors/ticker.json` in the Ever Pay
 * repository: the three worked examples and every 25th generated one). The meter
 * must agree with Ever Pay's engine on every one, to the nanominor.
 */
const vectors: Vector[] = JSON.parse(
  readFileSync(join(import.meta.dirname, "dashboard", "meter.vectors.json"), "utf8"),
);

describe("the live meter's arithmetic", () => {
  it("has vectors to be held to", () => {
    expect(vectors.length).toBeGreaterThan(40);
    expect(vectors.map((v) => v.label)).toEqual(
      expect.arrayContaining(["at settled_through", "sixty seconds later", "clamped at stops_at"]),
    );
  });

  for (const vector of vectors) {
    it(`agrees with Ever Pay: ${vector.label} @ ${vector.client_now}`, () => {
      const earned = earnedNano(vector.sync, instantNs(vector.client_now), BigInt(vector.skew_ns));
      expect(earned.toString()).toBe(vector.expected_earned_nano);
      expect(displayMinor(earned).toString()).toBe(vector.expected_display_minor);
    });
  }

  it("works the doc's own example: $29.06, then $31.06 a minute later, then stops at $245.36", () => {
    const sync: Sync = {
      flow: "flow_x",
      settled: "29.06",
      residue_nano: "666666666",
      rate: { num: "10", den: "3" },
      currency: "USD",
      state: "accruing",
      settled_through: "2026-10-31T14:14:32.000000000Z",
      stops_at: "2026-10-31T16:02:41.000000000Z",
      server_now: "2026-10-31T14:14:32.004000000Z",
    };
    const at = (text: string) => formatMinor(displayMinor(earnedNano(sync, instantNs(text))));
    expect(at("2026-10-31T14:14:32.000000000Z")).toBe("$29.06");
    expect(at("2026-10-31T14:15:32.000000000Z")).toBe("$31.06");
    expect(at("2026-10-31T16:02:41.000000000Z")).toBe("$245.36");
    // The clamp: an hour past `stops_at` shows the same number, never more.
    expect(at("2026-10-31T17:02:41.000000000Z")).toBe("$245.36");
    // Not accruing: nothing ticks.
    expect(
      formatMinor(
        displayMinor(
          earnedNano({ ...sync, state: "paused" }, instantNs("2026-10-31T15:00:00.000000000Z")),
        ),
      ),
    ).toBe("$29.06");
  });

  it("keeps nanoseconds a double would lose, and rounds down", () => {
    expect(instantNs("2026-10-31T14:00:00.123456789Z") % 1_000_000_000n).toBe(123_456_789n);
    expect(instantNs("2026-10-31T14:00:00Z") % 1_000_000_000n).toBe(0n);
    expect(displayMinor(2_906_999_999_999n)).toBe(2906n);
    expect(decimalMinor("0.5")).toBe(50n);
    expect(() => decimalMinor("0.001")).toThrow();
    expect(formatMinor(123_456_789n)).toBe("$1,234,567.89");
    expect(formatMinor(5n)).toBe("$0.05");
  });

  it("shows each side its own share, exactly, in the flow's currency", () => {
    // $1.00 earned at the slot's rate (10⁹ nanominor per cent).
    const earned = 100n * 1_000_000_000n;
    // The seller sees it net of a 10% fee leg; the buyer sees it with a 5% fee leg.
    expect(formatMinor(displayMinor(scaled(earned, { num: "9", den: "10" })))).toBe("$0.90");
    expect(formatMinor(displayMinor(scaled(earned, { num: "21", den: "20" })))).toBe("$1.05");
    // Rounded down, never up: 2/3 of a cent is no cent.
    expect(displayMinor(scaled(1_000_000_000n, { num: "2", den: "3" }))).toBe(0n);
    // No scale is the identity; the symbol follows the currency, a stranger by its code.
    expect(formatMinor(displayMinor(scaled(earned, null)))).toBe("$1.00");
    expect(formatMinor(150n, "EUR")).toBe("€1.50");
    expect(formatMinor(150n, "CHF")).toBe("CHF 1.50");
  });

  it("shows a meter only inside the slot's window", () => {
    const slot = { start_at: "2026-11-06T12:00:00Z", end_at: "2026-11-06T13:00:00Z" };
    expect(slotIsRunning(slot, new Date("2026-11-06T12:30:00Z"))).toBe(true);
    expect(slotIsRunning(slot, new Date("2026-11-06T11:59:59Z"))).toBe(false);
    expect(slotIsRunning(slot, new Date("2026-11-06T13:00:00Z"))).toBe(false);
  });
});

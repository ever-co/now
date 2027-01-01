// SPDX-License-Identifier: Apache-2.0
import { describe, expect, it } from "vitest";
import type { ApiKeyRow } from "../server/my";
import { keyUsage } from "./key-usage";

const key: ApiKeyRow = {
  id: "01KEY",
  name: "booking-agent",
  prefix: "ever_now_live_ab12",
  per_bid_max_minor: 5_000,
  per_day_max_minor: 20_000,
  approval_threshold_minor: null,
  currency: "USD",
  created_at: "2026-11-02T10:00:00Z",
  last_used_at: "2026-11-20T10:00:00Z",
  revoked_at: null,
  spent_minor: 1_250,
  spent_total_minor: 14_000,
};

describe("what a key used", () => {
  it("reads the day against its limit, and says the whole", () => {
    expect(keyUsage(key, 24)).toBe(
      "Used 12.50 USD of 200 USD in the last 24 hours, 140 USD since it was issued",
    );
  });

  it("says a zero day when the key spent before it", () => {
    expect(keyUsage({ ...key, spent_minor: 0 }, 24)).toBe(
      "Used 0 USD of 200 USD in the last 24 hours, 140 USD since it was issued",
    );
  });

  it("says nothing used for a key that never spent", () => {
    expect(keyUsage({ ...key, spent_minor: 0, spent_total_minor: 0 }, 24)).toBe(
      "Nothing used so far",
    );
  });

  it("leaves the daily limit out of a revoked key", () => {
    const revoked = { ...key, revoked_at: "2026-11-21T10:00:00Z" };
    expect(keyUsage(revoked, 24)).toBe("Used 140 USD since it was issued");
  });

  it("claims no figure the API did not send", () => {
    const { spent_minor: _, spent_total_minor: __, ...older } = key;
    expect(keyUsage(older, 24)).toBeNull();
  });
});

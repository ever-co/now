// SPDX-License-Identifier: Apache-2.0
/**
 * What a buyer of a workspace's account gets (spec 039): the console's choice, and the one write it makes.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// `@solidjs/start/http` pulls `server-only`, which this workspace does not install.
vi.mock("@solidjs/start/http", () => ({
  getCookie: (name: string) => (name === "ever_now_session" ? "sess-console" : undefined),
}));

import { canSellHours, parseSettlement, settlementLine } from "./dashboard/settlement";
import type { WorkspaceListing } from "./dashboard/workspace";
import { setSettlement } from "./server/workspace";

const listing = (over: Partial<WorkspaceListing> = {}): WorkspaceListing => ({
  block_minutes: 60,
  floor_minor: 2_900,
  currency: "USD",
  lead_minutes: 30,
  escrow: false,
  paused: false,
  start_rule: "queue",
  mode: "fixed_price",
  settlement: "block",
  pool_validity_days: null,
  version: "v7",
  ...over,
});

describe("the choice", () => {
  it("is offered on a fixed price that is paid at the sale", () => {
    expect(canSellHours(listing())).toBe(true);
    expect(canSellHours(listing({ mode: "auction" }))).toBe(false);
    expect(canSellHours(listing({ escrow: true }))).toBe(false);
  });

  it("says how the account is sold now", () => {
    expect(settlementLine(listing())).toBe("sold as 60-minute blocks");
    const hours = listing({ settlement: "pool", pool_validity_days: 90 });
    expect(settlementLine(hours)).toBe("sold as hours to use within 90 days");
  });

  it("takes 30 to 365 whole days, and names them in a refusal", () => {
    for (const days of ["30", " 90 ", "365"]) {
      expect(parseSettlement("pool", days)).toEqual({
        ok: true,
        terms: { settlement: "pool", pool_validity_days: Number(days) },
      });
    }
    for (const days of ["29", "366", "", "1.5", "-90", "ninety"]) {
      const refused = parseSettlement("pool", days);
      expect(refused.ok, days).toBe(false);
      if (!refused.ok) expect(refused.error).toContain("from 30 to 365");
    }
    // A block has no days, so whatever stands in that box is not asked about.
    expect(parseSettlement("block", "")).toEqual({ ok: true, terms: { settlement: "block" } });
    expect(parseSettlement("", "90").ok).toBe(false);
  });
});

describe("the write", () => {
  let calls: { method: string; headers: Record<string, string>; body: unknown }[] = [];
  let status = 200;

  beforeEach(() => {
    calls = [];
    status = 200;
    vi.stubGlobal("fetch", async (_: string, init: RequestInit = {}) => {
      const method = init.method ?? "GET";
      const body = typeof init.body === "string" ? JSON.parse(init.body) : null;
      calls.push({ method, headers: init.headers as Record<string, string>, body });
      const answer = status === 200 ? listing() : { code: "gone", detail: "gone: no listing" };
      return new Response(JSON.stringify(answer), {
        status,
        headers: { "content-type": "application/json" },
      });
    });
  });

  afterEach(() => vi.unstubAllGlobals());

  it("sends the listing's own terms with the choice, under the version they were read at", async () => {
    const terms = { settlement: "pool", pool_validity_days: 60 } as const;
    expect((await setSettlement("w1", "a1", terms)).ok).toBe(true);
    expect(calls.map((call) => call.method)).toEqual(["GET", "PUT"]);
    expect(calls[1]?.headers["if-match"]).toBe('"v7"');
    expect(calls[1]?.headers["ever-now-workspace"]).toBe("w1");
    // Nothing else of the listing is named, so nothing else of it can change.
    expect(calls[1]?.body).toEqual({
      block_minutes: 60,
      floor_minor: 2_900,
      currency: "USD",
      lead_minutes: 30,
      escrow: false,
      ...terms,
    });
  });

  it("writes nothing when the listing cannot be read", async () => {
    status = 404;
    expect((await setSettlement("w1", "a1", { settlement: "block" })).ok).toBe(false);
    expect(calls.map((call) => call.method)).toEqual(["GET"]);
  });
});

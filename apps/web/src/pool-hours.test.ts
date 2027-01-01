// SPDX-License-Identifier: Apache-2.0
/**
 * A purchase of hours in words (spec 039): each state the API answers with, and the two dashboard rules
 * that differ from a block's. Every sentence is checked beside the state it must not be said in.
 */
import { describe, expect, it } from "vitest";

import { cancelState } from "./dashboard/cancellation";
import { purchaseState } from "./dashboard/lifecycle";
import { recentActivity, slotSeconds } from "./dashboard/summary";
import {
  type BoughtHours,
  bookedText,
  boughtState,
  canCallOff,
  hoursFacts,
  hoursHref,
  hoursText,
  moneyBackLine,
} from "./pools/hours";
import type { Overview, PurchaseSummary } from "./server/my";

const STARTS = "2027-01-04T09:00:00Z";
const LAST_DAY = "2027-04-04T09:00:00Z";
const at = (iso: string) => new Date(iso);
const BEFORE = at("2027-01-03T09:00:00Z");
const DURING = at("2027-01-20T09:00:00Z");

/** Ten hours for $290.00, two and a half of them used. */
const held = (over: Partial<BoughtHours> = {}): BoughtHours => ({
  status: "active",
  minutes_total: 600,
  used_minutes: 150,
  refunded_minutes: 0,
  remaining_minutes: 450,
  currency: "USD",
  price_minor: 29_000,
  buyer_fee_minor: 1_450,
  starts_at: STARTS,
  expires_at: LAST_DAY,
  closed_at: null,
  refunded_minor: 0,
  money_back: { state: "available", until: "2027-02-01T09:00:00Z" },
  ...over,
});

/** Four hours of a trial, which cost a fee and no price. */
const trial = (over: Partial<BoughtHours> = {}) =>
  held({
    trial: true,
    minutes_total: 240,
    used_minutes: 60,
    remaining_minutes: 180,
    price_minor: 0,
    buyer_fee_minor: 0,
    money_back: { state: "unavailable", code: "not_covered", why: "this is a trial" },
    ...over,
  });

const untouched = held({ used_minutes: 0, remaining_minutes: 600 });

describe("the hours of a trial", () => {
  it("names each state without promising its seller or its buyer any money", () => {
    const states = [
      trial(),
      trial({ used_minutes: 0, remaining_minutes: 240 }),
      trial({ status: "expired" }),
      trial({ status: "closed", used_minutes: 240, remaining_minutes: 0 }),
      trial({ status: "refunded", used_minutes: 0, remaining_minutes: 0 }),
      trial({ status: "void", used_minutes: 0, remaining_minutes: 0 }),
    ];
    const words = states.map((state) => boughtState(state, BEFORE));
    expect(words.map((state) => state.label)).toEqual([
      "In use",
      "Booked",
      "Ended",
      "Used up",
      "Cancelled",
      "Not paid",
    ]);
    for (const { detail } of words) expect(detail).not.toContain("paid to the seller");
    expect(words[0]?.detail).toContain("3 h of 4 h of this trial left");
    expect(words[2]?.detail).toContain("have expired");
    expect(words[5]?.detail).toContain("Nothing was charged");
    // The control: what a purchase leaves unused is paid to the seller.
    expect(boughtState(held({ status: "expired" }), DURING).detail).toContain("paid to the seller");
  });

  it("is the seller's to call off, never its buyer's", () => {
    const unused = { used_minutes: 0, remaining_minutes: 240 };
    expect(canCallOff(trial(unused), BEFORE)).toBe(false);
    expect(canCallOff(untouched, BEFORE)).toBe(true);
  });

  it("says what becomes of its fee, once, and nothing when it went back", () => {
    expect(moneyBackLine(trial())).toContain("not refundable, unless the seller cancels");
    expect(moneyBackLine(trial({ status: "refunded" }))).toBeNull();
    expect(moneyBackLine(trial({ status: "void" }))).toBeNull();
    expect(hoursFacts(trial())[0]).toEqual({ label: "Trial", value: "4 h" });
  });

  it("is read from its hours in the purchase list, and a block trial from its dates", () => {
    const row = (pool: BoughtHours | null) =>
      ({
        status: "scheduled",
        release_state: "none",
        start_at: STARTS,
        end_at: LAST_DAY,
        trial_application_id: "01JTRIAL",
        pool,
      }) as unknown as PurchaseSummary;
    expect(purchaseState(row(trial()), DURING).detail).toContain("3 h of 4 h");
    expect(purchaseState(row(null), DURING).detail).toContain("This trial is running");
  });
});

describe("hours as a person counts them", () => {
  it("says whole hours, and the minutes beside them", () => {
    expect([0, 6, 60, 126, 600].map(hoursText)).toEqual([
      "0 h",
      "6 min",
      "1 h",
      "2 h 6 min",
      "10 h",
    ]);
  });

  it("lists what was bought, used, returned and left, and leaves out what did not happen", () => {
    expect(hoursFacts(held())).toEqual([
      { label: "Bought", value: "10 h" },
      { label: "Used", value: "2 h 30 min" },
      { label: "Left", value: "7 h 30 min" },
      { label: "Use by", value: "2027-04-04 09:00 UTC" },
    ]);
    const returned = held({
      status: "refunded",
      refunded_minutes: 450,
      remaining_minutes: 0,
      refunded_minor: 22_838,
    });
    expect(hoursFacts(returned)).toEqual([
      { label: "Bought", value: "10 h" },
      { label: "Used", value: "2 h 30 min" },
      { label: "Returned", value: "7 h 30 min, $228.38" },
    ]);
    const labels = hoursFacts(held({ status: "expired" })).map((fact) => fact.label);
    expect(labels).toEqual(["Bought", "Used", "Not used"]);
  });

  it("says nothing was charged when the payment was declined", () => {
    const declined = held({ status: "void", used_minutes: 0, remaining_minutes: 0 });
    expect(boughtState(declined, DURING).label).toBe("Not paid");
    expect(boughtState(declined, DURING).detail).toContain("Nothing was charged");
    expect(hoursFacts(declined).map((fact) => fact.label)).toEqual(["Bought", "Used"]);
  });
});

describe("what the hours are to their buyer", () => {
  it("names the last day while they can be used, and who is paid for the rest", () => {
    const running = boughtState(held(), DURING);
    expect(running.key).toBe("running");
    expect(running.detail).toContain("7 h 30 min of 10 h left, to use by 2027-04-04 09:00 UTC");
    expect(running.detail).toContain("is paid to the seller");
    const booked = boughtState(untouched, BEFORE);
    expect(booked.key).toBe("booked");
    expect(booked.detail).toContain("They start 2027-01-04 09:00 UTC");
  });

  it("says how each of them ended", () => {
    const ended = (status: BoughtHours["status"], over: Partial<BoughtHours> = {}) =>
      boughtState(held({ status, ...over }), DURING);
    expect(ended("closed").detail).toBe("All 10 h have been used.");
    expect(ended("expired").detail).toContain("7 h 30 min of 10 h, was paid to the seller");
    expect(ended("frozen").detail).toContain("the seller is paid nothing more while this is open");
    const back = { refunded_minutes: 450, refunded_minor: 22_838, remaining_minutes: 0 };
    expect(ended("refunded", back).detail).toBe(
      "7 h 30 min of 10 h went back to you: $228.38, the fee's share included.",
    );
  });

  it("offers the money-back with its last day, and says who decides once it is asked for", () => {
    expect(moneyBackLine(held())).toContain("until 2027-02-01 09:00 UTC: 7 h 30 min now");
    const asked = held({
      money_back: {
        state: "asked",
        asked_at: "2027-01-20T09:00:00Z",
        decided_by: "2027-01-20T10:00:00Z",
      },
    });
    expect(moneyBackLine(asked)).toContain("decide by 2027-01-20 10:00 UTC at the latest");
    const why = "the 30-day money-back covers unused hours of your first block only";
    const second = held({ money_back: { state: "unavailable", code: "not_covered", why } });
    expect(moneyBackLine(second)).toBe(`Nothing can go back: ${why}.`);
    // Ended, used up or frozen hours say so themselves: a second sentence would only repeat it.
    const frozen = held({ money_back: { state: "unavailable", code: "pool_frozen", why } });
    expect(moneyBackLine(frozen)).toBeNull();
    const open = { state: "returned", kept_until: "2027-01-22T10:00:00Z" } as const;
    expect(moneyBackLine(held({ money_back: open, remaining_minutes: 120 }))).toContain(
      "2 h of a day that is still being counted are kept until 2027-01-22 10:00 UTC",
    );
    expect(moneyBackLine(held({ money_back: { ...open, kept_until: null } }))).toBeNull();
  });

  it("keeps the purchase in the address, whatever its id holds", () => {
    expect(hoursHref("01K0/x?y")).toBe("/dashboard/hours?purchase=01K0%2Fx%3Fy");
  });
});

/** The same purchase as the buyer's list carries it: a slot whose end is the last day. */
const purchase = (pool: BoughtHours | null, over: Partial<PurchaseSummary> = {}): PurchaseSummary =>
  ({
    id: "01JA6R3ZK9WX5M2Q8TDVH4CNPB",
    seller: "atlas",
    amount_minor: 29_000,
    charged_minor: 30_450,
    currency: "USD",
    start_at: STARTS,
    end_at: LAST_DAY,
    status: "scheduled",
    release_state: "none",
    release_at: null,
    refusal_closes_at: null,
    settled: true,
    settled_at: STARTS,
    pool,
    ...over,
  }) as PurchaseSummary;

describe("the buyer's list", () => {
  it("states the hours of such a purchase, and the block of any other", () => {
    expect(purchaseState(purchase(held()), DURING).label).toBe("In use");
    expect(purchaseState(purchase(null), DURING).label).not.toBe("In use");
  });

  it("says a declined payment was not paid, whatever its hours say", () => {
    const declined = purchaseState(purchase(held(), { release_state: "void" }), DURING);
    expect(declined.label).toBe("Not paid");
  });

  it("counts the hours bought, never the weeks they can be used in", () => {
    expect(slotSeconds(purchase(held()))).toBe(10 * 3_600);
    expect(slotSeconds(purchase(null))).toBe(90 * 24 * 3_600);
  });

  it("says until when the hours can be used, never the weeks as one appointment", () => {
    const hours = purchase(held());
    expect(bookedText(hours)).toBe("10 h, to use until 2027-04-04 09:00 UTC");
    const overview = { sales: null, purchases: [hours] } as unknown as Overview;
    const [line] = recentActivity(overview);
    expect(line?.duration).toBe("10h");
    expect(line?.when).toBe("to use until 2027-04-04 09:00 UTC");
    // The control: one block of time keeps its start and its end.
    expect(bookedText(purchase(null))).toContain("2027-01-04 09:00");
  });

  it("offers the cancellation until the first hour is used or the start has come", () => {
    expect(cancelState(purchase(untouched), BEFORE)).toBe("open");
    expect(cancelState(purchase(untouched), DURING)).toBe("closed");
    expect(cancelState(purchase(held()), BEFORE)).toBe("closed");
    expect(canCallOff(held({ status: "frozen", used_minutes: 0 }), BEFORE)).toBe(false);
    // The control: a block paid at the sale has no cancellation, ahead of its start or not.
    expect(cancelState(purchase(null), BEFORE)).toBe("closed");
  });
});

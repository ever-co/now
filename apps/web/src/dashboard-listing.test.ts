// SPDX-License-Identifier: Apache-2.0
/**
 * The listing editor's pricing (spec 037): the form's initial values from the listing held,
 * and the submitted form to the API's fields. Each refusal has its accepted twin beside it.
 */
import { describe, expect, it } from "vitest";

import {
  BILLING_CHOICES,
  blockPriceMinor,
  fixedFloorMinor,
  listingDraft,
  MAX_OFFERS,
  MODE_CHOICES,
  PRICING_FIELDS,
  parsePricing,
} from "./dashboard/listing";
import type { ListingView } from "./server/my";

const AUCTION = {
  seller: "atlas",
  mode: "auction",
  currency: "USD",
  floor_minor: 7_000,
  block_nanos: 3_600_000_000_000,
  slot: null,
  escrow: false,
} as unknown as ListingView;

const FIXED = {
  seller: "atlas",
  mode: "fixed_price",
  listing_mode: "fixed_price",
  currency: "USD",
  list_price_minor: 2_900,
  block_nanos: 3_600_000_000_000,
  slot: null,
  escrow: false,
  billing: { mode: "team_rate", badge: "Billed as a team", sentence: "One team rate." },
  offers: [
    { offer: "block", hours: null, discount_bps: 0, price_minor: 2_900, available: true },
    { offer: "hours:10", hours: 10, discount_bps: 1_000, price_minor: 26_100, available: true },
    { offer: "hours:40", hours: 40, discount_bps: 1_250, price_minor: 101_500, available: true },
  ],
} as unknown as ListingView;

/** A submitted form, as the action reads it: "" for every field not given. */
const form =
  (fields: Record<string, string>) =>
  (name: string): string =>
    fields[name] ?? "";

describe("the form's initial values", () => {
  it("an auction (or no listing) starts on Auction with every fixed-price field blank", () => {
    for (const draft of [listingDraft(null), listingDraft(AUCTION)]) {
      expect(draft.mode).toBe("auction");
      expect(draft.listPrice).toBe("");
      expect(draft.offers).toHaveLength(MAX_OFFERS);
      expect(draft.offers.every((o) => o.hours === "" && o.discount === "")).toBe(true);
      expect(draft.billing).toBe("");
    }
  });

  it("a fixed price fills its price, its hour offers (not the one-block offer) and its billing", () => {
    const draft = listingDraft(FIXED);
    expect(draft.mode).toBe("fixed_price");
    expect(draft.listPrice).toBe("29");
    expect(draft.offers.slice(0, 3)).toEqual([
      { hours: "10", discount: "10" },
      { hours: "40", discount: "12.5" },
      { hours: "", discount: "" },
    ]);
    expect(draft.offers).toHaveLength(MAX_OFFERS);
    expect(draft.billing).toBe("team_rate");
  });
});

describe("the submitted form", () => {
  it("an auction seller who never touched the mode sends no mode, keeping what is stored", () => {
    expect(parsePricing(form({ mode: "auction" }), false, false)).toEqual({
      ok: true,
      pricing: null,
    });
    // The control: switching back from a fixed price names the mode.
    expect(parsePricing(form({ mode: "auction" }), true, false)).toEqual({
      ok: true,
      pricing: { mode: "auction" },
    });
  });

  it("an auction's standard price is prefilled, set, kept, cleared and refused in words", () => {
    const held = { ...AUCTION, list_price_minor: 4_900 } as unknown as ListingView;
    expect(listingDraft(held).standardPrice).toBe("49");
    expect(listingDraft(AUCTION).standardPrice).toBe("");
    const save = (standard: string, had: boolean) =>
      parsePricing(
        form({
          mode: "auction",
          [PRICING_FIELDS.standardPrice]: standard,
          [PRICING_FIELDS.hadStandardPrice]: had ? "1" : "0",
        }),
        false,
        false,
      );
    const stated = { ok: true, pricing: { mode: "auction", list_price_minor: 4_900 } };
    expect(save("49", false)).toEqual(stated);
    expect(save("49", true)).toEqual(stated);
    // Emptied, it goes: the mode with no price is how the API is told so.
    expect(save("", true)).toEqual({ ok: true, pricing: { mode: "auction" } });
    expect(save("", false)).toEqual({ ok: true, pricing: null });
    expect(save("0", false).ok).toBe(false);
    expect(save("lots", false).ok).toBe(false);
  });

  it("a fixed price sends the price, the offers and the billing together", () => {
    const parsed = parsePricing(
      form({
        mode: "fixed_price",
        [PRICING_FIELDS.listPrice]: "$29",
        [PRICING_FIELDS.offerHours(0)]: "10",
        [PRICING_FIELDS.offerDiscount(0)]: "10",
        [PRICING_FIELDS.offerHours(2)]: "40",
        [PRICING_FIELDS.offerDiscount(2)]: "12.5%",
        [PRICING_FIELDS.billing]: "team_rate",
      }),
      false,
      true,
    );
    expect(parsed).toEqual({
      ok: true,
      pricing: {
        mode: "fixed_price",
        list_price_minor: 2_900,
        offers: [
          { hours: 10, discount_bps: 1_000 },
          { hours: 40, discount_bps: 1_250 },
        ],
        billing_mode: "team_rate",
      },
    });
  });

  it("sends no billing for a seller whose form had no billing choice, whatever was posted", () => {
    const parsed = parsePricing(
      form({ mode: "fixed_price", list_price: "29", billing: "team_rate" }),
      false,
      false,
    );
    expect(parsed.ok && parsed.pricing?.billing_mode).toBeNull();
  });

  it("refuses a fixed price with no price, or a zero one", () => {
    expect(parsePricing(form({ mode: "fixed_price" }), false, false).ok).toBe(false);
    expect(parsePricing(form({ mode: "fixed_price", list_price: "0" }), false, false)).toEqual({
      ok: false,
      error: "set a price per hour above zero",
    });
    expect(parsePricing(form({ mode: "fixed_price", list_price: "0.01" }), false, false).ok).toBe(
      true,
    );
  });

  it("refuses an offer's hours outside 1–1000, a repeat, and a discount over 90%", () => {
    const base = { mode: "fixed_price", list_price: "29" };
    const refused = (fields: Record<string, string>) =>
      parsePricing(form({ ...base, ...fields }), false, false);
    expect(refused({ offer_0_hours: "0" }).ok).toBe(false);
    expect(refused({ offer_0_hours: "1001" }).ok).toBe(false);
    expect(refused({ offer_0_hours: "2.5" }).ok).toBe(false);
    expect(refused({ offer_0_discount: "10" }).ok).toBe(false); // a discount with no hours
    expect(refused({ offer_0_hours: "10", offer_1_hours: "10" })).toEqual({
      ok: false,
      error: "offer 2: you already offer 10 hours",
    });
    expect(refused({ offer_0_hours: "10", offer_0_discount: "90.01" }).ok).toBe(false);
    expect(refused({ offer_0_hours: "10", offer_0_discount: "-5" }).ok).toBe(false);
    // The controls: the edges themselves are accepted.
    expect(refused({ offer_0_hours: "1", offer_1_hours: "1000", offer_1_discount: "90" }).ok).toBe(
      true,
    );
  });

  it("refuses an unknown mode or billing token", () => {
    expect(parsePricing(form({ mode: "per_minute" }), false, false).ok).toBe(false);
    expect(
      parsePricing(form({ mode: "fixed_price", list_price: "29", billing: "x" }), false, true).ok,
    ).toBe(false);
  });
});

describe("the editor's copy", () => {
  it("explains every mode and billing choice in one sentence", () => {
    for (const choice of [...MODE_CHOICES, ...BILLING_CHOICES]) {
      expect(choice.sentence.length).toBeGreaterThan(20);
    }
  });
});

describe("the floor a fixed price sends", () => {
  it("follows the price, and never falls under the minimum sale", () => {
    expect(fixedFloorMinor(2_900, 60)).toBe(2_900);
    // $15/h on a 15-minute block is $3.75 a block: the floor is the minimum, so the API answers
    // with its sentence about the offers, not one about a floor box the seller left alone.
    expect(fixedFloorMinor(1_500, 15)).toBe(500);
  });

  it("offers 'Billed per member' explained but not selectable", () => {
    const perMember = BILLING_CHOICES.find((choice) => choice.value === "per_member");
    expect(perMember?.unavailable).toBe(true);
    // The control: the choice that can be made is selectable.
    expect(BILLING_CHOICES.find((choice) => choice.value === "team_rate")?.unavailable).toBe(
      undefined,
    );
  });
});

describe("the floor a fixed price keeps", () => {
  it("is one block at the list price, rounded down", () => {
    expect(blockPriceMinor(2_900, 60)).toBe(2_900);
    expect(blockPriceMinor(2_900, 15)).toBe(725);
    expect(blockPriceMinor(999, 45)).toBe(749); // 749.25 → 749
  });
});

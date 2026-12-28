// SPDX-License-Identifier: Apache-2.0
/**
 * Tests for the fixed-price market (spec 037 phase B): the panel, the markdown twin,
 * the structured data and the receipt's itemised lines — fixture JSON in, real markup out, as the
 * route embeds it.
 *
 * The rule that matters most is the auction panel's, carried over (D36): **an offer shows its
 * concrete start before its "Take it now"**, and an offer with no start, or one the server marks
 * unavailable, renders no button. Each absence assertion has its known-good control.
 */
import { beforeEach, describe, expect, it } from "vitest";

import { purchaseLines, type Receipt } from "./checkout/receipt";
import type { CheckoutPanel } from "./checkout/view";
import { anyNoPurchaseReason, anyOffersPurchase, moneyMinor, renderMarket } from "./market/view";
import { profileJsonLd } from "./profile/jsonld";
import { renderProfileMarkdown } from "./profile/markdown";
import type { FixedPriceMarket, Market } from "./server/market";

const START = { start: "2026-11-09T09:00:00Z", end: "2026-11-09T19:00:00Z" };
const BLOCK_START = { start: "2026-11-09T09:00:00Z", end: "2026-11-09T10:00:00Z" };

/** spec 037 US1.1 and US2.2: $29/h, one-hour blocks, a 10-hour block at 10% off. */
const FIXED: FixedPriceMarket = {
  seller: "atlas",
  mode: "fixed_price",
  listing_mode: "fixed_price",
  currency: "USD",
  list_price_minor: 2_900,
  block_nanos: 3_600_000_000_000,
  buyer_fee_bps: 500,
  slot: BLOCK_START,
  offers: [
    {
      offer: "block",
      hours: null,
      block_minutes: 60,
      discount_bps: 0,
      price_minor: 2_900,
      currency: "USD",
      charged_at_price_minor: 3_045,
      available: true,
      reason: null,
      slot: BLOCK_START,
    },
    {
      offer: "hours:10",
      hours: 10,
      block_minutes: 600,
      discount_bps: 1_000,
      price_minor: 26_100,
      currency: "USD",
      charged_at_price_minor: 27_405,
      available: true,
      reason: null,
      slot: START,
    },
  ],
  block_is_what_you_bought: "No refunds for unused time; the block is what you bought.",
};

const render = (market: FixedPriceMarket, checkout: CheckoutPanel | null = null) => {
  document.body.innerHTML = renderMarket(market, checkout);
};
const said = () => (document.body.textContent ?? "").replace(/\s+/g, " ").trim();
const buttons = () => document.querySelectorAll("[data-purchase-submit]");
const row = (offer: string) => document.querySelector(`[data-offer="${offer}"]`);

beforeEach(() => {
  document.body.innerHTML = "";
});

describe("the fixed-price panel", () => {
  it("states $29/h and every offer with its price and what leaves the card", () => {
    render(FIXED);
    expect(document.querySelector("[data-list-price]")?.textContent).toBe("$29.00/h");
    expect(document.querySelector("[data-market]")?.getAttribute("data-listing-mode")).toBe(
      "fixed_price",
    );
    expect(row("hours:10")?.textContent).toContain("10 hours");
    expect(row("hours:10")?.textContent).toContain("10% off");
    expect(row("hours:10")?.querySelector("[data-offer-price]")?.textContent).toBe("$261.00");
    expect(row("hours:10")?.querySelector("[data-offer-charged]")?.textContent).toBe("$274.05");
    expect(said()).toContain("No refunds for unused time; the block is what you bought.");
    expect(said()).toContain("Fixed price");
  });

  it("prints each offer's start before its button (D36)", () => {
    render(FIXED);
    const offer = row("hours:10");
    const start = offer?.querySelector("[data-slot-range]");
    const button = offer?.querySelector("[data-purchase-submit]");
    expect(start?.textContent).toBe("2026-11-09 09:00–19:00 UTC");
    expect(button).not.toBeNull();
    // eslint-disable-next-line no-bitwise
    expect(start!.compareDocumentPosition(button!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(button?.closest("form")?.getAttribute("data-offer")).toBe("hours:10");
    expect(button?.closest("form")?.getAttribute("data-total-minor")).toBe("27405");
  });

  it("renders no button for an offer with no start, and one for the control (D36)", () => {
    const noStart: FixedPriceMarket = {
      ...FIXED,
      offers: FIXED.offers.map((o) => (o.offer === "hours:10" ? { ...o, slot: null } : o)),
    };
    render(noStart);
    expect(row("hours:10")?.querySelector("[data-purchase-submit]")).toBeNull();
    // The control: the one-block offer kept its start, so it keeps its button.
    expect(row("block")?.querySelector("[data-purchase-submit]")).not.toBeNull();
  });

  it("greys an offer the server marks unavailable, with its reason and no button", () => {
    const greyed: FixedPriceMarket = {
      ...FIXED,
      offers: FIXED.offers.map((o) =>
        o.offer === "block"
          ? { ...o, available: false, reason: "every offer must reach the $5.00 minimum sale." }
          : o,
      ),
    };
    render(greyed);
    expect(row("block")?.getAttribute("aria-disabled")).toBe("true");
    expect(row("block")?.textContent).toContain("Every offer must reach the $5.00 minimum sale.");
    expect(row("block")?.querySelector("[data-purchase-submit]")).toBeNull();
    expect(row("hours:10")?.querySelector("[data-purchase-submit]")).not.toBeNull();
  });

  it("a paused listing greys every offer and offers nothing", () => {
    const paused: FixedPriceMarket = {
      ...FIXED,
      mode: "paused",
      slot: null,
      offers: FIXED.offers.map((o) => ({
        ...o,
        available: false,
        reason: "not selling right now",
      })),
    };
    render(paused);
    expect(buttons().length).toBe(0);
    expect(said()).toContain("Not selling right now");
    expect(anyOffersPurchase(paused)).toBe(false);
    expect(anyNoPurchaseReason(paused)).toBe("Not selling right now");
    // The control: the same listing selling offers both.
    render(FIXED);
    expect(buttons().length).toBe(2);
    expect(anyOffersPurchase(FIXED)).toBe(true);
    expect(anyNoPurchaseReason(FIXED)).toBeNull();
  });

  it("shows the billing badge and sentence for a team billed as a team (FR-021)", () => {
    render({
      ...FIXED,
      billing: {
        mode: "team_rate",
        badge: "Billed as a team",
        sentence: "One team rate per hour of the team's time you book.",
      },
    });
    const badge = document.querySelector("[data-billing]");
    expect(badge?.getAttribute("data-billing")).toBe("team_rate");
    expect(badge?.textContent).toContain("Billed as a team");
    expect(badge?.textContent).toContain("One team rate per hour");
  });

  it("opens the payment sheet as a purchase, hidden until an offer is taken", () => {
    render(FIXED, {
      kind: "bid",
      tos: "2026-10-31",
      privacy: "2026-10-31",
      signedIn: false,
      hidden: true,
    });
    const sheet = document.querySelector("[data-checkout]");
    expect(sheet?.getAttribute("data-checkout-kind")).toBe("purchase");
    expect(sheet?.hasAttribute("hidden")).toBe(true);
    expect(document.querySelector("[data-checkout-quote]")).not.toBeNull();
    expect(document.querySelector("[data-purchase-form]")?.getAttribute("data-checkout-mode")).toBe(
      "element",
    );
  });

  it("escapes what it interpolates", () => {
    render({ ...FIXED, block_is_what_you_bought: "<img src=x onerror=alert(1)>" });
    expect(document.querySelector("img")).toBeNull();
  });
});

/** Whether `a` comes before `b` in the document. */
const precedes = (a: Element | null | undefined, b: Element | null | undefined) =>
  // eslint-disable-next-line no-bitwise
  Boolean(a && b && a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING);

describe("what the review of the panel found", () => {
  it("names the one-block offer once: 'One 1-hour block'", () => {
    render(FIXED);
    expect(row("block")?.querySelector(".offer-name")?.textContent).toBe("One 1-hour block");
  });

  it("an offer the server calls available but with no start is greyed with the server's no-start sentence", () => {
    const noStart: FixedPriceMarket = {
      ...FIXED,
      no_start: "This seller has no free window yet.",
      offers: FIXED.offers.map((o) => (o.offer === "hours:10" ? { ...o, slot: null } : o)),
    };
    render(noStart);
    expect(row("hours:10")?.getAttribute("aria-disabled")).toBe("true");
    expect(row("hours:10")?.textContent).toContain("This seller has no free window yet.");
    // The structured data agrees with the page: not InStock, and no start.
    const doc = profileJsonLd({ handle: "atlas", profile: null, market: noStart }) as {
      offers: Array<Record<string, unknown>>;
    };
    expect(doc.offers[1]?.availability).toBe("https://schema.org/Discontinued");
    expect("availabilityStarts" in (doc.offers[1] ?? {})).toBe(false);
    // The control: the one-block offer kept its start, so it stays InStock.
    expect(doc.offers[0]?.availability).toBe("https://schema.org/InStock");
  });

  it("puts the paid-after-work note above the offers, before any control or card field", () => {
    render(
      { ...FIXED, escrow: true },
      {
        kind: "bid",
        tos: "2026-10-31",
        privacy: "2026-10-31",
        signedIn: true,
        hidden: true,
      },
    );
    const note = document.querySelector("[data-escrow-note]");
    expect(note).not.toBeNull();
    expect(precedes(note, document.querySelector("[data-purchase-submit]"))).toBe(true);
    expect(precedes(note, document.querySelector("[data-checkout]"))).toBe(true);
  });

  it("keeps the auction panel's order too: the note before the bid button", () => {
    const auction = {
      seller: "maria",
      mode: "auction",
      auction: "01JA6R3ZK9WX5M2Q8TDVH4CNPB",
      floor_minor: 6_000,
      currency: "USD",
      leader_amount_minor: 7_200,
      minimum_next_bid_minor: 7_560,
      scheduled_close: "2026-09-01T13:45:00Z",
      hard_cap: "2026-09-01T14:00:00Z",
      slot: { start: "2026-09-01T15:00:00Z", end: "2026-09-01T16:00:00Z" },
      escrow: true,
    } as unknown as Market;
    document.body.innerHTML = renderMarket(auction);
    const note = document.querySelector("[data-escrow-note]");
    const bid = document.querySelector("[data-bid-submit]");
    expect(note).not.toBeNull();
    expect(bid).not.toBeNull();
    expect(precedes(note, bid)).toBe(true);
  });
});

describe("the other projections", () => {
  it("the markdown twin names the price, every offer and the purchase route", () => {
    const md = renderProfileMarkdown({ handle: "atlas", profile: null, market: FIXED });
    expect(md).toContain("Fixed price: $29.00 per hour");
    expect(md).toContain("`hours:10`");
    expect(md).toContain("starts 2026-11-09T09:00:00Z");
    expect(md).toContain("/v1/sellers/atlas/purchases");
    expect(md).not.toContain("Bid via POST");
    expect(md).not.toContain("Billed as a team");
  });

  it("the markdown twin carries the billing badge in the page's words", () => {
    const md = renderProfileMarkdown({
      handle: "atlas",
      profile: null,
      market: {
        ...FIXED,
        billing: {
          mode: "team_rate",
          badge: "Billed as a team",
          sentence: "One team rate per hour of the team's time you book.",
        },
      },
    });
    expect(md).toContain("- Billed as a team: One team rate per hour of the team's time you book.");
  });

  it("the structured data carries one Offer per offer, starts only where one can be bought", () => {
    const doc = profileJsonLd({ handle: "atlas", profile: null, market: FIXED }) as {
      offers: Array<Record<string, unknown>>;
    };
    expect(doc.offers).toHaveLength(2);
    expect(doc.offers[1]?.availabilityStarts).toBe(START.start);
    const paused = profileJsonLd({
      handle: "atlas",
      profile: null,
      market: { ...FIXED, mode: "paused" },
    }) as { offers: Array<Record<string, unknown>> };
    expect(paused.offers.every((o) => o.availability === "https://schema.org/Discontinued")).toBe(
      true,
    );
    expect(paused.offers.some((o) => "availabilityStarts" in o)).toBe(false);
  });
});

describe("the receipt's itemised lines (A9)", () => {
  const RECEIPT: Receipt = {
    receipt_id: "r1",
    paid_at: "2026-11-06T10:00:00Z",
    buyer_email: "b@example.test",
    kind: "purchase",
    seller: "atlas",
    tag: null,
    market: null,
    reference: null,
    amount_minor: 26_100,
    fee_minor: 1_305,
    charged_minor: 27_405,
    currency: "USD",
    lane: "capture",
    platform_entity: "Ever Co. LTD",
    tos_version: "2026-10-31",
    privacy_version: "2026-10-31",
    payment_reference: null,
    rail_mode: "test",
    items: {
      offer: "hours:10",
      list_price_minor: 2_900,
      hours: 10,
      block_minutes: 600,
      discount_bps: 1_000,
      starts_at: "2026-11-09T09:00:00Z",
    },
  };

  it("itemises list price, time, discount and start", () => {
    expect(purchaseLines(RECEIPT, moneyMinor)).toEqual([
      ["List price", "$29.00/h"],
      ["Time", "10 hours"],
      ["Discount", "10%"],
      ["Starts", "2026-11-09 09:00 UTC"],
    ]);
  });

  it("adds the billing badge and its sentence when the quote carried one", () => {
    const billed = {
      ...RECEIPT,
      items: {
        ...RECEIPT.items!,
        billing: {
          mode: "team_rate",
          badge: "Billed as a team",
          sentence: "One team rate per hour of the team's time you book.",
        },
      },
    };
    expect(purchaseLines(billed, moneyMinor)).toContainEqual([
      "Billed as a team",
      "One team rate per hour of the team's time you book.",
    ]);
    // The control: no badge on the quote, no line.
    expect(purchaseLines(RECEIPT, moneyMinor)).toHaveLength(4);
  });

  it("keeps the discount line at 0%, and adds nothing to another kind", () => {
    const none = { ...RECEIPT, items: { ...RECEIPT.items!, discount_bps: 0 } };
    expect(purchaseLines(none, moneyMinor)).toContainEqual(["Discount", "0%"]);
    expect(purchaseLines({ ...RECEIPT, kind: "bid", items: null }, moneyMinor)).toEqual([]);
  });
});

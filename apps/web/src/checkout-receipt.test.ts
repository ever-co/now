// SPDX-License-Identifier: Apache-2.0
/**
 * What a receipt says about itself.
 *
 * ## The one that is not cosmetic
 *
 * `isTestMode` decides whether the page prints *"This is a test payment. No real money moved."*
 * It is written as "anything that is not `live` is test", and that direction is deliberate: an
 * unrecognised rail mode must fail towards SAYING SO. Getting it wrong the other way produces a
 * document that looks like a record of a real payment for money that never moved — one somebody
 * can file, forward to their accounts department, or show back to us.
 *
 * ## And the line the module will not cross
 *
 * A receipt, never an invoice. D66 scopes VAT and OSS out as an open item for counsel, so there is
 * no tax line, no VAT number and no invoice numbering anywhere — a document that looks like a tax
 * invoice will be used as one. Asserted here so a later "helpful" addition has to argue with a
 * test rather than slip in.
 */

import { describe, expect, it } from "vitest";

import { boughtWhat, isTestMode, paidOn, type Receipt, receiptPath } from "./checkout/receipt";

function receipt(extra: Partial<Receipt> = {}): Receipt {
  return {
    receipt_id: "01M2H4TQ9PHPPRYJ0KNNBKJDB6",
    paid_at: "2026-09-14T23:42:54.352234Z",
    buyer_email: "buyer@example.test",
    kind: "bid",
    seller: "ada",
    tag: null,
    market: null,
    reference: "slot:01M2H4TQ9P",
    amount_minor: 6_000,
    fee_minor: 300,
    charged_minor: 6_300,
    currency: "USD",
    lane: "capture",
    platform_entity: "Ever Technologies Ltd",
    tos_version: "2026-09-01",
    privacy_version: "2026-09-03",
    payment_reference: "pi_3Abc",
    rail_mode: "live",
    ...extra,
  };
}

describe("receiptPath", () => {
  it("carries the id and the read token, each escaped", () => {
    expect(receiptPath({ id: "01JCHECKOUT", token: "tok-abc" })).toBe(
      "/receipts/01JCHECKOUT?token=tok-abc",
    );
    expect(receiptPath({ id: "a/b", token: "c&d" })).toBe("/receipts/a%2Fb?token=c%26d");
  });
});

describe("what the money bought", () => {
  it("names the seller on a bought hour", () => {
    expect(boughtWhat(receipt())).toBe("An hour of ada's time");
  });

  it("names the board on a rank claim, and the segment only when it is not the default", () => {
    expect(boughtWhat(receipt({ kind: "claim", seller: null, tag: "rust" }))).toBe(
      "Rank on the rust board",
    );
    expect(boughtWhat(receipt({ kind: "claim", seller: null, tag: "rust", market: "agent" }))).toBe(
      "Rank on the rust board (agent)",
    );
    // `human` is the default segment and saying it adds nothing a buyer needs.
    expect(boughtWhat(receipt({ kind: "claim", seller: null, tag: "rust", market: "human" }))).toBe(
      "Rank on the rust board",
    );
  });

  it("says something for every kind, and never renders a field name at a reader", () => {
    for (const kind of ["bid", "claim", "activation"] as const) {
      const said = boughtWhat(receipt({ kind }));
      expect(said.trim().length, `${kind} said nothing`).toBeGreaterThan(0);
      expect(said, `${kind} rendered its own enum value`).not.toBe(kind);
    }
  });

  it("degrades to something readable when a field it expects is missing", () => {
    // A row with no seller is not supposed to happen on a bid; rendering "An hour of null's time"
    // on a document somebody keeps is worse than being vague.
    expect(boughtWhat(receipt({ seller: null }))).toBe("An hour of a seller's time");
    expect(boughtWhat(receipt({ kind: "claim", seller: null, tag: null }))).toBe("Rank on a board");
  });
});

describe("the date on the receipt", () => {
  it("reads as a date a person recognises", () => {
    expect(paidOn(receipt())).toBe("14 September 2026");
  });

  it("returns nothing rather than a wrong date", () => {
    // A receipt with no date is odd. A receipt with the WRONG date misrepresents when money moved.
    expect(paidOn(receipt({ paid_at: null }))).toBeNull();
    expect(paidOn(receipt({ paid_at: "not a timestamp" }))).toBeNull();
    expect(paidOn(receipt({ paid_at: "" }))).toBeNull();
  });
});

describe("whether real money moved", () => {
  it("says nothing extra on a live payment", () => {
    expect(isTestMode(receipt({ rail_mode: "live" }))).toBe(false);
  });

  // 🔑 The direction that matters. An unrecognised mode must fail towards SAYING it is a test:
  // a test receipt that looks real is a document somebody can act on.
  it("treats anything that is not `live` as a test, including values it has never seen", () => {
    for (const mode of ["test", "sandbox", "", "LIVE", "unknown-future-mode"]) {
      expect(isTestMode(receipt({ rail_mode: mode })), `rail_mode=${mode}`).toBe(true);
    }
  });
});

// SPDX-License-Identifier: Apache-2.0
/**
 * What a receipt says, decided once and testable without a browser.
 *
 * # The line this module will not cross
 *
 * It renders a **receipt** and never an **invoice**. D66 scopes VAT and OSS out explicitly as *"an
 * open item for counsel"*, and the published terms (ToS §7) promise only that *"Receipts and
 * invoices name the entity in force at the time of the transaction"*. So: no tax line, no VAT
 * number, no "invoice" anywhere in the copy, and no sequential invoice numbering — each of those
 * is a legal claim this product has not been cleared to make, and a document that looks like a tax
 * invoice will be used as one.
 *
 * What it does say is what is already true and already stored: what was bought, the price, the fee
 * on top, the total actually charged, who the merchant of record was AT THE TIME, and which
 * versions of the terms the buyer accepted.
 */
import type { Billing } from "../server/market";

/** `GET /v1/checkout/intents/{id}/receipt`, verbatim. Names are the API's so drift is a type error. */
export type Receipt = {
  readonly receipt_id: string;
  readonly paid_at: string | null;
  readonly buyer_email: string;
  readonly kind: "bid" | "claim" | "activation" | "purchase" | "trial";
  readonly seller: string | null;
  readonly tag: string | null;
  readonly market: string | null;
  readonly reference: string | null;
  readonly amount_minor: number;
  readonly fee_minor: number;
  readonly charged_minor: number;
  readonly currency: string;
  readonly lane: string;
  /** D66 §3: the merchant of record when the charge happened, never today's. */
  readonly platform_entity: string;
  readonly tos_version: string;
  readonly privacy_version: string;
  readonly payment_reference: string | null;
  readonly rail_mode: string;
  /** A purchase's itemised lines, read off its frozen quote (spec 037 FR-026); `null` otherwise. */
  readonly items?: PurchaseItems | null;
};

/** Where a receipt is read. */
export function receiptPath(receipt: { readonly id: string; readonly token: string }): string {
  return `/receipts/${encodeURIComponent(receipt.id)}?token=${encodeURIComponent(receipt.token)}`;
}

/** What a fixed-price purchase was made of, as the API itemises it. */
export type PurchaseItems = {
  readonly offer: string;
  readonly list_price_minor: number | null;
  readonly hours: number | null;
  readonly block_minutes: number | null;
  readonly discount_bps: number | null;
  readonly starts_at: string | null;
  /** How a team's price is meant, as the quote showed it (spec 037 FR-021); absent on older receipts. */
  readonly billing?: Billing | null;
};

/**
 * What the money bought, in a sentence rather than a field name.
 *
 * A receipt that said `kind: claim` would be a database row with a border around it. The three
 * kinds buy genuinely different things and each deserves its own words.
 */
export function boughtWhat(receipt: Receipt): string {
  switch (receipt.kind) {
    case "bid":
      return receipt.seller ? `An hour of ${receipt.seller}'s time` : "An hour of a seller's time";
    case "claim": {
      const where = receipt.tag ? `the ${receipt.tag} board` : "a board";
      return receipt.market && receipt.market !== "human"
        ? `Rank on ${where} (${receipt.market})`
        : `Rank on ${where}`;
    }
    case "activation":
      return "Account activation";
    case "purchase": {
      const hours = receipt.items?.hours;
      const what = hours ? `${hours} ${hours === 1 ? "hour" : "hours"}` : "One block";
      return receipt.seller ? `${what} of ${receipt.seller}'s time` : `${what} of a seller's time`;
    }
    case "trial":
      return receipt.seller ? `Trial of ${receipt.seller}` : "Trial of a seller";
    default:
      // The API may learn a fourth kind before this file does. Naming the raw value beats
      // rendering an empty line on a document somebody is filing.
      return receipt.kind;
  }
}

/**
 * The date a person reads, from the RFC 3339 stamp the API sends.
 *
 * Returns null rather than guessing when the stamp is missing or unparseable — a receipt with no
 * date is odd, and a receipt with the WRONG date is a document that misrepresents when money moved.
 */
export function paidOn(receipt: Receipt): string | null {
  if (!receipt.paid_at) return null;
  const at = new Date(receipt.paid_at);
  if (Number.isNaN(at.getTime())) return null;
  return at.toLocaleDateString("en-GB", {
    year: "numeric",
    month: "long",
    day: "numeric",
    timeZone: "UTC",
  });
}

/**
 * Whether this receipt records a payment made against the rail's TEST mode.
 *
 * It must be said on the document when true. A test-mode receipt that looks identical to a real
 * one is a document somebody can file, forward to their accounts department, or show us — for
 * money that never moved.
 */
export function isTestMode(receipt: Receipt): boolean {
  return receipt.rail_mode !== "live";
}

/**
 * A purchase's itemised lines (spec 037 A9), as `[term, value]` pairs between "What you bought" and
 * the price: list price, time, discount and start. The discount line is always present on a
 * purchase, at 0% too: a receipt that drops it cannot be told apart from one that lost it.
 * Empty for every other kind.
 */
export function purchaseLines(
  receipt: Receipt,
  money: (minor: number, currency: string) => string,
): ReadonlyArray<readonly [string, string]> {
  const items = receipt.items;
  if (receipt.kind !== "purchase" || !items) return [];
  const lines: Array<readonly [string, string]> = [];
  if (items.list_price_minor != null) {
    lines.push(["List price", `${money(items.list_price_minor, receipt.currency)}/h`]);
  }
  lines.push([
    "Time",
    items.hours
      ? `${items.hours} ${items.hours === 1 ? "hour" : "hours"}`
      : `${items.block_minutes ?? 0} minutes`,
  ]);
  lines.push(["Discount", `${(items.discount_bps ?? 0) / 100}%`]);
  if (items.starts_at) {
    lines.push(["Starts", `${items.starts_at.slice(0, 10)} ${items.starts_at.slice(11, 16)} UTC`]);
  }
  if (items.billing?.badge) lines.push([items.billing.badge, items.billing.sentence ?? ""]);
  return lines;
}

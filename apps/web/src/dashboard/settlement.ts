// SPDX-License-Identifier: Apache-2.0
/**
 * How the sales of a workspace's account are used and paid out (spec 039): one block of time, or hours
 * a buyer uses over weeks. Only a workspace can offer the second, because it is what reports the hours.
 */

import type { WorkspaceListing } from "./workspace";

export type Settlement = "block" | "pool";

/** The choice as the API takes it. */
export type SettlementTerms = {
  readonly settlement: Settlement;
  readonly pool_validity_days?: number;
};

/** How many days the hours of a sale can be used: the API's range and its default. */
export const VALIDITY_DAYS = { shortest: 30, longest: 365, usual: 90 } as const;

export const SETTLEMENT_FIELDS = { settlement: "settlement", days: "pool_validity_days" } as const;

export const SETTLEMENT_CHOICES: readonly {
  value: Settlement;
  label: string;
  sentence: string;
}[] = [
  {
    value: "block",
    label: "One block of time",
    sentence: "The buyer books a start and an end, and you are paid for the whole block.",
  },
  {
    value: "pool",
    label: "Hours to use over weeks",
    sentence:
      "The buyer uses the hours as they need them. You report each day's hours and are paid for them part by part, and hours nobody used by the last day are paid to you then. A buyer can return the unused hours of a first purchase for 30 days.",
  },
];

/** Whether the listing can be sold as hours: a fixed price, paid at the sale. */
export function canSellHours(listing: WorkspaceListing): boolean {
  return listing.mode === "fixed_price" && !listing.escrow;
}

/** What a buyer gets, as one line of the account's facts. */
export function settlementLine(listing: WorkspaceListing): string {
  return listing.settlement === "pool"
    ? `sold as hours to use within ${listing.pool_validity_days} days`
    : `sold as ${listing.block_minutes}-minute blocks`;
}

export type ParsedSettlement =
  | { readonly ok: true; readonly terms: SettlementTerms }
  | { readonly ok: false; readonly error: string };

/** The submitted choice, or the sentence that says what to change. */
export function parseSettlement(settlement: string, days: string): ParsedSettlement {
  if (settlement === "block") return { ok: true, terms: { settlement } };
  if (settlement !== "pool") return { ok: false, error: "Pick what a buyer gets." };
  const text = days.trim();
  const count = /^\d{1,3}$/.test(text) ? Number(text) : 0;
  if (count < VALIDITY_DAYS.shortest || count > VALIDITY_DAYS.longest) {
    return {
      ok: false,
      error: `Give a whole number of days from ${VALIDITY_DAYS.shortest} to ${VALIDITY_DAYS.longest}.`,
    };
  }
  return { ok: true, terms: { settlement, pool_validity_days: count } };
}

// SPDX-License-Identifier: Apache-2.0
/**
 * A buyer's hours over the API (spec 039): how one purchase is being used, and the request for the
 * unused ones back. Every refusal comes back in the API's own words.
 */

import type { PurchaseUsage } from "~/pools/hours";

import { call, type Outcome } from "./workspace";

const purchasePath = (slot: string) => `/v1/my/purchases/${encodeURIComponent(slot)}`;

/** The hours of one purchase, which only its buyer reads. */
export async function purchaseUsage(slot: string): Promise<Outcome<PurchaseUsage>> {
  return call(`${purchasePath(slot)}/usage`);
}

/** Asks for the unused hours back. */
export async function askMoneyBack(slot: string): Promise<Outcome<unknown>> {
  return call(`${purchasePath(slot)}/money-back`, { method: "POST" });
}

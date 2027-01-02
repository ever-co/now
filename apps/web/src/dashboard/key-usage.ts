// SPDX-License-Identifier: Apache-2.0
/** The sentence under each key of the Developers panel: how much of its daily limit is used. */

import { minorToDollars } from "../money-input";
import type { ApiKeyRow } from "../server/my";

/**
 * What a key used, or `null` when the API did not say: a figure nobody counted is not a zero.
 *
 * A revoked key spends nothing more, so its daily limit is not mentioned.
 */
export function keyUsage(key: ApiKeyRow, windowHours: number): string | null {
  if (key.spent_minor === undefined || key.spent_total_minor === undefined) return null;
  const amount = (minor: number) => `${minorToDollars(minor)} ${key.currency}`;
  if (key.spent_total_minor === 0) return "Nothing used so far";
  const total = `${amount(key.spent_total_minor)} since it was issued`;
  if (key.revoked_at) return `Used ${total}`;
  const today = `${amount(key.spent_minor)} of ${amount(key.per_day_max_minor)}`;
  return `Used ${today} in the last ${windowHours} hours, ${total}`;
}

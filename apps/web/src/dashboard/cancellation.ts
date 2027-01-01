// SPDX-License-Identifier: Apache-2.0
/**
 * Whether the buyer may still call off a block they bought (D74 §2.10, spec 015 FR015).
 *
 * # Why this is a function and not an inline condition
 *
 * The rule has four parts and three of them are easy to get subtly wrong, so it is written once,
 * tested once, and read by the one control that offers the action. The API decides for real —
 * under a row lock, against the database's own clock — and this only decides whether to OFFER it.
 *
 * # Offering a control the API will refuse is its own defect
 *
 * A "Cancel" button that answers 409 is worse than no button: the buyer believes the product
 * supports the thing, presses it at the moment they need it, and is told no. So the settle-at-sale
 * lane is excluded HERE and not only at the API, even though the API is what enforces it. That
 * lane pays the seller at the moment of sale, so cancelling would have to reverse the seller's
 * credit — a mechanism that is not built (`docs/architecture/ledger-and-money-path.md`, "Checkout and refusal") — and the API refuses it in
 * those words.
 *
 * # The clock here is a courtesy, and the boundary is not
 *
 * A browser's clock can be wrong, and this one is not authoritative for anything: the API reads
 * `clock_timestamp()` after taking the row lock (spec 015 FR-007), so a buyer whose machine is a
 * minute slow gets a refusal rather than a cancellation of a block that has started. What this
 * prevents is the opposite and much more common case — a stale page offering the control for an
 * hour after the block began.
 */

import type { PurchaseSummary } from "~/server/my";
import { canCallOff } from "../pools/hours";

/** Why the control is not offered, when it is not. */
export type CancelState =
  /** Offer it: this block has not started and the sale can still be called off. */
  | "open"
  /** The block has started, or the sale has been answered, or the lane cannot support it. */
  | "closed";

/**
 * Whether to offer cancellation for this purchase, at this moment.
 *
 * Every branch fails CLOSED. An unparseable date, a missing field, an unrecognised gate — all of
 * them mean "do not offer", because the cost of wrongly hiding the control is that the buyer waits
 * and uses the refusal window, and the cost of wrongly showing it is a button that refuses.
 */
export function cancelState(slot: PurchaseSummary, now: Date): CancelState {
  // 1. Strictly before the start. Equality is expired — the same rule the API applies (FR-007),
  //    so the two cannot disagree about the instant itself.
  const starts = Date.parse(slot.start_at);
  if (Number.isNaN(starts) || now.getTime() >= starts) return "closed";

  // 2. The sale must not already have been answered. `none` and `pending` are the two gates that
  //    are still open; anything else — released, disputed, refunded — is a decided sale.
  if (slot.release_state !== "none" && slot.release_state !== "pending") return "closed";

  // 3. Hours used over weeks are credited to the seller as they are used, so until the first one is,
  //    the whole payment can go back.
  if (slot.pool) return canCallOff(slot.pool, now) ? "open" : "closed";

  // 4. The escrow lane only. `release_at` is written exactly where the settle was DEFERRED to the
  //    gate, so its absence means the seller was credited at the moment of sale and cancelling
  //    would need a credit reversal that does not exist yet. The API refuses this and says so;
  //    offering the control anyway would just move where the buyer hears it.
  if (!slot.release_at) return "closed";

  return "open";
}

/**
 * What the control says, and what it promises.
 *
 * The promise is the ruling's own word — free — and it is stated on the button's own line rather
 * than in help text, because the reason somebody hesitates over this control is not knowing
 * whether calling off a booking costs them.
 */
export const CANCEL_LABEL = "Cancel this booking";

/** The same for hours used over weeks, which have no block to start. */
export const CANCEL_HOURS_NOTE =
  "Free until your hours start: you get the whole charge back, the fee included.";

/** The sentence beside it. D74 §2.10 is "free before slot start, none after". */
export const CANCEL_NOTE =
  "Free until the block starts: you get the whole charge back, the fee included. " +
  "Once it starts, this is no longer offered.";

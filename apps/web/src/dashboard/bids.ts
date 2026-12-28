// SPDX-License-Identifier: Apache-2.0
/**
 * The bids panel's brain: a bid on the wire becomes a row the panel renders.
 *
 * # The one thing this module is forbidden to do
 *
 * **It never composes a sentence about money.** `money_state` arrives already worded, from
 * `MoneyPosition::line` in `crates/core/src/money_position.rs`, because the server is the only
 * side that has read the movement's `ever_now_rail_call` row. A view layer that filled a null with
 * "your refund is on its way" would be inventing the exact claim the whole lane exists to
 * prevent — and it would invent it precisely in the case where the server, having looked,
 * declined to claim anything.
 *
 * So the field is carried through or left null, and the panel renders a different branch for
 * null. `src/dashboard-bids.test.ts` asserts both halves.
 *
 * # Why the rebid quote comes from the server too
 *
 * The bid increment is server configuration (D72 §2.7). A page that computed "current + 5%"
 * would offer a number the API then refuses, and the buyer would read the refusal as a bug in
 * their own arithmetic. `rebid_minor` is the API's own answer to "what would retake this", and
 * this module only decides whether it is OFFERABLE — which is a question about the round, not
 * about the money.
 */

import { moneyMinor } from "../market/view";
import type { BidSummary } from "../server/my";
import { profilePath } from "../site-origin";

/** The rebid affordance: what it costs, and whose auction it is. */
export type RebidOffer = {
  /** Minor units — what the form posts, so nothing is re-parsed from a display string. */
  readonly minor: number;
  /** The same figure as the person reads it. */
  readonly display: string;
  /** The seller whose round this is; the checkout needs it and so does the link. */
  readonly seller: string;
};

/** One bid as the panel renders it. */
export type BidView = {
  /** Stable render key and e2e selector: the bid's own id. */
  readonly key: string;
  readonly seller: string;
  /** The bid. */
  readonly amount: string;
  /** What was actually held or captured for it — the sum that comes back. `null` on a bid
   *  placed before the charge was recorded, which is a real state and not a zero. */
  readonly charged: string | null;
  /** RFC3339, straight from the wire; the panel formats it with the shared stamp. */
  readonly placedAt: string;
  readonly state: BidSummary["outcome"];
  /** The state as a person reads it. */
  readonly stateLabel: string;
  /**
   * The exact money-state sentence, or `null` when there is no movement to read.
   *
   * Never composed here. Never defaulted here.
   */
  readonly moneyState: string | null;
  /** The machine token for the same fact, for styling. `null` with `moneyState`. */
  readonly moneyPosition: string | null;
  /** The one-tap rebid, when the round is still open to one. */
  readonly rebid: RebidOffer | null;
  /** The seller's live market page. */
  readonly href: string;
  /**
   * The slot this bid WON, when it won one — so the row can walk the bidder to the booking.
   *
   * `slot_id` has been on the wire since this panel existed and nothing read it, so the one row
   * that ends in an outcome the buyer has to act on — a won bid becomes a purchase with a refusal
   * window on it — was the only row with nowhere to go. `null` on every other outcome: a leading
   * bid has no slot yet, and an outbid or rejected one never will.
   */
  readonly wonSlot: string | null;
};

/** The outcome as a person reads it. "rejected" is the API's word, not a thing to show a buyer. */
function label(outcome: BidSummary["outcome"]): string {
  switch (outcome) {
    case "leading":
      return "Leading";
    case "outbid":
      return "Outbid";
    case "won":
      return "Won";
    default:
      return "Not accepted";
  }
}

/**
 * Whether a rebid can be offered on this row.
 *
 * Two conditions, and both are about the ROUND rather than about the money: the bid must have
 * been displaced (a leading bid has nothing to retake), and the round must still be open. A
 * closed round with a rebid button is an invitation to a refusal.
 */
function offerable(bid: BidSummary): boolean {
  return bid.outcome === "outbid" && bid.round_status === "open" && bid.rebid_minor !== null;
}

/**
 * The bids panel's rows, newest first.
 *
 * Newest first because a bids panel is read from the top and the live round is the one being
 * acted on. The API already orders by `placed_at DESC`; this sorts again so the view does not
 * depend on that promise holding for a caller that assembled the list some other way.
 */
export function bidViews(bids: readonly BidSummary[]): readonly BidView[] {
  return [...bids]
    .sort((left, right) => right.placed_at.localeCompare(left.placed_at))
    .map((bid) => ({
      key: bid.id,
      seller: bid.seller,
      amount: moneyMinor(bid.amount_minor, bid.currency),
      charged: bid.charged_minor === null ? null : moneyMinor(bid.charged_minor, bid.currency),
      placedAt: bid.placed_at,
      state: bid.outcome,
      stateLabel: label(bid.outcome),
      // Verbatim, or absent. There is no third branch and there must never be one.
      moneyState: bid.money_state,
      moneyPosition: bid.money_position,
      rebid:
        offerable(bid) && bid.rebid_minor !== null
          ? {
              minor: bid.rebid_minor,
              display: moneyMinor(bid.rebid_minor, bid.currency),
              seller: bid.seller,
            }
          : null,
      href: profilePath(bid.seller),
      // Only on a WON bid. `slot_id` is populated the moment a bid takes a slot, and reading it on
      // any other outcome would put a link on a row that has no booking behind it.
      wonSlot: bid.outcome === "won" ? bid.slot_id : null,
    }));
}

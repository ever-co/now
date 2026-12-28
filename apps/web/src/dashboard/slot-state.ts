// SPDX-License-Identifier: Apache-2.0
/**
 * What a booking's state is CALLED, on the three dashboard surfaces that show one.
 *
 * ## Why this exists
 *
 * Because the dashboard was printing the database. A sale row read
 *
 *     2026-09-05 14:00–15:00 UTC   $68.25   scheduled · none
 *
 * and a purchase row read `done · released`. Those two words are the `status` and `release_state`
 * columns of `p_auction.slot` (`scheduled | running | done | moved` and
 * `none | pending | released | refunded | disputed`), joined with a middle dot and shipped to a
 * person. Nobody outside this repository can be expected to know that `none` means the money went
 * straight through, that `pending` means it is waiting on them, or that `moved` is not a
 * cancellation. It is the single clearest piece of prototype left on a signed-in surface: not
 * wrong, just never translated.
 *
 * ## What it may and may not do
 *
 * It **names** a state. It never states a sum, never says where money is, and never promises an
 * outcome — those sentences are the API's (`crates/checkout/src/disclosures.rs`, and
 * `release_question` on the slot itself), for the reason those files give: copy that exists in two
 * places drifts, and this copy would drift toward optimism.
 *
 * The raw pair stays in the markup as `data-` attributes, so nothing is hidden from a machine or
 * from the e2e suite — only from a column that was showing a person a schema.
 *
 * ## Unknown states are named, not swallowed
 *
 * A pair this module does not recognise falls back to the raw values rather than to a shrug. A new
 * `status` will arrive one day, and "scheduled · rescheduled" in front of a reader is a bug report;
 * a silent "In progress" is the same bug, invisible.
 */

/** The two columns, as `/v1/my/overview` sends them. */
export type SlotState = {
  /** `p_auction.slot.status`: scheduled | running | done | moved. */
  readonly status: string;
  /** `p_auction.slot.release_state`: none | pending | released | refunded | disputed | void. */
  readonly release_state: string;
};

/** Whose side of the booking is reading. The same state is two different facts. */
export type Side = "sold" | "bought";

/**
 * Where the money stands, in the reader's own terms.
 *
 * `none` is the one that most needed saying: it does not mean "nothing happened", it means this
 * sale had no hold on it at all — the seller was paid at the sale, which is the non-escrow lane
 * and the thing a seller most wants to know about a row.
 */
function moneyWords(release: string, side: Side): string | null {
  switch (release) {
    case "none":
      return side === "sold" ? "paid at the sale" : "paid at purchase";
    case "pending":
      return side === "sold" ? "payment held until release" : "waiting on your confirmation";
    case "released":
      return side === "sold" ? "payment released" : "released to the seller";
    case "refunded":
      return side === "sold" ? "refunded to the buyer" : "refunded to you";
    case "disputed":
      return "refused, under review";
    case "void":
      return side === "sold"
        ? "not paid: the buyer's payment was declined"
        : "not paid: your payment was declined";
    default:
      return null;
  }
}

/** Where the TIME stands. `moved` is a rescheduling, not a cancellation, and says so. */
function timeWords(status: string): string | null {
  switch (status) {
    case "scheduled":
      return "Booked";
    case "running":
      return "Happening now";
    case "done":
      return "Delivered";
    case "moved":
      return "Rescheduled";
    default:
      return null;
  }
}

/**
 * The booking's state as one line: what happened to the time, then what happened to the money.
 *
 * Both halves or neither — a row that said "Booked · none" would have translated exactly the half
 * a reader already understood. When either word is one this module has never seen, the raw pair is
 * shown instead, because an unrecognised state in front of a person is a defect somebody will
 * report and an unrecognised state rendered as a friendly guess is a defect nobody will.
 */
export function slotStateText(slot: SlotState, side: Side): string {
  const time = timeWords(slot.status);
  const money = moneyWords(slot.release_state, side);
  if (time === null || money === null) return `${slot.status} · ${slot.release_state}`;
  return `${time} · ${money}`;
}

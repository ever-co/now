// SPDX-License-Identifier: Apache-2.0
/**
 * What a booked slot IS right now, said in the words of the person reading it.
 *
 * # Why this module exists
 *
 * Every row on the sales and purchases panels ended in `` `${slot.status} · ${slot.release_state}` ``
 * — two database tokens joined by a dot. A buyer who had paid $26 for an hour of somebody's time
 * read **"scheduled · none"**, and that string is wrong three times over:
 *
 *  1. `status` is written exactly once in production, as the literal `'scheduled'`
 *     (`store.rs::record_sale`), and nothing ever moves it. It is not a state, it is a constant
 *     with a state's name.
 *  2. `release_state` is `"none"` on the ORDINARY sale — the lane 53 of 60 seeded slots are on —
 *     so the field that is supposed to say where the money stands says "none" on the common case.
 *  3. Neither token says the one thing the reader came for: what happens next, and by when.
 *
 * So the panels rendered the two facts a person cannot use and omitted the two they can: the
 * PHASE (is this slot ahead of me, running, or over?) and the DEADLINE (until when may I still
 * refuse it?). This file computes both from the same fields, and the raw tokens stay on the row as
 * `data-` attributes — nothing is hidden from a machine, only from a column that was pretending to
 * be English.
 *
 * # It never derives a ruled number
 *
 * `refusal_closes_at` is the API's (`crates/api/src/my.rs::refusal_closes_at`), because D79's
 * 2 h / 24 h window is a ruling and a second copy of it here would eventually disagree with the
 * one `dispute_release` enforces. A row without that field gets the sentence that omits the
 * deadline rather than a guessed one — the same way `refusalState` withholds the control.
 *
 * # Pure, and `now` is a parameter
 *
 * For the reason `refusal.ts` gives: the interesting instants are one minute either side of a
 * boundary, and a test cannot hold a clock the function reads for itself.
 */

import { utcStamp } from "../market/view";
import { boughtState } from "../pools/hours";
import type { PurchaseSummary, SlotSummary } from "../server/my";
import { refusalState } from "./refusal";

/**
 * Where the slot sits against the wall clock — the half of the answer `release_state` never had.
 *
 * `unknown` is the honest reading of a row whose timestamps did not parse: the phase decides which
 * sentence is told, and telling someone their slot is "booked" because a `NaN` compared false
 * would be inventing a fact out of a bug.
 */
export type SlotPhase = "booked" | "running" | "ended" | "unknown";

/** Which side of the trade is reading. The facts are the same; what you can DO with them is not. */
export type Side = "buyer" | "seller";

/**
 * One booking, as its reader needs it: a short state, the sentence under it, and the machine
 * tokens it was derived from.
 */
export type SlotState = {
  /** Stable key — the `data-` attribute and the selector a test holds. Never rendered. */
  readonly key: SlotStateKey;
  /** The chip: two or three words, the state as a person names it. */
  readonly label: string;
  /**
   * The sentence under the row: what happens next and, where there is one, by when.
   *
   * Always present. A row whose state we cannot name still gets a sentence saying so, because an
   * empty line where a state belongs is read as a bug and sends people looking for support.
   */
  readonly detail: string;
  /** `status` as stored, for the `data-` attribute. */
  readonly status: string;
  /** `release_state` as stored, for the `data-` attribute. */
  readonly releaseState: string;
};

/** Every state a row can wear. The union is exhaustive so a `switch` over it cannot go stale. */
export type SlotStateKey =
  /** Bought and paid for; the slot has not started. */
  | "booked"
  /** Between start and end. */
  | "running"
  /** Escrow: the gate is holding the seller's settle and the buyer has not answered. */
  | "awaiting-answer"
  /** The ordinary lane, ended, inside D79's refusal window. */
  | "refusable"
  /** The ordinary lane, ended, window closed with no refusal. */
  | "stands"
  /** The money has gone to the seller. */
  | "released"
  /** The buyer said the time was not given. */
  | "refused"
  /** The charge was returned. */
  | "refunded"
  /** The payment's capture was declined: the block was never paid for, and was cancelled. */
  | "void"
  /** Timestamps that did not parse — said, never guessed around. */
  | "unknown";

/**
 * Whether a purchase's payment is still on its way, so its message channel has not opened yet.
 *
 * A voided block (its capture declined) is not: nothing was ever paid, and spec 033 FR-011 clears
 * its `settled_at` on purpose. Saying "your payment is still settling" under "Nothing was charged"
 * would contradict the row.
 */
export function awaitsSettlement(slot: Pick<SlotSummary, "settled" | "release_state">): boolean {
  return !slot.settled && slot.release_state !== "void";
}

/** Where `slot` sits against `now`. */
export function slotPhase(slot: Pick<SlotSummary, "start_at" | "end_at">, now: Date): SlotPhase {
  const start = Date.parse(slot.start_at);
  const end = Date.parse(slot.end_at);
  if (Number.isNaN(start) || Number.isNaN(end)) return "unknown";
  const at = now.getTime();
  if (at < start) return "booked";
  if (at < end) return "running";
  return "ended";
}

/**
 * The refusal deadline as a sentence fragment, or `""` when the API did not state one.
 *
 * Two callers below append it to a sentence that has to read correctly either way, which is why
 * it carries its own leading space and full stop rather than being interpolated with punctuation
 * around it.
 */
function until(closes: string | null | undefined): string {
  return closes ? ` until ${utcStamp(closes)}` : "";
}

/**
 * A trial's row (spec 040), or `null` for any other booking. Its fee is not returned by the buyer's
 * answer, so neither side is told of a window to refuse in. A declined payment reads like any other.
 */
function trialState(slot: SlotSummary, side: Side, now: Date): SlotState | null {
  if (!slot.trial_application_id || slot.release_state === "void") return null;
  const base = { status: slot.status, releaseState: slot.release_state } as const;
  const buying = side === "buyer";
  if (slot.release_state === "refunded") {
    return {
      ...base,
      key: "refunded",
      label: "Cancelled",
      detail: buying
        ? "The seller cancelled this trial before it started, and your fee was refunded."
        : "You cancelled this trial before it started, and its fee was refunded.",
    };
  }
  switch (slotPhase(slot, now)) {
    case "booked":
      return {
        ...base,
        key: "booked",
        label: "Booked",
        detail: buying
          ? `Your trial is paid for. It starts ${utcStamp(slot.start_at)}.`
          : `A trial you approved is paid for. It starts ${utcStamp(slot.start_at)}, and the payout of its fee counts from then.`,
      };
    case "running":
      return {
        ...base,
        key: "running",
        label: "Happening now",
        detail: `This trial is running. It ends ${utcStamp(slot.end_at)}.`,
      };
    case "ended":
      return {
        ...base,
        key: "stands",
        label: "Ended",
        detail: buying
          ? "This trial has ended."
          : "This trial has ended. Your Wallet shows when its fee pays.",
      };
    default:
      return null;
  }
}

/**
 * What this purchase is, to the buyer who made it.
 *
 * The order of the branches is the order the facts OVERRIDE each other: a terminal release state
 * is the whole answer regardless of the clock, an open gate outranks the phase (a buyer may
 * confirm an escrowed slot before it has even run), and only then does the wall clock decide.
 */
export function purchaseState(slot: PurchaseSummary, now: Date): SlotState {
  const base = { status: slot.status, releaseState: slot.release_state } as const;
  // Hours used over weeks have a state of their own, a trial's too; a payment that was declined has
  // none.
  if (slot.pool && slot.release_state !== "void")
    return { ...base, ...boughtState(slot.pool, now) };
  const trial = trialState(slot, "buyer", now);
  if (trial) return trial;
  switch (slot.release_state) {
    case "released":
      return {
        ...base,
        key: "released",
        label: "Released",
        // Both roads here read the same to the buyer: they confirmed, or the deadline passed.
        // Which one it was is not a fact this row has, and inventing it is how a row starts
        // telling somebody they did something they did not do.
        detail: "The money has been released to the seller. Nothing further is expected of you.",
      };
    case "disputed":
      return {
        ...base,
        key: "refused",
        label: "Refused",
        // What the code actually does, and no more: `transfer_due` skips a disputed slot, so the
        // seller is not paid. The money COMING BACK is a separate, unbuilt step
        // (`docs/architecture/ledger-and-money-path.md`, "Checkout and refusal") and this sentence must not promise it.
        detail:
          "You told us the time was not given. The seller is not paid while this is open, and we will be in touch about it.",
      };
    case "refunded":
      return {
        ...base,
        key: "refunded",
        label: "Refunded",
        detail: "This purchase was refunded.",
      };
    // `void` (spec 033): the capture was declined, so nothing was taken and the
    // block was cancelled. Terminal, like the three above, whatever the clock says.
    case "void":
      return {
        ...base,
        key: "void",
        label: "Not paid",
        detail:
          "Your payment for this block was declined, so the block was cancelled. Nothing was charged.",
      };
    default:
      break;
  }

  const gate = refusalState(slot, now);
  if (gate === "pending") {
    return {
      ...base,
      key: "awaiting-answer",
      label: "Waiting on you",
      detail:
        "Your money is held until you answer. Confirm to pay the seller now, or tell us the time was not given.",
    };
  }
  if (gate === "open") {
    return {
      ...base,
      key: "refusable",
      label: "Waiting on you",
      // Deliberately WITHOUT the deadline, and this is the one place in the file that omits it.
      // The gate box directly below this line already states it — "You have until <stamp> to tell
      // us. After that the sale stands and the seller is paid." — because the deadline belongs
      // beside the control it bounds. Read on a live stack, the two sentences printed the same
      // stamp two lines apart. One fact, one sentence, next to the button.
      detail: "The slot has ended and the answer is yours to give.",
    };
  }

  switch (slotPhase(slot, now)) {
    case "booked":
      return {
        ...base,
        key: "booked",
        label: "Booked",
        // The refusal window is named BEFORE it opens, which is the whole point of saying it here:
        // a buyer deciding whether they are covered should not have to wait until the slot is over
        // to find out. It is the same instant the checkout promised them (D79, `disclosures.rs`).
        detail: `This time is yours and it is paid for. It starts ${utcStamp(slot.start_at)}. If the time is not given you can tell us after it ends${until(slot.refusal_closes_at)}.`,
      };
    case "running":
      return {
        ...base,
        key: "running",
        label: "Happening now",
        detail: `This slot is running. It ends ${utcStamp(slot.end_at)}, and you can tell us afterwards if the time was not given${until(slot.refusal_closes_at)}.`,
      };
    case "ended":
      return {
        ...base,
        key: "stands",
        label: "Sale stands",
        // The state a row of stored tokens is least able to express: it would be identical markup
        // to a slot that has not started. A buyer who comes back a day later has to be able to see
        // that the window closed rather than that it never existed.
        detail: slot.refusal_closes_at
          ? `Your window to tell us the time was not given closed ${utcStamp(slot.refusal_closes_at)}. The sale stands and the seller is paid.`
          : "The slot has ended and the sale stands.",
      };
    default:
      return {
        ...base,
        key: "unknown",
        label: "Booked",
        detail: "We cannot read this booking's dates. Nothing about your money has changed.",
      };
  }
}

/**
 * What this sale is, to the seller who made it.
 *
 * The seller's version of the same row differs in one substantive way, and it is the fact that was
 * missing from their panel entirely: **the buyer's refusal window holds the transfer on EVERY
 * lane**, not only the escrowed one. `transfer_due` computes the due date as the refusal window's
 * close (D92 — "nothing pays ahead of the buyer's right to refuse, at any tier"), so a seller
 * reading "sold" and expecting the money to move was reading a page that had never mentioned the
 * wait. It is stated here, in the same place the money is.
 */
export function saleState(slot: SlotSummary, now: Date): SlotState {
  const trial = trialState(slot, "seller", now);
  if (trial) return trial;
  const base = { status: slot.status, releaseState: slot.release_state } as const;
  switch (slot.release_state) {
    case "released":
      return {
        ...base,
        key: "released",
        label: "Released",
        detail:
          "The buyer's gate is closed and this sale is yours. Your Wallet shows when it pays.",
      };
    case "disputed":
      return {
        ...base,
        key: "refused",
        label: "Refused",
        // D78 §3 gives the seller a right to ATTACH EVIDENCE to a refusal. D87
        // narrowed it to LINKS at launch. D109 lifts D87's upload ban for
        // dispute evidence files from buyers and sellers, with links kept beside files. D25 §4 still
        // keeps files off the buyer's bid note, which is the surface it governs. No seller evidence
        // field is built, for links or for files: `p_auction.slot` carries the buyer's
        // `dispute_note` and no seller column at all, and the evidence-file store is a draft
        // (specs/027-uploads-media-storage/) awaiting approval. This sentence does not name the
        // relay thread as though it were the whole mechanism, which would quietly substitute a chat box
        // for a ruled right.
        //
        // So the copy says both things: the thread is real and a reviewer does read it, AND the
        // evidence field is owed and coming. Naming an absence is the difference between a
        // feature that has not shipped and a promise that was silently withdrawn. No date is
        // given, because the field's storage is a money-lane change and a date on somebody else's
        // lane would be a guess.
        //
        // The copy still offers links only, on purpose. D109 is ruled, not built, and a sentence
        // offering files would point at a control that does not exist, which is the same defect as
        // the relay substitution. It changes in the same change that ships the evidence-file
        // control. No unit test pins this sentence today; that change should add one.
        detail:
          "The buyer told us the time was not given. This sale is not paid out while that is open. Put your side in the message thread below, which is what a reviewer reads. Attaching links as evidence is owed to you under the refusal rules and is not built yet; until it is, paste them into the thread and they will be read with the rest.",
      };
    case "refunded":
      return {
        ...base,
        key: "refunded",
        label: "Refunded",
        detail: "This sale was refunded to the buyer.",
      };
    case "void":
      return {
        ...base,
        key: "void",
        label: "Not paid",
        detail:
          "The buyer's payment was declined, so this block was cancelled. Nothing is owed to you for it and nothing will be paid out.",
      };
    default:
      break;
  }

  // 🔑 The clock, before the state — the same edge the BUYER gets, given to the seller. This
  // branch reads `release_state` AND the slot's phase: on `release_state` alone, a slot that has
  // not happened yet would tell the seller "With the buyer — this settles when the buyer
  // confirms" while the buyer correctly reads "Booked". One escrowed sale, two sides, two
  // contradictory sentences; and the buyer cannot confirm before `end_at` anyway, because
  // `service::confirm_release` refuses.
  //
  // Falling through reaches `booked`/`running` below, whose copy already names the refusal
  // window before it opens — which is exactly what the seller should be reading at that point.
  if (slot.release_state === "pending" && slotPhase(slot, now) === "ended") {
    return {
      ...base,
      key: "awaiting-answer",
      label: "With the buyer",
      // The deadline itself is rendered by the row from `release_at`, in the words the seller
      // panel has always used ("silence releases at …") — an e2e holds that sentence. This is the
      // state, not a second copy of the stamp.
      detail:
        "You chose to be paid after the work, so this settles when the buyer confirms, or on their silence at the deadline below.",
    };
  }

  switch (slotPhase(slot, now)) {
    case "booked":
      return {
        ...base,
        key: "booked",
        label: "Booked",
        detail: `Sold. It starts ${utcStamp(slot.start_at)}. The buyer can tell us the time was not given for a window after it ends${until(slot.refusal_closes_at)}, and the payout waits for that window to close.`,
      };
    case "running":
      return {
        ...base,
        key: "running",
        label: "Happening now",
        detail: `This slot is running. It ends ${utcStamp(slot.end_at)}.`,
      };
    case "ended":
      // Ended, unescrowed, and the refusal window decides which of two very different sentences
      // this is — which is exactly the distinction the old `scheduled · none` could not draw.
      return refusalState(slot, now) === "open"
        ? {
            ...base,
            key: "refusable",
            label: "With the buyer",
            detail: `The slot has ended and the buyer can still tell us the time was not given${until(slot.refusal_closes_at)}. The payout waits for that.`,
          }
        : {
            ...base,
            key: "stands",
            label: "Stands",
            detail: slot.refusal_closes_at
              ? `The buyer's window closed ${utcStamp(slot.refusal_closes_at)} without a refusal. This sale stands, and your Wallet shows when it pays.`
              : "The slot has ended and this sale stands.",
          };
    default:
      return {
        ...base,
        key: "unknown",
        label: "Sold",
        detail: "We cannot read this booking's dates. Nothing about the money has changed.",
      };
  }
}

/** Either side's reading of one slot, chosen by who is looking. */
export function slotState(slot: SlotSummary, side: Side, now: Date): SlotState {
  return side === "buyer" ? purchaseState(slot, now) : saleState(slot, now);
}

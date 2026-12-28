// SPDX-License-Identifier: Apache-2.0
/**
 * What a purchase row may offer its buyer — one transcription per API route, read per control.
 *
 * # Why this is a module and not two `===` comparisons
 *
 * The dashboard row and the attention strip both gated on `release_state === "pending"`. Escrow is
 * a seller's opt-in that defaults OFF, so the ordinary purchase carries `"none"` — and both
 * surfaces therefore hid the refusal from the buyer who had just been promised it at checkout, in
 * D79's words, at the moment they were charged. Two copies of a wrong condition is how it stayed
 * wrong on both: this file is the one place the condition lives now.
 *
 * # Why it is a PAIR and not a single state
 *
 * Confirm and Dispute are two routes with two different rules, and for a while this module
 * returned one value for both. That shape produced the same defect twice, at opposite ends of the
 * same window:
 *
 * - **The opening edge.** The row offered **Confirm** from the moment the buyer paid. Once
 *   `service::confirm_release` grew spec 015 FR032's clock gate, clicking it answered `409` and
 *   the page rendered the problem document into the panel — `{"code":"invalid","detail":"invalid:
 *   the slot has not ended yet …"}` — beside a sentence still asking whether an hour that had not
 *   happened had been given.
 * - **The closing edge.** With that fixed, the same single state went on offering **Dispute**
 *   forever afterwards, while `service::dispute_release` refuses once `now > closes`: *"the window
 *   to tell us the time was not given closed at …"*. The same dead control, at the other end.
 *
 * The edges are not symmetrical and that is a ruling, not an accident. `confirm_release`'s own
 * comment: *"its closing edge deliberately stays open to a confirmation, because a buyer saying
 * 'yes, I got it' after the deadline is agreeing with what already happened."* One value cannot
 * carry two rules, so {@link gateOffer} answers for each control separately, and each answer is a
 * guard-for-guard transcription of the Rust function that will actually judge the click.
 *
 * # Which instant closes the refusal
 *
 * `refusal_closes_at`, on BOTH lanes, and never `release_at`. `crates/api/src/my.rs::refusal_closes_at`
 * is a literal transcription of `dispute_release`'s own expression — the stored `release_at` where
 * a gate deferred the settle, `end + release_window(block)` otherwise — so it is the only field
 * that mirrors the API's closing edge on both lanes. `release_at` is `null` on every ordinary sale
 * and is a different fact even where both exist: `release_at` is when silence PAYS, this is when
 * the right to refuse ENDS. They are the same instant on the escrow lane, which is exactly how a
 * page ends up reading the wrong one and never noticing.
 *
 * It is read, never derived: D79's 2 h / 24 h is a ruling, and a page computing it a second time
 * is a second definition that will eventually disagree with the one enforcing it. A row without it
 * gets no control, which is the right way to fail.
 */

import type { SlotSummary } from "../server/my";

/**
 * Why the API would refuse a control right now — one member per guard in the Rust function, in
 * the order that function checks them. `null` means the API would ACCEPT.
 *
 * Naming the reason rather than returning a bare boolean is what lets a surface say something
 * true when it withholds a control, instead of silently rendering nothing.
 */
export type GateRefusal =
  /** `release_state` is already an answer — released, disputed, refunded. */
  | "answered"
  /** Confirm only: the gate is `none`, so there is no held settle to release. */
  | "no-gate"
  /** `now < end_at` — both routes, both lanes. Time that has not happened. */
  | "not-ended"
  /** Dispute only: `now > refusal_closes_at`. The right to refuse has ended. */
  | "window-closed"
  /** A server instant this row cannot parse. Withhold rather than guess. */
  | "unreadable";

/** What each control would do if it were clicked, decided by the API's own guards. */
export type GateOffer = {
  readonly confirm: GateRefusal | null;
  readonly dispute: GateRefusal | null;
};

/** `service::confirm_release`, transcribed guard for guard. */
function confirmRefusal(slot: SlotSummary, now: Date): GateRefusal | null {
  // Escrow-only. On the `none` lane this route refuses at EVERY clock value — an ordinary sale
  // settled when it was made, so there is no held settle for a confirmation to release.
  if (slot.release_state !== "pending") {
    return slot.release_state === "none" ? "no-gate" : "answered";
  }
  const ends = Date.parse(slot.end_at);
  if (Number.isNaN(ends)) return "unreadable";
  if (now.getTime() < ends) return "not-ended";
  // NO closing edge, deliberately. Transcribed from the API rather than inferred: agreeing late
  // with something that already happened is still agreement.
  return null;
}

/** `service::dispute_release`, transcribed guard for guard. */
function disputeRefusal(slot: SlotSummary, now: Date): GateRefusal | null {
  // BOTH lanes: the gate here is "has this sale been answered", not "is escrow on". D92 — escrow
  // decides whether the seller is paid before or after the buyer answers, never whether the buyer
  // may answer at all.
  if (slot.release_state !== "pending" && slot.release_state !== "none") return "answered";
  const ends = Date.parse(slot.end_at);
  if (Number.isNaN(ends)) return "unreadable";
  if (now.getTime() < ends) return "not-ended";
  const closes = slot.refusal_closes_at;
  if (!closes) return "unreadable";
  const shuts = Date.parse(closes);
  if (Number.isNaN(shuts)) return "unreadable";
  // Inclusive at the endpoint, matching `now > closes`: the API refuses strictly after, so the
  // page must not withhold AT the close.
  return now.getTime() <= shuts ? null : "window-closed";
}

/**
 * What `slot` may offer at `now`, per control.
 *
 * `now` is a parameter rather than a `new Date()` inside, so the whole thing is a pure function
 * the tests can hold at any instant — including the four that matter: either side of the opening
 * edge, and either side of the closing one.
 */
export function gateOffer(slot: SlotSummary, now: Date): GateOffer {
  return { confirm: confirmRefusal(slot, now), dispute: disputeRefusal(slot, now) };
}

/** What a purchase row may offer its buyer, as one token. */
export type RefusalState =
  /** The gate is open and holding the seller's settle: Confirm and Dispute. */
  | "pending"
  /** An escrowed gate whose refusal window has closed: Confirm alone. */
  | "confirm-only"
  /** A settled sale still inside its refusal window: Dispute alone. */
  | "open"
  /** Nothing to offer — answered, not yet ended, or past the window with nothing held. */
  | "closed";

/**
 * The same answer as {@link gateOffer}, collapsed to one token.
 *
 * This is for the `data-gate` ATTRIBUTE and for surfaces that only need "is anything offered" —
 * the attention strip does not care which control. 🛑 A surface that renders a CONTROL must read
 * `gateOffer` and name the control it is gating, because the whole defect this module now carries
 * scar tissue from was a surface reading one token and inferring two controls from it.
 */
export function refusalState(slot: SlotSummary, now: Date): RefusalState {
  const { confirm, dispute } = gateOffer(slot, now);
  if (!confirm && !dispute) return "pending";
  if (!confirm) return "confirm-only";
  if (!dispute) return "open";
  return "closed";
}

/** Whether the buyer can still say the time was not given. */
export function refusalIsOpen(slot: SlotSummary, now: Date): boolean {
  return gateOffer(slot, now).dispute === null;
}

/**
 * Whether the refusal deadline is still AHEAD of the reader — the SENTENCE, not the control.
 *
 * Deliberately not the same predicate as {@link refusalIsOpen}, and the difference is the whole
 * reason this exists. "Silence releases the money at 18:00" is a true and useful thing to tell
 * somebody at 14:00, while the slot is still running and no control is offered; it stops being
 * true at 19:00. The control's gate is false at BOTH of those instants. Collapsing the two is how
 * a seller's booked-but-not-started sale loses the deadline it was promised at checkout.
 */
export function refusalDeadlineAhead(slot: SlotSummary, now: Date): boolean {
  const closes = slot.refusal_closes_at;
  if (!closes) return false;
  const shuts = Date.parse(closes);
  return !Number.isNaN(shuts) && now.getTime() <= shuts;
}

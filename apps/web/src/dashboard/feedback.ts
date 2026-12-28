// SPDX-License-Identifier: Apache-2.0
/**
 * Is the two-sided feedback window open on this block? — one predicate, read by both parties'
 * rows.
 *
 * # Why this is a module rather than a comparison inlined twice
 *
 * The buyer's purchase row and the seller's sale row offer the identical control on the identical
 * window, and D5 gives both sides the same deadline. `refusal.ts` next door exists because the
 * same condition was written twice and was wrong in both copies; this one starts as one copy.
 *
 * # The window, and why its length is stated HERE and enforced THERE
 *
 * The rule is: the window opens when the block ENDS — there is nothing to review about time that
 * has not happened — and closes {@link FEEDBACK_WINDOW_DAYS} days later, at which instant the pair
 * auto-reveals AND submission stops. Those are one instant, because they are one rule: past it the
 * counterpart's review is readable, so a submission accepted then would be written by someone who
 * has already read what they are answering.
 *
 * The authority on both ends is `FeedbackPolicy` in `crates/plugins/feedback`, which stores
 * `closes_at` on the block at its first submission. This page cannot read that value before the
 * block exists — the block is created lazily BY the first submission — so it computes the window
 * to decide whether to render a control at all. That is a deliberate second copy of one number,
 * and it is safe in exactly one direction: if the two ever disagree, the page offers a form the
 * API refuses with a message the reviewer can read, which is a worse experience and not a wrong
 * outcome. It could not go the other way, because the API is what writes.
 *
 * 14 days is a common window for two-sided marketplace reviews, not a ruling: it is flagged as an
 * engineering default in spec 008 and in `FeedbackPolicy::defaults`. Both places say so, and both
 * name the other.
 */

import type { SlotSummary } from "../server/my";

/**
 * How long after a block ends both parties may review each other.
 *
 * 🛑 Must equal `FeedbackPolicy::defaults().window` (`crates/plugins/feedback/src/lib.rs`). The
 * Rust value is the one that decides; this one decides only whether a form is drawn.
 */
export const FEEDBACK_WINDOW_DAYS = 14;

/** What a booking row may offer about feedback. */
export type FeedbackState =
  /** The block has not ended. There is nothing to review yet. */
  | "early"
  /** Inside the window: both parties may review, and neither sees the other until both have. */
  | "open"
  /** Past the window — or a row with no usable end. The pair, if any, has revealed. */
  | "closed"
  /**
   * A block nobody paid for: its capture was declined and its gate is `void`. Never a purchase,
   * so never reviewable, at any clock — the API refuses it too (spec 033).
   */
  | "unpaid";

/**
 * What `slot` may offer at `now`.
 *
 * `now` is a parameter rather than a `new Date()` inside, so the whole thing is a pure function a
 * test can hold at any instant — including the three that matter: one minute before the end, one
 * minute after it, and one minute past the close.
 *
 * A refunded or disputed sale is deliberately NOT excluded here. D5 attaches the review pair to the
 * purchased block, and a block that went wrong is exactly the one a reader most needs the record
 * of; suppressing it would make the aggregate a survey of sales that went well. Whether such a
 * pair carries public WEIGHT is a different question, decided by the API (D57) and not by this
 * page.
 */
export function feedbackState(slot: SlotSummary, now: Date): FeedbackState {
  if (slot.release_state === "void") return "unpaid";
  const ends = Date.parse(slot.end_at);
  if (Number.isNaN(ends)) return "closed";
  const at = now.getTime();
  if (at < ends) return "early";
  const closes = ends + FEEDBACK_WINDOW_DAYS * 24 * 60 * 60 * 1000;
  return at < closes ? "open" : "closed";
}

/** Whether either party may still write a review of this block. */
export function feedbackIsOpen(slot: SlotSummary, now: Date): boolean {
  return feedbackState(slot, now) === "open";
}

/**
 * When the window shuts, as an ISO instant — for the deadline a row states.
 *
 * `null` rather than a guess for a row whose end cannot be parsed: a deadline is a promise, and
 * one computed from a value the page could not read is the kind of promise that is wrong exactly
 * when somebody relies on it.
 */
export function feedbackClosesAt(slot: SlotSummary): string | null {
  const ends = Date.parse(slot.end_at);
  if (Number.isNaN(ends)) return null;
  return new Date(ends + FEEDBACK_WINDOW_DAYS * 24 * 60 * 60 * 1000).toISOString();
}

/**
 * The sentence a reviewer is owed when the pair they just wrote carries no public weight.
 *
 * # Why the submission response and not a fetch
 *
 * The dashboard is one request and deliberately does not carry the pair view, so the moment the
 * API decides this verdict is the only moment the page has it — and it is also the right moment:
 * a reviewer who has just pressed a button is owed the consequence of pressing it, not a sentence
 * they would have to go and look for.
 *
 * # Why the API's own words are rendered verbatim
 *
 * The reason is authored server-side and a database `CHECK` refuses a weightless block that does
 * not carry one, for the reason spec 019 FR-041 gives: a silent exclusion looks like a bug and
 * generates a support ticket, while a stated one is a rule. A sentence composed here would be a
 * second, staler copy of it — the same argument `signedCall` surfaces API refusals verbatim under.
 *
 * The fallback exists for the state that should be unreachable: `counts: false` with nothing
 * beside it. It states the fact and invents no reason, because a wrong reason attached to an
 * accusation is worse than a bare one, and silence is worse than either.
 */
export function weightNotice(payload: unknown): string | undefined {
  if (typeof payload !== "object" || payload === null) return undefined;
  const pair = payload as { counts?: unknown; no_weight_reason?: unknown };
  // Only an explicit `false`. An absent field is a response from a build that does not decide
  // this, and reading it as an exclusion would accuse everybody.
  if (pair.counts !== false) return undefined;
  const reason = typeof pair.no_weight_reason === "string" ? pair.no_weight_reason.trim() : "";
  return reason || "This review carries no public weight.";
}

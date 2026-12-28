// SPDX-License-Identifier: Apache-2.0
/**
 * The feedback window predicate (`~/dashboard/feedback`), at every boundary.
 *
 * The sibling `refusal.ts` exists because one condition was written inline twice and was wrong in
 * both copies — a control the buyer had been promised at checkout appeared on neither surface.
 * This file is what keeps the feedback window from repeating it: the predicate is pure, `now` is
 * injected, and every assertion below sits one minute either side of an instant rather than
 * somewhere comfortably inside a range.
 */

import { describe, expect, it } from "vitest";

import {
  FEEDBACK_WINDOW_DAYS,
  feedbackClosesAt,
  feedbackIsOpen,
  feedbackState,
  weightNotice,
} from "./dashboard/feedback";
import type { SlotSummary } from "./server/my";

const MINUTE = 60 * 1000;
const DAY = 24 * 60 * MINUTE;

/** A booking that ended at `end`. Only the fields the predicate reads are meaningful. */
function slot(end: string, over: Partial<SlotSummary> = {}): SlotSummary {
  return {
    id: "01ABC",
    seller: "nora-hale",
    amount_minor: 9_500,
    charged_minor: 9_975,
    currency: "USD",
    // Guarded, because one case below deliberately passes an UNPARSEABLE end and `toISOString`
    // throws on an invalid Date — the fixture must not fail before the predicate is reached.
    start_at: Number.isNaN(Date.parse(end))
      ? end
      : new Date(Date.parse(end) - 60 * MINUTE).toISOString(),
    end_at: end,
    status: "scheduled",
    release_state: "none",
    release_at: null,
    settled: true,
    ...over,
  } as SlotSummary;
}

describe("feedbackState", () => {
  const ended = "2026-09-05T10:00:00.000Z";
  const at = (offset: number) => new Date(Date.parse(ended) + offset);

  it("offers nothing before the block has ended", () => {
    // There is nothing to review about time that has not happened yet.
    expect(feedbackState(slot(ended), at(-MINUTE))).toBe("early");
    expect(feedbackIsOpen(slot(ended), at(-MINUTE))).toBe(false);
  });

  it("opens the moment the block ends", () => {
    // Exactly at the end, not a minute after: the window opening late would silently shorten it.
    expect(feedbackState(slot(ended), at(0))).toBe("open");
    expect(feedbackState(slot(ended), at(MINUTE))).toBe("open");
    expect(feedbackIsOpen(slot(ended), at(MINUTE))).toBe(true);
  });

  it("stays open to the last minute and shuts on the deadline", () => {
    const window = FEEDBACK_WINDOW_DAYS * DAY;
    expect(feedbackState(slot(ended), at(window - MINUTE))).toBe("open");
    // The close is exclusive: at that instant the pair reveals, so a review written then would be
    // written by someone who can already read what they are answering.
    expect(feedbackState(slot(ended), at(window))).toBe("closed");
    expect(feedbackState(slot(ended), at(window + MINUTE))).toBe("closed");
  });

  it("offers nothing on a row whose end cannot be read", () => {
    expect(feedbackState(slot("not a date"), at(MINUTE))).toBe("closed");
    expect(feedbackClosesAt(slot("not a date"))).toBeNull();
    // The control: the same predicate on a readable end IS open at the same instant, so the
    // closure above is about the unreadable date and not about the predicate refusing everything.
    expect(feedbackState(slot(ended), at(MINUTE))).toBe("open");
  });

  it("still offers a review on a sale that went wrong", () => {
    // D5 attaches the pair to the purchased block, and the block that went wrong is the one a
    // reader most needs the record of. Whether it carries public WEIGHT is the API's decision
    // (D57), never this page's — so a disputed or refunded row must still be reviewable here.
    for (const release_state of ["pending", "disputed", "refunded", "released"]) {
      expect(feedbackState(slot(ended, { release_state }), at(MINUTE))).toBe("open");
    }
  });

  // Spec 033: a block whose capture was declined (`void`) was never a purchase, so
  // it offers no review at any clock — not "early" before its end, not "open" after it. The
  // control is the case above: a sale that went wrong but was paid for is still reviewable.
  it("offers nothing on a block nobody paid for", () => {
    for (const offset of [-MINUTE, MINUTE, 15 * DAY]) {
      expect(feedbackState(slot(ended, { release_state: "void" }), at(offset))).toBe("unpaid");
    }
  });

  it("states a deadline that matches the predicate that uses it", () => {
    const closes = feedbackClosesAt(slot(ended));
    expect(closes).not.toBeNull();
    // The two must agree, or a row prints one deadline and enforces another. Asserted by feeding
    // the stated deadline back through the predicate rather than by recomputing the arithmetic —
    // recomputing would only prove the test can multiply.
    expect(feedbackState(slot(ended), new Date(Date.parse(closes ?? "") - MINUTE))).toBe("open");
    expect(feedbackState(slot(ended), new Date(Date.parse(closes ?? "")))).toBe("closed");
  });
});

describe("weightNotice — FR-041's reason, at the moment the reviewer earns it", () => {
  it("passes the API's own sentence through, verbatim", () => {
    // Verbatim matters: the reason is authored server-side and a database CHECK refuses a
    // weightless block without one. A sentence composed on this side would be a second, staler
    // copy of a rule — the same argument `signedCall` surfaces API refusals verbatim under.
    const reason =
      "This block was bought from an account this market records as the seller's own, so the " +
      "reviews carry no public weight. The sale, the money and the fees are unchanged.";
    expect(weightNotice({ counts: false, no_weight_reason: reason })).toBe(reason);
  });

  it("says nothing about a review that counts", () => {
    // The control, and the common case. A notice under every review would teach a seller to stop
    // reading the box, including on the one review it says something about.
    expect(weightNotice({ counts: true, no_weight_reason: null })).toBeUndefined();
  });

  it("says nothing when the response does not decide the question at all", () => {
    // An ABSENT field is not a false one. A browser holding a page from before this shipped, or an
    // API that has not been deployed yet, answers without `counts` — and reading that as an
    // exclusion would put an accusation under every review anybody wrote.
    expect(weightNotice({})).toBeUndefined();
    expect(weightNotice(null)).toBeUndefined();
    expect(weightNotice("not an object")).toBeUndefined();
    expect(weightNotice({ no_weight_reason: "a reason with no verdict" })).toBeUndefined();
  });

  it("still speaks when the verdict arrives with no reason attached", () => {
    // A state the database forbids, so this is about what happens if it is ever reached anyway.
    // FR-041 requires the reason to be VISIBLE; silence would fail the requirement outright, and
    // inventing one would attach a wrong accusation to a real person. So it states the fact and
    // invents nothing.
    expect(weightNotice({ counts: false, no_weight_reason: null })).toBe(
      "This review carries no public weight.",
    );
    expect(weightNotice({ counts: false, no_weight_reason: "   " })).toBe(
      "This review carries no public weight.",
    );
  });
});
